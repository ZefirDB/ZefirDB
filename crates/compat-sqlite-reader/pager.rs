//! Opens the database files and reads pages.

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::wal::Wal;
use crate::Error;

const MAGIC: &[u8; 16] = b"SQLite format 3\0";
const HEADER_SIZE: usize = 100;
/// SQLite zeroes this many bytes of a journal that it keeps (`journal_mode=PERSIST`).
const JOURNAL_HEADER_SIZE: u64 = 28;
/// SQLite locks the byte at this offset, so the page that has it holds no data.
const LOCK_BYTE: u64 = 0x4000_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextEncoding {
    Utf8,
    Utf16Le,
    Utf16Be,
}

/// The metadata of the database header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    pub page_size: u32,
    /// 0 for an empty file.
    pub page_count: u32,
    pub encoding: TextEncoding,
    pub user_version: i32,
    pub application_id: i32,
}

pub(crate) struct Pager {
    file: Mutex<File>,
    wal: Option<Wal>,
    header: Header,
    /// The page size without the reserved bytes at the end of each page.
    usable_size: usize,
    max_payload: u64,
}

impl Pager {
    pub(crate) fn open(path: &Path) -> Result<Self, Error> {
        // SQLite puts the sidecar files next to the target of a symbolic link.
        let path = fs::canonicalize(path)?;
        reject_hot_journal(&sidecar(&path, "-journal"))?;
        let mut file = File::open(&path)?;
        let len = file.metadata()?.len();
        // SQLite treats an empty file as an empty database, and ignores its WAL.
        if len == 0 {
            return Ok(Self {
                file: Mutex::new(file),
                wal: None,
                header: Header {
                    page_size: 4096,
                    page_count: 0,
                    encoding: TextEncoding::Utf8,
                    user_version: 0,
                    application_id: 0,
                },
                usable_size: 4096,
                max_payload: 0,
            });
        }

        let mut wal = Wal::open(&sidecar(&path, "-wal"))?;
        let mut bytes = [0; HEADER_SIZE];
        let first_page_in_wal = wal
            .as_mut()
            .is_some_and(|wal| wal.frame_offset(1).is_some());
        match wal.as_mut().filter(|_| first_page_in_wal) {
            Some(wal) => wal.read(1, &mut bytes)?,
            None => {
                if len < HEADER_SIZE as u64 {
                    return Err(Error::NotADatabase);
                }
                file.read_exact(&mut bytes)?;
            }
        }
        let (mut header, usable_size) = parse_header(&bytes)?;

        let file_pages = match &wal {
            Some(wal) if wal.page_size() != header.page_size => {
                return Err(Error::corrupt(1, "the WAL has a different page size"));
            }
            Some(wal) => wal.page_count(),
            None => u32::try_from(len.div_ceil(header.page_size.into()))
                .map_err(|_| Error::corrupt(1, "the file is too large"))?,
        };
        // The page count of the header is valid only if the version that wrote
        // it also wrote the last change.
        if header.page_count == 0 || bytes[24..28] != bytes[92..96] {
            header.page_count = file_pages;
        } else if header.page_count > file_pages {
            return Err(Error::corrupt(1, "the file is shorter than the database"));
        }

        // Each page of a payload is in the database file or in the WAL. The page
        // count can be larger than both, if a WAL gives a false one.
        let stored = len + wal.as_ref().map_or(0, Wal::stored_bytes);
        let max_payload = (u64::from(header.page_count) * usable_size as u64)
            .min(stored)
            // SQLite cannot store a longer payload.
            .min(i32::MAX as u64);
        Ok(Self {
            file: Mutex::new(file),
            wal,
            header,
            usable_size,
            max_payload,
        })
    }

    pub(crate) fn header(&self) -> &Header {
        &self.header
    }

    pub(crate) fn usable_size(&self) -> usize {
        self.usable_size
    }

    /// The length that no payload of this database can exceed.
    pub(crate) fn max_payload(&self) -> u64 {
        self.max_payload
    }

    /// Returns the usable bytes of a page.
    pub(crate) fn read_page(&self, number: u32) -> Result<Vec<u8>, Error> {
        let page_size = u64::from(self.header.page_size);
        if number == 0 || number > self.header.page_count {
            return Err(Error::corrupt(number, "page number out of range"));
        }
        if u64::from(number) == LOCK_BYTE / page_size + 1 {
            return Err(Error::corrupt(number, "pointer to the lock-byte page"));
        }
        let mut page = vec![0; self.usable_size];
        match &self.wal {
            Some(wal) if wal.frame_offset(number).is_some() => wal.read(number, &mut page)?,
            _ => {
                let mut file = self
                    .file
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                file.seek(SeekFrom::Start(u64::from(number - 1) * page_size))?;
                file.read_exact(&mut page)
                    .map_err(|error| match error.kind() {
                        io::ErrorKind::UnexpectedEof => {
                            Error::corrupt(number, "the page is truncated")
                        }
                        _ => error.into(),
                    })?;
            }
        }
        Ok(page)
    }
}

/// A journal with a header can hold the only copy of pages that an unfinished
/// transaction overwrote. SQLite ignores some such journals, for example when
/// their super-journal is gone. This function rejects all of them.
fn reject_hot_journal(path: &Path) -> Result<(), Error> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    let mut start = Vec::new();
    file.take(JOURNAL_HEADER_SIZE).read_to_end(&mut start)?;
    if start.iter().any(|&byte| byte != 0) {
        return Err(Error::HotJournal);
    }
    Ok(())
}

fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    name.into()
}

/// Returns the header and the usable size of a page. `page_count` holds the raw
/// value of the file.
fn parse_header(bytes: &[u8; HEADER_SIZE]) -> Result<(Header, usize), Error> {
    if !bytes.starts_with(MAGIC) {
        return Err(Error::NotADatabase);
    }
    let word =
        |at: usize| u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
    let page_size = match u16::from_be_bytes([bytes[16], bytes[17]]) {
        1 => 65536,
        size => u32::from(size),
    };
    if page_size < 512 || !page_size.is_power_of_two() {
        return Err(Error::corrupt(1, "invalid page size"));
    }
    if !matches!(bytes[19], 1 | 2) {
        return Err(Error::UnsupportedVersion {
            what: "read version",
            value: bytes[19].into(),
        });
    }
    let usable_size = page_size as usize - usize::from(bytes[20]);
    if usable_size < 480 {
        return Err(Error::corrupt(1, "too many reserved bytes"));
    }
    if bytes[21..24] != [64, 32, 32] {
        return Err(Error::corrupt(1, "invalid payload fractions"));
    }
    let schema_format = word(44);
    if schema_format > 4 {
        return Err(Error::UnsupportedVersion {
            what: "schema format",
            value: schema_format,
        });
    }
    let encoding = match word(56) {
        // SQLite reads 0 as UTF-8.
        0 | 1 => TextEncoding::Utf8,
        2 => TextEncoding::Utf16Le,
        3 => TextEncoding::Utf16Be,
        _ => return Err(Error::corrupt(1, "invalid text encoding")),
    };
    let header = Header {
        page_size,
        page_count: word(28),
        encoding,
        user_version: word(60) as i32,
        application_id: word(68) as i32,
    };
    Ok((header, usable_size))
}
