//! Compares the reader with SQLite.

use std::fs;
use std::path::{Path, PathBuf};

use rusqlite::types::ValueRef;
use rusqlite::Connection;
use tempfile::TempDir;
use zefirdb_compat_sqlite_reader::{Database, Error, TextEncoding, Value};

#[test]
fn reads_the_three_encodings() {
    for (name, encoding) in [
        ("UTF-8", TextEncoding::Utf8),
        ("UTF-16le", TextEncoding::Utf16Le),
        ("UTF-16be", TextEncoding::Utf16Be),
    ] {
        let dir = TempDir::new().unwrap();
        let (conn, path) = create(
            &dir,
            &format!(
                "PRAGMA encoding='{name}';
                 PRAGMA user_version=-7;
                 PRAGMA application_id=42;
                 CREATE TABLE \"tañ\"(a TEXT, b);
                 CREATE INDEX i ON \"tañ\"(a);
                 CREATE VIEW v AS SELECT * FROM \"tañ\";
                 INSERT INTO \"tañ\" VALUES ('héllo 日本 🦀', ''), (NULL, 'ß');"
            ),
        );
        let db = Database::open(&path).unwrap();
        assert_eq!(db.header().encoding, encoding);
        assert_eq!(db.header().user_version, -7);
        assert_eq!(db.header().application_id, 42);
        assert_same(&conn, &db);
    }
}

#[test]
fn reads_every_serial_type() {
    let dir = TempDir::new().unwrap();
    let (conn, path) = create(
        &dir,
        "CREATE TABLE t(a);
         INSERT INTO t VALUES (NULL), (0), (1), (-1), (127), (-32768), (8388607), (-8388608),
           (2147483647), (140737488355327), (-140737488355328), (9223372036854775807),
           (-9223372036854775808), (1.5), (-0.25), (1e308), (''), (x''), ('a'), (x'00ff');
         CREATE TABLE ipk(id INTEGER PRIMARY KEY, a);
         INSERT INTO ipk VALUES (-5, 'x');
         INSERT INTO t(rowid, a) VALUES (-9223372036854775808, 2), (9223372036854775807, 3);
         CREATE TABLE added(a);
         INSERT INTO added VALUES (1);
         ALTER TABLE added ADD COLUMN b;",
    );
    let db = Database::open(&path).unwrap();
    let rows = |table: &str| -> Vec<(i64, Vec<Value>)> {
        db.rows(root(&db, table))
            .map(|row| row.map(|row| (row.rowid, row.values)).unwrap())
            .collect()
    };
    assert_eq!(
        rows("t"),
        query(&conn, "SELECT rowid, a FROM t ORDER BY rowid")
    );
    assert_eq!(
        rows("ipk"),
        [(-5, vec![Value::Null, Value::Text("x".into())])]
    );
    assert_eq!(rows("added"), [(1, vec![Value::Integer(1)])]);
}

#[test]
fn reads_large_trees_overflow_and_without_rowid() {
    for page_size in [512, 4096, 65536] {
        let dir = TempDir::new().unwrap();
        let (conn, path) = create(
            &dir,
            &format!(
                "PRAGMA page_size={page_size};
                 CREATE TABLE t(a, b);
                 CREATE INDEX i ON t(a, b);
                 CREATE TABLE w(k TEXT, n INTEGER, v, PRIMARY KEY(k, n)) WITHOUT ROWID;
                 WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM c WHERE x<3000)
                   INSERT INTO t SELECT printf('%06d', x), hex(zeroblob(x % 40)) FROM c;
                 INSERT INTO t VALUES (hex(zeroblob(150000)), zeroblob(200000));
                 INSERT INTO w SELECT a, rowid, b FROM t;"
            ),
        );
        let db = Database::open(&path).unwrap();
        assert_eq!(db.header().page_size, page_size);
        let pages: u32 = conn
            .query_row("PRAGMA page_count", [], |r| r.get(0))
            .unwrap();
        assert_eq!(db.header().page_count, pages);
        assert_same(&conn, &db);
    }
}

#[test]
fn reads_auto_vacuum_files() {
    for mode in ["FULL", "INCREMENTAL"] {
        let dir = TempDir::new().unwrap();
        let (conn, path) = create(
            &dir,
            &format!(
                "PRAGMA page_size=512;
                 PRAGMA auto_vacuum={mode};
                 CREATE TABLE t(a);
                 CREATE TABLE u(a);
                 WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM c WHERE x<2000)
                   INSERT INTO t SELECT hex(zeroblob(x % 700)) FROM c;
                 INSERT INTO u SELECT a FROM t;
                 DELETE FROM t WHERE rowid % 3 = 0;"
            ),
        );
        // Each step of the statement frees one page.
        let mut statement = conn.prepare("PRAGMA incremental_vacuum(50)").unwrap();
        let mut rows = statement.query([]).unwrap();
        while rows.next().unwrap().is_some() {}
        assert_same(&conn, &Database::open(&path).unwrap());
    }
}

#[test]
fn reads_pages_with_reserved_bytes() {
    // 480 is the smallest usable size.
    for (page_size, reserved) in [(512, 32), (4096, 200)] {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("db");
        let conn = Connection::open(&path).unwrap();
        let mut bytes: std::ffi::c_int = reserved;
        // SAFETY: the handle is open, and SQLite reads and writes one `int`.
        let result = unsafe {
            rusqlite::ffi::sqlite3_file_control(
                conn.handle(),
                std::ptr::null(),
                rusqlite::ffi::SQLITE_FCNTL_RESERVE_BYTES,
                std::ptr::from_mut(&mut bytes).cast(),
            )
        };
        assert_eq!(result, rusqlite::ffi::SQLITE_OK);
        // The lengths cover every way to split a payload into local and overflow
        // parts.
        conn.execute_batch(&format!(
            "PRAGMA page_size={page_size};
             CREATE TABLE t(a);
             CREATE INDEX i ON t(a);
             WITH RECURSIVE c(x) AS (SELECT 0 UNION ALL SELECT x+1 FROM c WHERE x<9000)
               INSERT INTO t SELECT hex(zeroblob(x / 2)) FROM c WHERE x % 7 = 0;"
        ))
        .unwrap();
        assert_eq!(i32::from(fs::read(&path).unwrap()[20]), reserved);
        assert_same(&conn, &Database::open(&path).unwrap());
    }
}

#[test]
fn reads_headers_that_sqlite_accepts() {
    let source = TempDir::new().unwrap();
    let (conn, path) = create(
        &source,
        "CREATE TABLE t(a);
         INSERT INTO t VALUES ('héllo'), (zeroblob(10000));",
    );
    drop(conn);
    let original = fs::read(path).unwrap();
    let pages = u32::from_be_bytes(original[28..32].try_into().unwrap());
    let patch = |fields: &[(usize, u32)]| {
        let mut bytes = original.clone();
        for &(at, value) in fields {
            bytes[at..at + 4].copy_from_slice(&value.to_be_bytes());
        }
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join("db"), bytes).unwrap();
        let conn = Connection::open(dir.path().join("db")).unwrap();
        let db = Database::open(dir.path().join("db")).unwrap();
        assert_same(&conn, &db);
        assert_eq!(db.header().page_count, pages, "{fields:?}");
        assert_eq!(db.header().encoding, TextEncoding::Utf8);
    };
    // A page count is stale if version-valid-for (offset 92) is not the change
    // counter.
    patch(&[(28, 1), (92, 9999)]);
    patch(&[(28, 9999), (92, 9999)]);
    patch(&[(28, 0)]);
    // Text encoding 0, with a schema.
    patch(&[(56, 0)]);
}

#[test]
fn reads_a_wal_with_the_largest_pages() {
    let dir = TempDir::new().unwrap();
    let (conn, path) = create(
        &dir,
        "PRAGMA page_size=65536;
         PRAGMA journal_mode=WAL;
         PRAGMA wal_autocheckpoint=0;
         CREATE TABLE t(a);
         INSERT INTO t VALUES ('one'), (zeroblob(200000));",
    );
    assert!(fs::metadata(sidecar(&path, "-wal")).unwrap().len() > 65536);
    let db = Database::open(&path).unwrap();
    assert_eq!(db.header().page_size, 65536);
    assert_same(&conn, &db);
}

#[test]
fn reads_a_pending_wal_as_sqlite_does() {
    let source = TempDir::new().unwrap();
    let (conn, path) = create(
        &source,
        "PRAGMA page_size=512;
         PRAGMA journal_mode=WAL;
         PRAGMA wal_autocheckpoint=0;
         PRAGMA cache_size=5;
         CREATE TABLE t(a);
         INSERT INTO t VALUES ('one');
         WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM c WHERE x<200)
           INSERT INTO t SELECT hex(zeroblob(x)) FROM c;
         UPDATE t SET a='two' WHERE rowid=1;
         BEGIN;
         UPDATE t SET a=a||'uncommitted';
         WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM c WHERE x<200)
           INSERT INTO t SELECT hex(zeroblob(x)) FROM c;",
    );
    let database = fs::read(&path).unwrap();
    // The connection stays open, so SQLite does not checkpoint.
    let wal = fs::read(sidecar(&path, "-wal")).unwrap();
    drop(conn);

    let mut variants = vec![wal.clone(), big_endian_checksums(&wal), Vec::new()];
    for cut in [1, 40, 31, wal.len() / 2, wal.len() - 10] {
        variants.push(wal[..wal.len() - cut].to_vec());
    }
    for back in [1, 600, wal.len() / 3, wal.len() / 2, wal.len() - 20] {
        let mut broken = wal.clone();
        broken[wal.len() - back] ^= 0x10;
        variants.push(broken);
    }
    for (number, variant) in variants.iter().enumerate() {
        // SQLite writes to the files that it opens, so it gets its own copy.
        let (ours, theirs) = (TempDir::new().unwrap(), TempDir::new().unwrap());
        for dir in [&ours, &theirs] {
            fs::write(dir.path().join("db"), &database).unwrap();
            fs::write(dir.path().join("db-wal"), variant).unwrap();
        }
        let conn = Connection::open(theirs.path().join("db")).unwrap();
        let db = Database::open(ours.path().join("db")).unwrap();
        println!("variant {number}");
        assert_same(&conn, &db);
    }

    // An empty database file is empty, with or without a WAL.
    let dir = TempDir::new().unwrap();
    fs::write(dir.path().join("db"), []).unwrap();
    fs::write(dir.path().join("db-wal"), &wal).unwrap();
    let db = Database::open(dir.path().join("db")).unwrap();
    assert_eq!(db.schema().count(), 0);
    let conn = Connection::open(dir.path().join("db")).unwrap();
    assert!(query(&conn, "SELECT 0, name FROM sqlite_schema").is_empty());
}

#[test]
fn reads_empty_databases() {
    let dir = TempDir::new().unwrap();
    let empty = dir.path().join("empty");
    fs::write(&empty, []).unwrap();
    let db = Database::open(&empty).unwrap();
    assert_eq!(db.header().page_count, 0);
    assert_eq!(db.schema().count(), 0);

    let (_conn, path) = create(&dir, "PRAGMA user_version=3;");
    let db = Database::open(&path).unwrap();
    assert_eq!(db.header().user_version, 3);
    assert_eq!(db.schema().count(), 0);
}

#[test]
fn returns_the_bytes_of_invalid_text() {
    let dir = TempDir::new().unwrap();
    let (_conn, path) = create(
        &dir,
        "CREATE TABLE t(a); INSERT INTO t VALUES (CAST(x'ff41' AS TEXT));",
    );
    let db = Database::open(&path).unwrap();
    let row = db.rows(root(&db, "t")).next().unwrap().unwrap();
    assert_eq!(row.values, [Value::InvalidText(vec![0xff, 0x41])]);
}

#[test]
fn rejects_a_hot_journal_and_accepts_a_zeroed_one() {
    let source = TempDir::new().unwrap();
    let (conn, path) = create(
        &source,
        "PRAGMA journal_mode=PERSIST;
         PRAGMA cache_size=2;
         CREATE TABLE t(a);
         WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM c WHERE x<100)
           INSERT INTO t SELECT zeroblob(1000) FROM c;",
    );
    assert!(fs::metadata(sidecar(&path, "-journal")).unwrap().len() > 0);
    assert_same(&conn, &Database::open(&path).unwrap());

    conn.execute_batch("BEGIN; UPDATE t SET a=zeroblob(1001);")
        .unwrap();
    assert!(matches!(Database::open(&path), Err(Error::HotJournal)));
}

#[test]
fn rejects_files_that_are_not_databases() {
    let dir = TempDir::new().unwrap();
    let path = dir.path().join("db");
    for content in [&b"x"[..], &[0x5a; 4096]] {
        fs::write(&path, content).unwrap();
        assert!(matches!(Database::open(&path), Err(Error::NotADatabase)));
    }
    let source = TempDir::new().unwrap();
    let (_conn, path) = create(&source, "CREATE TABLE t(a);");
    let mut bytes = fs::read(path).unwrap();
    bytes[19] = 3;
    fs::write(dir.path().join("db"), bytes).unwrap();
    assert!(matches!(
        Database::open(dir.path().join("db")),
        Err(Error::UnsupportedVersion { .. })
    ));
}

#[test]
fn rejects_cycles() {
    let dir = TempDir::new().unwrap();
    let (conn, path) = create(
        &dir,
        "PRAGMA page_size=512;
         CREATE TABLE deep(a);
         WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM c WHERE x<100)
           INSERT INTO deep SELECT zeroblob(100) FROM c;
         CREATE TABLE long(a);
         INSERT INTO long VALUES (zeroblob(5000));",
    );
    let (deep, long, last): (u32, u32, u32) = {
        let db = Database::open(&path).unwrap();
        let pages = db.header().page_count;
        (root(&db, "deep"), root(&db, "long"), pages)
    };
    drop(conn);
    let original = fs::read(&path).unwrap();
    let page_start = |page: u32| (page as usize - 1) * 512;
    // The right-most child of an interior page, and the next page of the last
    // overflow page.
    for (table, at, target) in [
        (deep, page_start(deep) + 8, deep),
        (long, page_start(last), last),
    ] {
        let mut bytes = original.clone();
        bytes[at..at + 4].copy_from_slice(&target.to_be_bytes());
        fs::write(&path, bytes).unwrap();
        let db = Database::open(&path).unwrap();
        assert!(db
            .rows(table)
            .any(|row| matches!(row, Err(Error::Corrupt { .. }))));
    }
}

#[test]
fn survives_corrupt_files() {
    let source = TempDir::new().unwrap();
    let (conn, path) = create(
        &source,
        "PRAGMA page_size=512;
         CREATE TABLE t(a, b);
         CREATE INDEX i ON t(a);
         CREATE TABLE w(a PRIMARY KEY, b) WITHOUT ROWID;
         WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x+1 FROM c WHERE x<40)
           INSERT INTO t SELECT x, hex(zeroblob(x * 16)) FROM c;
         PRAGMA journal_mode=WAL;
         PRAGMA wal_autocheckpoint=0;
         INSERT INTO w SELECT a, b FROM t;",
    );
    let database = fs::read(&path).unwrap();
    let wal = fs::read(sidecar(&path, "-wal")).unwrap();
    drop(conn);

    let dir = TempDir::new().unwrap();
    let path = dir.path().join("db");
    let read = |database: &[u8], wal: &[u8]| {
        fs::write(&path, database).unwrap();
        fs::write(sidecar(&path, "-wal"), wal).unwrap();
        let Ok(db) = Database::open(&path) else {
            return;
        };
        for entry in db.schema().flatten() {
            db.rows(entry.root_page).for_each(drop);
            db.records(entry.root_page).for_each(drop);
        }
    };
    // Every byte of the database header and of the WAL header.
    for at in 0..100 {
        for value in [0, 0xff] {
            let mut damaged = database.clone();
            damaged[at] = value;
            read(&damaged, &[]);
        }
    }
    for at in 0..32 {
        let mut damaged = wal.clone();
        damaged[at] ^= 0xff;
        read(&database, &damaged);
    }
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let mut random = move |limit: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % limit as u64) as usize
    };
    for round in 0..400 {
        let mut files = [database.clone(), wal.clone()];
        // Three rounds of four damage the database, without its WAL.
        let target = usize::from(round % 4 == 0);
        if target == 0 {
            files[1].clear();
        }
        let file = &mut files[target];
        if round % 11 == 0 {
            file.truncate(random(file.len()));
        } else {
            for _ in 0..=random(8) {
                let at = random(file.len());
                file[at] = if round % 3 == 0 {
                    0xff
                } else {
                    random(256) as u8
                };
            }
        }
        read(&files[0], &files[1]);
    }
}

#[test]
fn does_not_change_any_file() {
    let source = TempDir::new().unwrap();
    let (conn, path) = create(
        &source,
        "PRAGMA journal_mode=WAL;
         PRAGMA wal_autocheckpoint=0;
         CREATE TABLE t(a);
         INSERT INTO t VALUES (1);",
    );
    let dir = TempDir::new().unwrap();
    let copy = dir.path().join("db");
    for suffix in ["", "-wal"] {
        fs::copy(sidecar(&path, suffix), sidecar(&copy, suffix)).unwrap();
        let mut permissions = fs::metadata(sidecar(&copy, suffix)).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(sidecar(&copy, suffix), permissions).unwrap();
    }
    let snapshot = || {
        let mut files: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .map(|path| (path.clone(), fs::read(path).unwrap()))
            .collect();
        files.sort();
        files
    };
    let before = snapshot();
    assert_same(&conn, &Database::open(&copy).unwrap());
    assert_eq!(snapshot(), before);
    // Windows cannot delete a read-only file.
    for (path, _) in before {
        let mut permissions = fs::metadata(&path).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        fs::set_permissions(path, permissions).unwrap();
    }
}

fn create(dir: &TempDir, sql: &str) -> (Connection, PathBuf) {
    let path = dir.path().join("db");
    let conn = Connection::open(&path).unwrap();
    conn.execute_batch(sql).unwrap();
    (conn, path)
}

/// Compares the schema and the content of every b-tree.
fn assert_same(conn: &Connection, db: &Database) {
    let schema: Vec<_> = db.schema().map(Result::unwrap).collect();
    let ours: Vec<_> = schema
        .iter()
        .map(|e| {
            let text = |s: &String| Value::Text(s.clone());
            let values = vec![
                text(&e.kind),
                text(&e.name),
                text(&e.table_name),
                Value::Integer(e.root_page.into()),
                e.sql.as_ref().map_or(Value::Null, text),
            ];
            (0, values)
        })
        .collect();
    let sql = "SELECT 0, type, name, tbl_name, rootpage, sql FROM sqlite_schema ORDER BY rowid";
    assert_eq!(ours, query(conn, sql));

    for entry in schema {
        let name = &entry.name;
        if entry.kind == "table" && !entry.sql.as_ref().unwrap().contains("WITHOUT ROWID") {
            let rows: Vec<_> = db
                .rows(entry.root_page)
                .map(|row| row.map(|row| (row.rowid, row.values)).unwrap())
                .collect();
            let sql = format!("SELECT rowid, * FROM \"{name}\" ORDER BY rowid");
            assert_eq!(rows, query(conn, &sql), "{name}");
        } else if entry.kind == "table" {
            // The tests declare the primary key columns first.
            let records: Vec<_> = db
                .records(entry.root_page)
                .map(|record| (0, record.unwrap()))
                .collect();
            let sql = format!("SELECT 0, * FROM \"{name}\" ORDER BY 2, 3");
            assert_eq!(records, query(conn, &sql), "{name}");
        } else if entry.kind == "index" && entry.sql.is_some() {
            let columns: Vec<String> = conn
                .prepare("SELECT '\"' || name || '\"' FROM pragma_index_info(?1) ORDER BY seqno")
                .unwrap()
                .query_map([name], |row| row.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect();
            let columns = columns.join(", ");
            let records: Vec<_> = db
                .records(entry.root_page)
                .map(|record| (0, record.unwrap()))
                .collect();
            let sql = format!(
                "SELECT 0, {columns}, rowid FROM \"{}\" ORDER BY {columns}, rowid",
                entry.table_name
            );
            assert_eq!(records, query(conn, &sql), "{name}");
        }
    }
}

/// Returns the first column as a number, and the other columns as values.
fn query(conn: &Connection, sql: &str) -> Vec<(i64, Vec<Value>)> {
    let mut statement = conn.prepare(sql).unwrap();
    let columns = statement.column_count();
    statement
        .query_map([], |row| {
            let values = (1..columns)
                .map(|column| {
                    Ok(match row.get_ref(column)? {
                        ValueRef::Null => Value::Null,
                        ValueRef::Integer(i) => Value::Integer(i),
                        ValueRef::Real(f) => Value::Real(f),
                        ValueRef::Text(t) => Value::Text(String::from_utf8(t.to_vec()).unwrap()),
                        ValueRef::Blob(b) => Value::Blob(b.to_vec()),
                    })
                })
                .collect::<rusqlite::Result<_>>()?;
            Ok((row.get(0)?, values))
        })
        .unwrap()
        .map(Result::unwrap)
        .collect()
}

fn root(db: &Database, table: &str) -> u32 {
    db.schema()
        .map(Result::unwrap)
        .find(|entry| entry.name == table)
        .unwrap()
        .root_page
}

fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

/// Rewrites a little-endian WAL to use big-endian checksum words.
fn big_endian_checksums(wal: &[u8]) -> Vec<u8> {
    fn add(sum: &mut (u32, u32), data: &[u8]) {
        for pair in data.chunks_exact(8) {
            let word = |at: usize| u32::from_be_bytes(pair[at..at + 4].try_into().unwrap());
            sum.0 = sum.0.wrapping_add(word(0)).wrapping_add(sum.1);
            sum.1 = sum.1.wrapping_add(word(4)).wrapping_add(sum.0);
        }
    }
    fn put(target: &mut [u8], sum: (u32, u32)) {
        target[..4].copy_from_slice(&sum.0.to_be_bytes());
        target[4..8].copy_from_slice(&sum.1.to_be_bytes());
    }
    let mut wal = wal.to_vec();
    wal[3] |= 1;
    let page_size = u32::from_be_bytes(wal[8..12].try_into().unwrap()) as usize;
    let mut sum = (0, 0);
    add(&mut sum, &wal[..24]);
    put(&mut wal[24..32], sum);
    for frame in wal[32..].chunks_exact_mut(24 + page_size) {
        add(&mut sum, &frame[..8]);
        add(&mut sum, &frame[24..]);
        put(&mut frame[16..24], sum);
    }
    wal
}
