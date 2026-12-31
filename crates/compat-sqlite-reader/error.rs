/// Why a database cannot be read.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("I/O error")]
    Io(#[from] std::io::Error),
    #[error(
        "the file is not a SQLite database (an encrypted database looks the same as other data)"
    )]
    NotADatabase,
    #[error("unsupported {what}: {value}")]
    UnsupportedVersion { what: &'static str, value: u32 },
    #[error(
        "the database has a hot rollback journal: open it with SQLite to roll back the unfinished \
         transaction, then try again"
    )]
    HotJournal,
    /// `page` is the page where the problem is.
    #[error("corrupt database at page {page}: {reason}")]
    Corrupt { page: u32, reason: &'static str },
}

impl Error {
    pub(crate) fn corrupt(page: u32, reason: &'static str) -> Self {
        Self::Corrupt { page, reason }
    }
}
