//! Tables: CSV and its relatives, and Excel workbooks. Cells share one text, so a large table
//! takes little more memory than its file.
use crate::{
    markup::{self, Part, local},
    office::Archive,
};
use anyhow::{Context, Result, ensure};
use std::collections::HashMap;

const MAX_CELLS: usize = 8_000_000;

#[derive(Default, Clone)]
pub struct Sheet {
    pub name: String,
    text: String,
    /// Where each cell ends in the text.
    ends: Vec<u32>,
    /// The first cell of each row, and one past the last.
    rows: Vec<u32>,
    pub columns: usize,
}
impl Sheet {
    fn new(name: &str) -> Self {
        Self { name: name.into(), rows: vec![0], ..Self::default() }
    }
    fn cell_end(&mut self) -> Result<()> {
        ensure!(self.ends.len() < MAX_CELLS, "This table is too large to show.");
        self.ends.push(u32::try_from(self.text.len()).context("This table is too large to show.")?);
        Ok(())
    }
    fn row_end(&mut self) {
        let cells = self.ends.len() - *self.rows.last().unwrap_or(&0) as usize;
        self.columns = self.columns.max(cells);
        self.rows.push(self.ends.len() as u32);
    }
    pub fn len(&self) -> usize {
        self.rows.len() - 1
    }
    pub fn cell(&self, row: usize, column: usize) -> &str {
        let at = self.rows[row] as usize + column;
        if at >= self.rows[row + 1] as usize {
            return "";
        }
        let start = if at == 0 { 0 } else { self.ends[at - 1] as usize };
        &self.text[start..self.ends[at] as usize]
    }
    pub fn row(&self, row: usize) -> impl Iterator<Item = &str> {
        (0..self.columns).map(move |c| self.cell(row, c))
    }
}

/// A number as a person writes it: `1,234.50`, `12 %`, `€ 3`. Empty cells and words are none.
pub fn number(cell: &str) -> Option<f64> {
    let cell = cell.trim().trim_end_matches('%').trim_start_matches(['$', '€', '£', '¥']).trim();
    if !cell.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '-' | '+' | '.')) {
        return None;
    }
    let plain = |c: &char| !matches!(c, ',' | ' ' | '\u{a0}' | '\u{202f}' | '\'');
    cell.parse().ok().or_else(|| cell.chars().filter(plain).collect::<String>().parse().ok())
}

/// The mark between cells: the one that splits the first lines most evenly.
fn separator(text: &str) -> char {
    let lines: Vec<&str> = text.lines().filter(|l| !l.is_empty()).take(20).collect();
    let score = |mark: char| {
        let counts: Vec<usize> = lines
            .iter()
            .map(|l| {
                let mut quoted = false;
                l.chars().filter(|&c| { quoted ^= c == '"'; c == mark && !quoted }).count()
            })
            .collect();
        let first = counts.first().copied().unwrap_or(0);
        (counts.iter().filter(|c| **c == first && first > 0).count(), first)
    };
    ['\t', ';', ',', '|'].into_iter().max_by_key(|c| score(*c)).filter(|c| score(*c).0 > 0).unwrap_or(',')
}

pub fn csv(text: &str, tabs: bool) -> Result<Sheet> {
    let mark = if tabs { '\t' } else { separator(text) };
    let mut sheet = Sheet::new("");
    let mut chars = text.chars().peekable();
    let (mut quoted, mut fresh) = (false, true);
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                sheet.text.push('"');
            }
            '"' if quoted => quoted = false,
            '"' if fresh => quoted = true,
            c if quoted => sheet.text.push(c),
            c if c == mark => {
                sheet.cell_end()?;
                fresh = true;
                continue;
            }
            '\n' => {
                sheet.cell_end()?;
                sheet.row_end();
                fresh = true;
                continue;
            }
            c => sheet.text.push(c),
        }
        fresh = false;
    }
    if !fresh || sheet.ends.len() > *sheet.rows.last().unwrap_or(&0) as usize {
        sheet.cell_end()?;
        sheet.row_end();
    }
    Ok(sheet)
}

#[derive(Clone, Copy, PartialEq)]
enum Format {
    Plain,
    Date,
    Percent,
}
fn formats(a: &mut Archive) -> Vec<Format> {
    let Ok(text) = a.text("xl/styles.xml") else { return Vec::new() };
    let mut own: HashMap<u32, String> = HashMap::new();
    let (mut cells, mut out) = (false, Vec::new());
    for part in markup::xml(&text) {
        match part {
            Part::Open(name, a, _) if local(name) == "numFmt" => {
                if let (Some(id), Some(code)) = (a.get("numFmtId").and_then(|i| i.parse().ok()), a.get("formatCode")) {
                    own.insert(id, code.to_lowercase());
                }
            }
            Part::Open(name, _, closed) if local(name) == "cellXfs" => cells = !closed,
            Part::Close(name) if local(name) == "cellXfs" => cells = false,
            Part::Open(name, a, _) if cells && local(name) == "xf" => {
                let id = a.get("numFmtId").and_then(|i| i.parse().ok()).unwrap_or(0u32);
                out.push(match (id, own.get(&id)) {
                    (14..=22 | 45..=47, None) => Format::Date,
                    (9 | 10, None) => Format::Percent,
                    (_, Some(code)) if code.contains('%') => Format::Percent,
                    (_, Some(code)) => {
                        // Words in quotes, colours in brackets and escaped letters are no dates.
                        let mut bare = String::new();
                        let (mut quote, mut bracket, mut chars) = (false, false, code.chars());
                        while let Some(c) = chars.next() {
                            match c {
                                '"' => quote = !quote,
                                '[' => bracket = true,
                                ']' => bracket = false,
                                '\\' | '_' | '*' => _ = chars.next(),
                                c if !quote && !bracket => bare.push(c),
                                _ => {}
                            }
                        }
                        if bare != "general" && bare.contains(['y', 'd', 'h', 'm']) { Format::Date } else { Format::Plain }
                    }
                    _ => Format::Plain,
                });
            }
            _ => {}
        }
    }
    out
}
fn shown(value: &str, format: Format, from_1904: bool) -> String {
    let Ok(n) = value.parse::<f64>() else { return value.into() };
    // Files keep every bit; people see 15 digits, as Excel shows them.
    let tidy = |n: f64| format!("{n:.14e}").parse::<f64>().unwrap_or(n).to_string();
    match format {
        Format::Plain => tidy(n),
        Format::Percent => format!("{}%", tidy(n * 100.0)),
        Format::Date => {
            let n = if from_1904 { n + 1462.0 } else { n };
            let minutes = (n * 1440.0).round() as i64;
            let (days, time) = (minutes.div_euclid(1440), minutes.rem_euclid(1440));
            let clock = format!("{:02}:{:02}", time / 60, time % 60);
            if !(1..3_000_000).contains(&days) {
                return clock;
            }
            // Days since 1 March of year 0 (Howard Hinnant's civil calendar). Excel counts a
            // 29 February 1900 that never was, so days before it are one off.
            let z = days + 693_899 + i64::from(days < 60);
            let era = z.div_euclid(146_097);
            let doe = z.rem_euclid(146_097);
            let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
            let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
            let mp = (5 * doy + 2) / 153;
            let (day, month) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
            let year = yoe + era * 400 + i64::from(month <= 2);
            let date = format!("{year:04}-{month:02}-{day:02}");
            if time == 0 { date } else { format!("{date} {clock}") }
        }
    }
}

/// `BC12` is column 54.
fn column(name: &str) -> Option<usize> {
    let letters = name.bytes().take_while(u8::is_ascii_alphabetic);
    let n = letters.fold(0usize, |n, b| n.saturating_mul(26) + (b.to_ascii_uppercase() - b'A') as usize + 1);
    (1..=16_384).contains(&n).then(|| n - 1)
}

pub fn workbook(a: &mut Archive) -> Result<Vec<Sheet>> {
    let book = a.text("xl/workbook.xml").context("This isn’t an Excel workbook.")?;
    let links = a.text("xl/_rels/workbook.xml.rels")?;
    let files: HashMap<String, String> = markup::xml(&links)
        .filter_map(|p| match p {
            Part::Open(name, a, _) if local(name) == "Relationship" => {
                Some((a.get("Id")?.into_owned(), crate::html::join("xl", &a.get("Target")?)))
            }
            _ => None,
        })
        .collect();
    let formats = formats(a);
    let mut words = Vec::new();
    if let Ok(text) = a.text("xl/sharedStrings.xml") {
        let (mut reading, mut sound) = (false, false);
        for part in markup::xml(&text) {
            match part {
                Part::Open(name, _, closed) => match local(name) {
                    "si" => words.push(String::new()),
                    "rPh" => sound = !closed,
                    "t" => reading = !closed && !sound,
                    _ => {}
                },
                Part::Close(name) => match local(name) {
                    "t" => reading = false,
                    "rPh" => sound = false,
                    _ => {}
                },
                Part::Text(text) if reading => words.last_mut().context("This workbook is damaged.")?.push_str(&text),
                Part::Text(_) => {}
            }
        }
    }
    let from_1904 = markup::xml(&book).any(|p| {
        matches!(p, Part::Open(name, a, _) if local(name) == "workbookPr" && a.get("date1904").is_some_and(|v| v == "1" || v == "true"))
    });
    let mut out = Vec::new();
    for part in markup::xml(&book) {
        let Part::Open(name, attributes, _) = part else { continue };
        if local(name) != "sheet" || attributes.get("state").is_some_and(|s| s != "visible") {
            continue;
        }
        let Some(file) = attributes.get("r:id").and_then(|id| files.get(&*id)) else { continue };
        let Ok(text) = a.text(file) else { continue };
        let title = attributes.get("name").unwrap_or_default();
        out.push(cells(&text, &title, &words, &formats, from_1904)?);
    }
    ensure!(!out.is_empty(), "This workbook has nothing to show.");
    Ok(out)
}
fn cells(text: &str, title: &str, words: &[String], formats: &[Format], from_1904: bool) -> Result<Sheet> {
    let mut sheet = Sheet::new(title);
    let (mut row, mut at, mut kind, mut format, mut value) = (0usize, 0usize, String::new(), Format::Plain, String::new());
    let mut reading = false;
    for part in markup::xml(text) {
        match part {
            Part::Open(name, a, closed) => match local(name) {
                "row" => {
                    let n = a.get("r").and_then(|r| r.parse::<usize>().ok()).unwrap_or(row + 1);
                    // Rows with nothing in them are left out of the file.
                    while row + 1 < n && sheet.len() < 1_048_576 {
                        sheet.row_end();
                        row += 1;
                    }
                    (row, at) = (n, 0);
                    if closed {
                        sheet.row_end();
                    }
                }
                "c" => {
                    let column = a.get("r").and_then(|r| column(&r)).unwrap_or(at);
                    while at < column {
                        sheet.cell_end()?;
                        at += 1;
                    }
                    kind = a.get("t").unwrap_or_default().into_owned();
                    let style = a.get("s").and_then(|s| s.parse::<usize>().ok()).unwrap_or(0);
                    format = formats.get(style).copied().unwrap_or(Format::Plain);
                    value.clear();
                    if closed {
                        sheet.cell_end()?;
                        at += 1;
                    }
                }
                "v" | "t" => reading = !closed,
                _ => {}
            },
            Part::Text(text) if reading => value.push_str(&text),
            Part::Text(_) => {}
            Part::Close(name) => match local(name) {
                "v" | "t" => reading = false,
                "c" => {
                    let shown = match kind.as_str() {
                        "s" => value.trim().parse::<usize>().ok().and_then(|i| words.get(i)).cloned().unwrap_or_default(),
                        "b" => if value.trim() == "1" { "TRUE" } else { "FALSE" }.into(),
                        "" | "n" => shown(value.trim(), format, from_1904),
                        _ => std::mem::take(&mut value),
                    };
                    sheet.text.push_str(&shown);
                    sheet.cell_end()?;
                    at += 1;
                }
                "row" => sheet.row_end(),
                _ => {}
            },
        }
    }
    Ok(sheet)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn csv_as_programs_write_it() -> Result<()> {
        let sheet = csv("name;note\n\"a;b\";\"say \"\"hi\"\"\nagain\"\nlast", false)?;
        assert_eq!((sheet.len(), sheet.columns), (3, 2));
        assert_eq!(sheet.cell(1, 0), "a;b");
        assert_eq!(sheet.cell(1, 1), "say \"hi\"\nagain");
        assert_eq!((sheet.cell(2, 0), sheet.cell(2, 1)), ("last", ""));
        assert_eq!(number("1,234.50"), Some(1234.5));
        assert_eq!(number("12%"), Some(12.0));
        assert_eq!(number("n/a"), None);
        Ok(())
    }
    #[test]
    fn numbers_as_excel_shows_them() {
        assert_eq!(shown("0.30000000000000004", Format::Plain, false), "0.3");
        assert_eq!(shown("0.125", Format::Percent, false), "12.5%");
        assert_eq!(shown("1", Format::Date, false), "1900-01-01");
        assert_eq!(shown("61", Format::Date, false), "1900-03-01");
        assert_eq!(shown("46379.5", Format::Date, false), "2026-12-23 12:00");
        assert_eq!(column("BC12"), Some(54));
    }
}
