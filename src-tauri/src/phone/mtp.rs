//! A whole folder in one reply: MTP's GetObjectPropList, sent through Windows' driver.
//!
//! The driver itself asks a phone about files one at a time, about 6 ms each. Android
//! phones can also answer for every item in a folder at once. This module reads that answer
//! (a list of object handle, property, type and value); `wpd` sends the request.

use std::collections::HashMap;

use super::Object;

pub const GET_OBJECT_PROP_LIST: u32 = 0x9805;
pub const OK: u32 = 0x2001;

const STORAGE_FOLDER: u64 = 0x3001;
pub const FORMAT: u16 = 0xDC02;
const PROTECTION: u16 = 0xDC03;
const SIZE: u16 = 0xDC04;
const FILE_NAME: u16 = 0xDC07;
const MODIFIED: u16 = 0xDC09;
/// What Sift asks for, besides the kinds, when a folder is too big for everything at once.
pub const NEEDED: [u16; 4] = [PROTECTION, SIZE, FILE_NAME, MODIFIED];

/// The driver names an object "o" and its MTP handle in hexadecimal.
pub fn handle_of(id: &str) -> Option<u32> {
    u32::from_str_radix(id.strip_prefix('o')?, 16).ok()
}

fn id_of(handle: u32) -> String {
    format!("o{handle:X}")
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn number(&mut self, bytes: usize) -> Option<u64> {
        let (head, rest) = self.0.split_at_checked(bytes)?;
        self.0 = rest;
        Some(head.iter().take(8).rev().fold(0, |n, b| (n << 8) | *b as u64))
    }
    fn text(&mut self) -> Option<String> {
        let chars = self.number(1)? as usize;
        let units: Vec<u16> = (0..chars).map(|_| self.number(2).map(|n| n as u16)).collect::<Option<_>>()?;
        Some(String::from_utf16_lossy(&units).trim_end_matches('\0').to_string())
    }
}

enum Value {
    Number(u64),
    Text(String),
    Other,
}

fn width(kind: u16) -> Option<usize> {
    Some(match kind {
        1 | 2 => 1,
        3 | 4 => 2,
        5 | 6 => 4,
        7 | 8 => 8,
        9 | 10 => 16,
        _ => return None,
    })
}

fn value(r: &mut Reader, kind: u16) -> Option<Value> {
    if kind == 0xFFFF {
        return r.text().map(Value::Text);
    }
    if kind & 0x4000 != 0 {
        let n = r.number(4)? as usize;
        let bytes = n.checked_mul(width(kind & !0x4000)?)?;
        r.0 = r.0.get(bytes..)?;
        return Some(Value::Other);
    }
    r.number(width(kind)?).map(Value::Number)
}

/// How many values an answer holds.
pub fn count(data: &[u8]) -> Option<u64> {
    Reader(data).number(4)
}

/// The items of `folder` (whose own entry comes along and is left out), from one or more
/// answers. `date` turns MTP's local date text into Unix milliseconds. `None` if the answer is cut
/// short, malformed, or lacks something Sift needs; the folder is then read the slow way.
pub fn parse(folder: u32, answers: &[Vec<u8>], date: impl Fn(&str) -> Option<i64>) -> Option<Vec<Object>> {
    #[derive(Default)]
    struct Raw {
        name: Option<String>,
        format: Option<u64>,
        size: Option<u64>,
        modified: Option<String>,
        protection: u64,
    }
    let mut order = Vec::new();
    let mut raw: HashMap<u32, Raw> = HashMap::new();
    for data in answers {
        let mut r = Reader(data);
        for _ in 0..r.number(4)? {
            let handle = r.number(4)? as u32;
            let property = r.number(2)? as u16;
            let kind = r.number(2)? as u16;
            let value = value(&mut r, kind)?;
            let o = raw.entry(handle).or_insert_with(|| {
                order.push(handle);
                Raw::default()
            });
            match (property, value) {
                (FILE_NAME, Value::Text(s)) => o.name = Some(s),
                (MODIFIED, Value::Text(s)) => o.modified = Some(s),
                (FORMAT, Value::Number(n)) => o.format = Some(n),
                (SIZE, Value::Number(n)) => o.size = Some(n),
                (PROTECTION, Value::Number(n)) => o.protection = n,
                _ => {}
            }
        }
    }
    order
        .into_iter()
        .filter(|handle| *handle != folder)
        .map(|handle| {
            let o = raw.remove(&handle)?;
            let is_dir = o.format? == STORAGE_FOLDER;
            Some(Object {
                id: id_of(handle),
                name: o.name.filter(|n| !n.is_empty())?,
                is_dir,
                size: if is_dir { 0 } else { o.size? },
                modified_ms: o.modified.as_deref().and_then(&date),
                hidden: false,
                system: false,
                can_delete: o.protection == 0,
                twin: false,
            })
        })
        .collect()
}

/// `YYYYMMDDThhmmss`, then perhaps a fraction or time zone, as year to second.
pub fn date_parts(s: &str) -> Option<[u16; 6]> {
    if s.as_bytes().get(8) != Some(&b'T') {
        return None;
    }
    let n = |a: usize, b: usize| s.get(a..b)?.parse().ok();
    Some([n(0, 4)?, n(4, 6)?, n(6, 8)?, n(9, 11)?, n(11, 13)?, n(13, 15)?])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Vec<u8> {
        let mut v = vec![s.encode_utf16().count() as u8 + 1];
        v.extend(s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes));
        v
    }

    fn row(handle: u32, property: u16, kind: u16, value: Vec<u8>) -> Vec<u8> {
        [handle.to_le_bytes().to_vec(), property.to_le_bytes().to_vec(), kind.to_le_bytes().to_vec(), value].concat()
    }

    fn answer(rows: &[Vec<u8>]) -> Vec<u8> {
        [(rows.len() as u32).to_le_bytes().to_vec(), rows.concat()].concat()
    }

    fn rows() -> Vec<Vec<u8>> {
        let mut out = vec![row(7, FORMAT, 4, vec![1, 0x30]), row(7, FILE_NAME, 0xFFFF, text("DCIM"))];
        for (h, format, name) in [(8, 0x3001u16, "Trip"), (0x1F, 0x3801, "é.jpg")] {
            out.push(row(h, FORMAT, 4, format.to_le_bytes().to_vec()));
            out.push(row(h, 0xDC41, 10, vec![9; 16]));
            out.push(row(h, 0xDABC, 0x4004, vec![2, 0, 0, 0, 1, 1, 2, 2]));
            out.push(row(h, SIZE, 8, 5_000_000_000u64.to_le_bytes().to_vec()));
            out.push(row(h, FILE_NAME, 0xFFFF, text(name)));
            out.push(row(h, MODIFIED, 0xFFFF, text("20261229T101112")));
            out.push(row(h, PROTECTION, 4, vec![(h == 8) as u8, 0]));
        }
        out
    }

    #[test]
    fn reads_a_folder_without_the_folder_itself() {
        let got = parse(7, &[answer(&rows())], |s| Some(s.len() as i64)).unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!((got[0].id.as_str(), got[0].is_dir, got[0].size, got[0].can_delete), ("o8", true, 0, false));
        assert_eq!((got[1].id.as_str(), got[1].name.as_str(), got[1].size, got[1].modified_ms), ("o1F", "é.jpg", 5_000_000_000, Some(15)));
        // The same from one answer for each property.
        let split: Vec<_> = rows().chunks(1).map(answer).collect();
        assert_eq!(parse(7, &split, |s| Some(s.len() as i64)).unwrap(), got);
    }

    #[test]
    fn incomplete_answers_are_refused() {
        let whole = answer(&rows());
        for cut in 0..whole.len() {
            assert!(parse(7, &[whole[..cut].to_vec()], |_| None).is_none(), "cut at {cut}");
        }
        let no_size: Vec<_> = rows().into_iter().filter(|r| r[4..6] != SIZE.to_le_bytes()).collect();
        assert!(parse(7, &[answer(&no_size)], |_| None).is_none());
        assert_eq!(parse(7, &[answer(&[])], |_| None), Some(vec![]));
        // A count that promises far more than there is.
        assert!(parse(7, &[vec![0xFF; 40]], |_| None).is_none());
    }

    #[test]
    fn handles_and_dates() {
        assert_eq!((handle_of("o1F"), handle_of("s10001"), handle_of("DEVICE")), (Some(0x1F), None, None));
        assert_eq!(date_parts("20261229T101112.0Z"), Some([2026, 12, 29, 10, 11, 12]));
        assert_eq!((date_parts(""), date_parts("20261229"), date_parts("2026122éT101112")), (None, None, None));
    }
}
