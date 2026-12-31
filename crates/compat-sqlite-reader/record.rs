//! Decodes the record format.

use crate::pager::TextEncoding;

/// The largest column limit that SQLite can be built with. Without it, a long
/// record of NULLs makes a very large allocation.
const MAX_COLUMNS: usize = 32767;

/// A stored value.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Integer(i64),
    Real(f64),
    Text(String),
    /// Text that is not valid in the encoding of the database, as the file stores
    /// it. SQLite can store such text. The caller decides what to do with it.
    InvalidText(Vec<u8>),
    Blob(Vec<u8>),
}

/// Returns `None` if the record is not valid.
pub(crate) fn decode(payload: &[u8], encoding: TextEncoding) -> Option<Vec<Value>> {
    let (header_size, size) = read_varint(payload)?;
    let header_size = usize::try_from(header_size).ok()?;
    let mut types = payload.get(size..header_size)?;
    let mut body = &payload[header_size..];
    let mut values = Vec::new();
    while !types.is_empty() {
        let (serial_type, size) = read_varint(types)?;
        types = &types[size..];
        let length = match serial_type {
            0 | 8 | 9 => 0,
            1..=4 => serial_type,
            5 => 6,
            6 | 7 => 8,
            10 | 11 => return None,
            _ => (serial_type - 12) / 2,
        };
        let length = usize::try_from(length).ok()?;
        let bytes = body.get(..length)?;
        body = &body[length..];
        values.push(match serial_type {
            0 => Value::Null,
            1..=6 => Value::Integer(integer(bytes)),
            7 => {
                let real = f64::from_bits(integer(bytes) as u64);
                // SQLite reads a stored NaN as NULL.
                if real.is_nan() {
                    Value::Null
                } else {
                    Value::Real(real)
                }
            }
            8 => Value::Integer(0),
            9 => Value::Integer(1),
            _ if serial_type % 2 == 0 => Value::Blob(bytes.to_vec()),
            _ => text(bytes, encoding),
        });
        if values.len() > MAX_COLUMNS {
            return None;
        }
    }
    body.is_empty().then_some(values)
}

/// Returns the value and the number of bytes that it uses.
pub(crate) fn read_varint(bytes: &[u8]) -> Option<(u64, usize)> {
    let mut value = 0;
    for (index, &byte) in bytes.iter().take(9).enumerate() {
        // The ninth byte gives all of its bits.
        if index == 8 {
            return Some(((value << 8) | u64::from(byte), 9));
        }
        value = (value << 7) | u64::from(byte & 0x7f);
        if byte & 0x80 == 0 {
            return Some((value, index + 1));
        }
    }
    None
}

/// A big-endian two's complement integer of 1 to 8 bytes.
fn integer(bytes: &[u8]) -> i64 {
    let sign = if bytes[0] & 0x80 == 0 { 0 } else { -1 };
    bytes
        .iter()
        .fold(sign, |value, &byte| (value << 8) | i64::from(byte))
}

fn text(bytes: &[u8], encoding: TextEncoding) -> Value {
    let decoded = match encoding {
        TextEncoding::Utf8 => std::str::from_utf8(bytes).ok().map(str::to_owned),
        TextEncoding::Utf16Le => utf16(bytes, u16::from_le_bytes),
        TextEncoding::Utf16Be => utf16(bytes, u16::from_be_bytes),
    };
    decoded.map_or_else(|| Value::InvalidText(bytes.to_vec()), Value::Text)
}

fn utf16(bytes: &[u8], decode: fn([u8; 2]) -> u16) -> Option<String> {
    if bytes.len() % 2 != 0 {
        return None;
    }
    let units = bytes.chunks_exact(2).map(|pair| decode([pair[0], pair[1]]));
    char::decode_utf16(units).collect::<Result<_, _>>().ok()
}
