//! A small, synchronous, read-only reader of SQLite database files.
//!
//! The reader never creates, changes or deletes a file. It takes no SQLite
//! locks, so **the database and its `-wal` and `-journal` files must not change
//! while a [`Database`] is open**. Results are not defined if another process
//! writes to them.
//!
//! # Values are in storage order
//!
//! [`Database::rows`] and [`Database::records`] return values as the file
//! stores them. To map them to declared columns, the caller must parse the SQL
//! of the schema:
//!
//! - An `INTEGER PRIMARY KEY` column reads as [`Value::Null`]. The rowid holds
//!   its value.
//! - A row that is older than an `ALTER TABLE ADD COLUMN` can have fewer values
//!   than the table has columns.
//! - A `WITHOUT ROWID` table is an index b-tree, so read it with
//!   [`Database::records`]. Its primary key columns come first.
//! - A generated `VIRTUAL` column is not stored.
//! - A `REAL` column can store a whole number as [`Value::Integer`].

#![forbid(unsafe_code)]

mod btree;
mod error;
mod pager;
mod record;
mod wal;

use std::path::Path;

pub use error::Error;
pub use pager::{Header, TextEncoding};
pub use record::Value;

use btree::{Cursor, Tree};
use pager::Pager;

/// The root page of the `sqlite_schema` table.
const SCHEMA_ROOT: u32 = 1;

/// An open SQLite database.
pub struct Database {
    pager: Pager,
}

impl Database {
    /// Opens the database at `path` read-only, with its `-wal` file if there is one.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, Error> {
        Ok(Self {
            pager: Pager::open(path.as_ref())?,
        })
    }

    pub fn header(&self) -> &Header {
        self.pager.header()
    }

    /// The entries of `sqlite_schema`, in rowid order.
    pub fn schema(&self) -> Schema<'_> {
        Schema {
            rows: self.rows(SCHEMA_ROOT),
        }
    }

    /// The rows of the rowid table with this root page, in rowid order.
    pub fn rows(&self, root_page: u32) -> Rows<'_> {
        Rows {
            cursor: Cursor::new(&self.pager, Tree::Table, root_page),
        }
    }

    /// The records of the index b-tree with this root page, in key order. Use it
    /// for indexes and for `WITHOUT ROWID` tables.
    pub fn records(&self, root_page: u32) -> Records<'_> {
        Records {
            cursor: Cursor::new(&self.pager, Tree::Index, root_page),
        }
    }
}

/// An entry of `sqlite_schema`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SchemaEntry {
    /// `table`, `index`, `view` or `trigger`.
    pub kind: String,
    pub name: String,
    pub table_name: String,
    /// 0 for an entry without a b-tree: a view, a trigger or a virtual table.
    pub root_page: u32,
    /// `None` for an index that a constraint creates.
    pub sql: Option<String>,
}

/// A row of a rowid table.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub rowid: i64,
    pub values: Vec<Value>,
}

/// Iterator of [`Database::schema`]. It stops after the first error.
pub struct Schema<'a> {
    rows: Rows<'a>,
}

impl Iterator for Schema<'_> {
    type Item = Result<SchemaEntry, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        let entry = self.rows.next()?.and_then(schema_entry);
        if entry.is_err() {
            self.rows.cursor.stop();
        }
        Some(entry)
    }
}

/// Iterator of [`Database::rows`]. It stops after the first error.
pub struct Rows<'a> {
    cursor: Cursor<'a>,
}

impl Iterator for Rows<'_> {
    type Item = Result<Row, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        let row = self.cursor.next_record().transpose()?;
        Some(row.map(|(rowid, values)| Row { rowid, values }))
    }
}

/// Iterator of [`Database::records`]. It stops after the first error.
pub struct Records<'a> {
    cursor: Cursor<'a>,
}

impl Iterator for Records<'_> {
    type Item = Result<Vec<Value>, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        let record = self.cursor.next_record().transpose()?;
        Some(record.map(|(_, values)| values))
    }
}

fn schema_entry(row: Row) -> Result<SchemaEntry, Error> {
    let invalid = || Error::corrupt(SCHEMA_ROOT, "invalid sqlite_schema entry");
    let Ok([Value::Text(kind), Value::Text(name), Value::Text(table_name), root_page, sql]) =
        <[Value; 5]>::try_from(row.values)
    else {
        return Err(invalid());
    };
    let root_page = match root_page {
        Value::Null => 0,
        Value::Integer(page) => u32::try_from(page).map_err(|_| invalid())?,
        _ => return Err(invalid()),
    };
    let sql = match sql {
        Value::Null => None,
        Value::Text(sql) => Some(sql),
        _ => return Err(invalid()),
    };
    Ok(SchemaEntry {
        kind,
        name,
        table_name,
        root_page,
        sql,
    })
}
