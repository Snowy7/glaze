//! A bounded, line-oriented comparison. Keep both versions untouched until the user chooses.
use crate::document::Document;
use anyhow::Result;
use std::path::Path;

pub fn disk(mine: &Document, path: &Path) -> Result<String> {
    let other = Document::open(path.into())?;
    let mut lines = changes(&mine.text, &other.text);
    if (mine.ending, mine.encoding, mine.unmarked) != (other.ending, other.encoding, other.unmarked) {
        let format = |doc: &Document| format!("{}{} · {}", doc.encoding.name(), if doc.unmarked { " without BOM" } else { "" }, doc.ending.name());
        lines.insert_str(0, &format!("− {}\n+ {}\n", format(mine), format(&other)));
    }
    if lines.is_empty() {
        lines.push_str("The text and file format are the same.");
    }
    Ok(lines)
}

fn changes(mine: &str, disk: &str) -> String {
    let mut left = mine.split('\n').enumerate().peekable();
    let mut right = disk.split('\n').enumerate().peekable();
    let mut out = String::new();
    while left.peek().is_some() || right.peek().is_some() {
        if out.len() > 120_000 {
            out.push_str("More changes follow. Save a copy to compare both files in full.");
            break;
        }
        let a = left.peek().copied();
        let b = right.peek().copied();
        if a.map(|(_, s)| s) == b.map(|(_, s)| s) {
            left.next();
            right.next();
            continue;
        }
        let mut add = |sign, (i, s): (usize, &str)| {
            let end = s.floor_char_boundary(2048);
            let more = if end < s.len() { "…" } else { "" };
            out.push_str(&format!("{sign} {}    {}{more}\n", i + 1, &s[..end]));
        };
        // Look ahead a short distance to realign after inserted or removed lines.
        let skip_left = b.and_then(|(_, line)| left.clone().take(32).position(|(_, s)| s == line)).unwrap_or(32);
        let skip_right = a.and_then(|(_, line)| right.clone().take(32).position(|(_, s)| s == line)).unwrap_or(32);
        if skip_left <= skip_right && let Some(line) = left.next() {
            add('−', line);
        }
        if skip_right <= skip_left && let Some(line) = right.next() {
            add('+', line);
        }
    }
    out
}

#[test]
fn comparison_rejoins_after_an_insertion_and_keeps_trailing_breaks() {
    assert_eq!(changes("a\nb\nc", "a\nx\nb\nc\n"), "+ 2    x\n+ 5    \n");
    assert_eq!(changes("old\nsame", "new\nsame"), "− 1    old\n+ 1    new\n");
}
