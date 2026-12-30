use crate::opts::TxMode;
use crate::sql_logging::SqlLogger;
use crate::ThreadRng;
use zefirdb::{Builder, Connection, IntoParams, Row, Rows};
use zefirdb_stress::sync::Arc;
use zefirdb_stress::sync::AsyncMutex as Mutex;
use zefirdb_stress::ThreadId;

/// A wrapper around `Database` that simplifies dropping the db.
pub(crate) struct StressDb {
    db: Option<zefirdb::Database>,
    db_file: String,
    vfs: Option<String>,
    sql_logger: Arc<SqlLogger>,
    fts: bool,
}

impl StressDb {
    pub(crate) fn new(
        db_file: String,
        sql_logger: Arc<SqlLogger>,
        vfs: Option<String>,
        fts: bool,
    ) -> Self {
        Self {
            db: None,
            db_file,
            sql_logger,
            vfs,
            fts,
        }
    }

    async fn get_or_init(&mut self) -> zefirdb::Result<&zefirdb::Database> {
        if self.db.is_none() {
            let mut builder = Builder::new_local(&self.db_file).experimental_index_method(self.fts);
            if let Some(ref vfs) = self.vfs {
                builder = builder.with_io(vfs.clone());
            }
            self.db = Some(builder.build().await?);
        }
        Ok(self.db.as_ref().unwrap())
    }

    pub(crate) fn reset(&mut self) {
        let old = self.db.take();
        if old.is_none() {
            panic!("cannot reset uninitialized StressDb");
        }
    }

    pub(crate) async fn connect(
        this: &Arc<Mutex<Self>>,
        thread: ThreadId,
        busy_timeout: u64,
    ) -> zefirdb::Result<StressConn> {
        let conn = {
            let mut db = this.lock().await;
            let raw_conn = db.get_or_init().await?.connect()?;

            StressConn::new(db.sql_logger.clone(), thread, raw_conn)
        };
        conn.busy_timeout(std::time::Duration::from_millis(busy_timeout))?;
        conn.execute("PRAGMA data_sync_retry = 1", ()).await?;
        Ok(conn)
    }
}

pub(crate) struct StressConn {
    thread: ThreadId,
    sql_logger: Arc<SqlLogger>,
    conn: Connection,
}

impl StressConn {
    fn new(sql_logger: Arc<SqlLogger>, thread: ThreadId, conn: Connection) -> Self {
        Self {
            thread,
            sql_logger,
            conn,
        }
    }

    pub(crate) async fn execute(
        &self,
        sql: &str,
        params: impl IntoParams,
    ) -> zefirdb::connection::Result<u64> {
        let result = self.conn.execute(sql, params).await;
        self.sql_logger.log_result(&self.thread, sql, &result);
        if let Err(error) = &result {
            assert_not_engine_bug(&self.thread, sql, error);
        }
        result
    }

    /// Run a query and read all of its rows, so that errors hit while
    /// scanning are seen too.
    pub(crate) async fn query_all(&self, sql: &str) -> zefirdb::Result<()> {
        let result = async {
            let mut rows = self.conn.query(sql, ()).await?;
            while rows.next().await?.is_some() {}
            Ok(())
        }
        .await;
        self.sql_logger.log_result(&self.thread, sql, &result);
        if let Err(error) = &result {
            assert_not_engine_bug(&self.thread, sql, error);
        }
        result
    }

    /// Give this connection a random cache size and checkpoint threshold.
    /// Small values make cache spills and checkpoints happen far more often
    /// than the defaults would.
    pub(crate) async fn apply_random_settings(
        &self,
        rng: &mut ThreadRng,
        tx_mode: TxMode,
    ) -> zefirdb::Result<()> {
        let cache_size = rng.choose(&[10, 100, 1000, -2000]);
        self.pragma_update("cache_size", cache_size).await?;
        match tx_mode {
            TxMode::SQLite => {
                let frames = rng.choose(&[0, 10, 100, 1000]);
                self.pragma_update("wal_autocheckpoint", frames).await?;
            }
            TxMode::Concurrent => {
                let bytes = rng.choose(&[0, 4096, 65536, 4_120_000]);
                self.pragma_update("mvcc_checkpoint_threshold", bytes)
                    .await?;
            }
        }
        Ok(())
    }

    pub(crate) async fn rollback_if_open(&self) -> zefirdb::Result<()> {
        if !self.conn.is_autocommit()? {
            self.execute("ROLLBACK", ()).await?;
        }
        Ok(())
    }

    pub(crate) async fn pragma_update<V: std::fmt::Display>(
        &self,
        pragma_name: &str,
        pragma_value: V,
    ) -> zefirdb::connection::Result<Vec<Row>> {
        self.conn.pragma_update(pragma_name, pragma_value).await
    }

    pub(crate) fn busy_timeout(
        &self,
        duration: std::time::Duration,
    ) -> zefirdb::connection::Result<()> {
        self.conn.busy_timeout(duration)
    }

    pub(crate) async fn query(
        &self,
        sql: impl AsRef<str>,
        params: impl IntoParams,
    ) -> zefirdb::connection::Result<Rows> {
        self.conn.query(sql, params).await
    }
}

/// Fail the run on errors that only a broken engine returns. Busy, constraint,
/// conflict and I/O errors are normal under this workload and pass through.
pub(crate) fn assert_not_engine_bug(thread: &ThreadId, sql: &str, error: &zefirdb::Error) {
    if is_engine_bug(error) {
        zefirdb_macros::zefirdb_assert_unreachable!("statement failed with an engine bug error", { "thread": thread, "sql": sql, "error": error });
    }
}

fn is_engine_bug(error: &zefirdb::Error) -> bool {
    match error {
        zefirdb::Error::Corrupt(_) | zefirdb::Error::NotAdb(_) => true,
        zefirdb::Error::Error(message) => message.starts_with("Internal error:"),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::is_engine_bug;

    #[test]
    fn internal_and_corruption_errors_are_engine_bugs() {
        assert!(is_engine_bug(&zefirdb::Error::Error(
            "Internal error: page not loaded".into()
        )));
        assert!(is_engine_bug(&zefirdb::Error::Corrupt(
            "Invalid page type: 0".into()
        )));
        assert!(is_engine_bug(&zefirdb::Error::NotAdb(
            "file is not a database".into()
        )));
    }

    #[test]
    fn errors_the_workload_expects_are_not_engine_bugs() {
        assert!(!is_engine_bug(&zefirdb::Error::Busy(
            "database is locked".into()
        )));
        assert!(!is_engine_bug(&zefirdb::Error::Constraint(
            "UNIQUE constraint failed".into()
        )));
        assert!(!is_engine_bug(&zefirdb::Error::Error(
            "Write-write conflict".into()
        )));
        assert!(!is_engine_bug(&zefirdb::Error::Error(
            "Transaction error: cannot start a transaction within a transaction".into()
        )));
    }
}
