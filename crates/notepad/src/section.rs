//! Bound the work RichEdit does on the UI thread for very large logs. The full
//! UTF-8 text remains authoritative outside the current editable byte range.
use std::ops::Range;
const CHUNK: usize = 128 * 1024;
#[derive(Clone)]
pub struct Section {
    pub bytes: Range<usize>,
    pub line: isize,
    pub offset: i32,
}
impl Section {
    pub fn at(s: &str, start: usize) -> Self {
        let end = if start == 0 && s.len() <= 2 * 1024 * 1024 {
            s.len()
        } else {
            let split = s.floor_char_boundary((start + CHUNK).min(s.len()));
            if split == s.len() {
                split
            } else {
                s[start..split]
                    .rfind('\n')
                    .filter(|&i| i > CHUNK / 2)
                    .map_or(split, |i| start + i + 1)
            }
        };
        let prefix = &s[..start];
        Self {
            bytes: start..end,
            line: prefix.as_bytes().iter().filter(|&&b| b == b'\n').count() as isize,
            offset: prefix.encode_utf16().count() as i32,
        }
    }
    pub fn previous(&self, s: &str) -> usize {
        let end = self.bytes.start;
        let start = s.ceil_char_boundary(end.saturating_sub(CHUNK));
        if start == 0 {
            return 0;
        }
        s[start..end]
            .find('\n')
            .filter(|&i| i < CHUNK / 2)
            .map_or(start, |i| start + i + 1)
    }
    pub fn whole(&self, s: &str) -> bool {
        self.bytes == (0..s.len())
    }
    pub fn write(&mut self, s: &mut String, part: &str) {
        s.replace_range(self.bytes.clone(), part);
        self.bytes.end = self.bytes.start + part.len();
    }
    pub fn containing(s: &str, start: i32, end: i32) -> Self {
        let first = byte(s, start);
        let last = byte(s, end);
        let left = s.ceil_char_boundary(first.saturating_sub(CHUNK / 4));
        let at = s[left..first].rfind('\n').map_or(left, |i| left + i + 1);
        let mut section = Self::at(s, at);
        section.bytes.end = section.bytes.end.max(last);
        section
    }
}
fn byte(s: &str, n: i32) -> usize {
    let mut at = 0;
    for (i, c) in s.char_indices() {
        if at >= n {
            return i;
        }
        at += c.len_utf16() as i32;
    }
    s.len()
}
#[test]
fn editing_sections_preserves_both_neighbors() {
    let mut s = "بداية 🚀\n".repeat(200000);
    let original = s.clone();
    let first = Section::at(&s, 0);
    let mut second = Section::at(&s, first.bytes.end);
    let suffix = second.bytes.end;
    second.write(&mut s, "Hi\n");
    assert_eq!(&s[..first.bytes.end], &original[..first.bytes.end]);
    assert_eq!(&s[second.bytes.end..], &original[suffix..]);
    assert_eq!(second.previous(&s), 0);
}
