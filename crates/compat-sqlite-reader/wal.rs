//! Reads a `-wal` file without its `-shm` index.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Mutex;

use crate::Error;

const HEADER_SIZE: usize = 32;
const FRAME_HEADER_SIZE: usize = 24;
/// The low bit of the magic number is set if the checksums use big-endian words.
const MAGIC: u32 = 0x377f_0682;
const VERSION: u32 = 3_007_000;

/// The committed content of a WAL. Page data stays in the file.
pub(crate) struct Wal {
    file: Mutex<File>,
    page_size: u32,
    /// The size of the database after the last commit, in pages.
    page_count: u32,
    /// Page number to the offset of the page data of its latest committed frame.
    frames: HashMap<u32, u64>,
}

impl Wal {
    /// Returns `None` if there is no committed frame. As SQLite does, it ignores
    /// an invalid header and all frames from the first invalid one.
    pub(crate) fn open(path: &Path) -> Result<Option<Self>, Error> {
        let file = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let mut reader = BufReader::new(&file);
        let mut header = [0; HEADER_SIZE];
        if !read_full(&mut reader, &mut header)? {
            return Ok(None);
        }
        let magic = word(&header, 0);
        let page_size = word(&header, 8);
        if magic & !1 != MAGIC
            || !(512..=65536).contains(&page_size)
            || !page_size.is_power_of_two()
        {
            return Ok(None);
        }
        let big_endian = magic & 1 == 1;
        let mut sum = checksum((0, 0), &header[..24], big_endian);
        if sum != (word(&header, 24), word(&header, 28)) {
            return Ok(None);
        }
        if word(&header, 4) != VERSION {
            return Err(Error::UnsupportedVersion {
                what: "WAL version",
                value: word(&header, 4),
            });
        }

        let mut frames = HashMap::new();
        let mut uncommitted = Vec::new();
        let mut page_count = 0;
        let mut frame = vec![0; FRAME_HEADER_SIZE + page_size as usize];
        let mut offset = HEADER_SIZE as u64;
        while read_full(&mut reader, &mut frame)? {
            let number = word(&frame, 0);
            sum = checksum(sum, &frame[..8], big_endian);
            sum = checksum(sum, &frame[FRAME_HEADER_SIZE..], big_endian);
            if number == 0
                || frame[8..16] != header[16..24]
                || sum != (word(&frame, 16), word(&frame, 20))
            {
                break;
            }
            uncommitted.push((number, offset + FRAME_HEADER_SIZE as u64));
            let commit_size = word(&frame, 4);
            if commit_size != 0 {
                page_count = commit_size;
                frames.extend(uncommitted.drain(..));
            }
            offset += frame.len() as u64;
        }
        Ok((page_count != 0).then(|| Self {
            file: Mutex::new(file),
            page_size,
            page_count,
            frames,
        }))
    }

    pub(crate) fn page_size(&self) -> u32 {
        self.page_size
    }

    pub(crate) fn page_count(&self) -> u32 {
        self.page_count
    }

    /// The size of the page data that the committed frames give.
    pub(crate) fn stored_bytes(&self) -> u64 {
        self.frames.len() as u64 * u64::from(self.page_size)
    }

    pub(crate) fn frame_offset(&self, number: u32) -> Option<u64> {
        self.frames.get(&number).copied()
    }

    /// Fills `buffer` from the start of a page that has a frame.
    pub(crate) fn read(&self, number: u32, buffer: &mut [u8]) -> Result<(), Error> {
        let offset = self
            .frame_offset(number)
            .ok_or_else(|| Error::corrupt(number, "the page is not in the WAL"))?;
        let mut file = self
            .file
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        file.seek(SeekFrom::Start(offset))?;
        file.read_exact(buffer)?;
        Ok(())
    }
}

/// Returns false at the end of the file.
fn read_full(reader: &mut impl Read, buffer: &mut [u8]) -> io::Result<bool> {
    match reader.read_exact(buffer) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => Ok(false),
        Err(error) => Err(error),
    }
}

/// The cumulative checksum of the WAL format. The length of `data` is a multiple of 8.
fn checksum(mut sum: (u32, u32), data: &[u8], big_endian: bool) -> (u32, u32) {
    let decode = if big_endian {
        u32::from_be_bytes
    } else {
        u32::from_le_bytes
    };
    for pair in data.chunks_exact(8) {
        let first = decode([pair[0], pair[1], pair[2], pair[3]]);
        let second = decode([pair[4], pair[5], pair[6], pair[7]]);
        sum.0 = sum.0.wrapping_add(first).wrapping_add(sum.1);
        sum.1 = sum.1.wrapping_add(second).wrapping_add(sum.0);
    }
    sum
}

/// A big-endian word of a header. The caller makes sure that it is in range.
fn word(bytes: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}
