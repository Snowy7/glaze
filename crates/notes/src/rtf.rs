//! Rich text (`.rtf`), as WordPad and old mail programs wrote it: read into blocks.
use crate::{
    block::{Block, Builder, Kind, Mark, Style, Table},
    document,
};
use anyhow::{Result, ensure};
use std::{collections::HashMap, mem::take};

/// Groups inside one another. No real document comes near.
const DEEPEST: usize = 500;

/// Where the text of a group goes.
#[derive(Clone, Copy, PartialEq)]
enum Into {
    Page,
    Nowhere,
    /// The names of fonts and styles.
    Fonts,
    Styles,
    /// The mark of a list's item, as it was written out.
    Marker,
    /// What a field does, such as leading somewhere.
    Field,
}
#[derive(Clone)]
struct Group {
    into: Into,
    style: Style,
    /// How the bytes of its text are read.
    codepage: u32,
    /// How many characters stand in for one that old readers don't know.
    instead: usize,
}

#[derive(Default)]
struct Paragraph {
    heading: Option<u8>,
    listed: bool,
    level: u8,
    /// Inside a cell of a table.
    cell: bool,
}

struct Reader {
    b: Builder,
    groups: Vec<Group>,
    g: Group,
    p: Paragraph,
    codepage: u32,
    /// The code page of each font, and the level of each style that is a heading.
    fonts: HashMap<i32, u32>,
    headings: HashMap<i32, u8>,
    /// The font or the style being read about.
    number: i32,
    marker: String,
    field: String,
    /// Bytes of text not read yet: one character may take several.
    bytes: Vec<u8>,
    /// Half of a character beyond the first 65,536.
    half: Option<u16>,
    skip: usize,
    row: Vec<Vec<crate::block::Span>>,
    table: Table,
}

pub fn read(file: &[u8]) -> Result<Vec<Block>> {
    ensure!(file.trim_ascii_start().starts_with(b"{\\rtf"), "This isn’t rich text.");
    let g = Group { into: Into::Page, style: Style::default(), codepage: 1252, instead: 1 };
    let mut r = Reader {
        b: Builder::default(),
        groups: Vec::new(),
        g,
        p: Paragraph::default(),
        codepage: 1252,
        fonts: HashMap::new(),
        headings: HashMap::new(),
        number: 0,
        marker: String::new(),
        field: String::new(),
        bytes: Vec::new(),
        half: None,
        skip: 0,
        row: Vec::new(),
        table: Table::default(),
    };
    let mut at = 0;
    while let Some(&byte) = file.get(at) {
        at += 1;
        match byte {
            b'{' => {
                r.flush();
                ensure!(r.groups.len() < DEEPEST, "This file is damaged.");
                r.groups.push(r.g.clone());
                r.skip = 0;
            }
            b'}' => {
                r.flush();
                let Some(outer) = r.groups.pop() else { break };
                let inner = std::mem::replace(&mut r.g, outer);
                r.closed(inner.into);
                r.skip = 0;
            }
            b'\\' => {
                let Some(&sign) = file.get(at) else { break };
                if !sign.is_ascii_alphabetic() {
                    at += 1;
                    if sign == b'\'' {
                        let hex = file.get(at..at + 2).and_then(|h| std::str::from_utf8(h).ok());
                        at += 2;
                        if let Some(byte) = hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                            r.byte(byte);
                        }
                        continue;
                    }
                    r.sign(sign);
                    continue;
                }
                let word = at;
                while file.get(at).is_some_and(u8::is_ascii_alphabetic) {
                    at += 1;
                }
                let name = std::str::from_utf8(&file[word..at]).unwrap_or_default();
                let digits = at;
                if file.get(at) == Some(&b'-') {
                    at += 1;
                }
                while file.get(at).is_some_and(u8::is_ascii_digit) {
                    at += 1;
                }
                let number = std::str::from_utf8(&file[digits..at]).ok().and_then(|n| n.parse::<i32>().ok());
                if file.get(at) == Some(&b' ') {
                    at += 1;
                }
                if name == "bin" {
                    at = at.saturating_add(number.unwrap_or(0).max(0) as usize);
                    continue;
                }
                r.word(name, number);
            }
            b'\r' | b'\n' => {}
            byte => r.byte(byte),
        }
    }
    r.flush();
    r.paragraph();
    r.rows();
    Ok(r.b.blocks)
}

impl Reader {
    /// One byte of text.
    fn byte(&mut self, byte: u8) {
        if self.skip > 0 {
            self.skip -= 1;
        } else if self.g.into != Into::Nowhere {
            self.bytes.push(byte);
        }
    }
    fn flush(&mut self) {
        if !self.bytes.is_empty() {
            let bytes = take(&mut self.bytes);
            let text = document::decode(self.g.codepage, &bytes)
                .or_else(|_| document::decode(1252, &bytes))
                .unwrap_or_default();
            self.text(&text);
        }
    }
    fn text(&mut self, text: &str) {
        match self.g.into {
            Into::Page => self.b.word(text),
            Into::Marker => self.marker.push_str(text),
            Into::Field => self.field.push_str(text),
            Into::Styles => {
                let name = text.trim_end_matches(';').trim().to_lowercase();
                let level = if name == "title" { Some(1) } else { name.strip_prefix("heading ").and_then(|n| n.parse().ok()) };
                if let Some(level) = level.filter(|l| (1..=6).contains(l)) {
                    self.headings.insert(self.number, level);
                }
            }
            Into::Fonts | Into::Nowhere => {}
        }
    }
    fn sign(&mut self, sign: u8) {
        self.flush();
        match sign {
            b'\\' | b'{' | b'}' => self.byte(sign),
            b'~' => self.text("\u{a0}"),
            b'_' => self.text("-"),
            // What follows is for programs that know it. Links and list marks are, too.
            b'*' => self.g.into = Into::Nowhere,
            b'\r' | b'\n' => self.paragraph(),
            _ => {}
        }
    }
    fn word(&mut self, name: &str, number: Option<i32>) {
        if name != "u" {
            self.flush();
            self.skip = 0;
        }
        let on = number != Some(0);
        match name {
            "ansicpg" => {
                self.codepage = number.map_or(1252, |n| n as u32);
                self.g.codepage = self.codepage;
            }
            "u" => {
                let unit = number.unwrap_or(0) as u16;
                self.flush();
                let units = [self.half.take().unwrap_or(0), unit];
                if (0xd800..0xdc00).contains(&unit) {
                    self.half = Some(unit);
                } else {
                    let units = if units[0] == 0 { &units[1..] } else { &units[..] };
                    self.text(&String::from_utf16_lossy(units));
                }
                self.skip = self.g.instead;
            }
            "uc" => self.g.instead = number.unwrap_or(1).max(0) as usize,
            // Where text that is not the page's goes.
            "fonttbl" => self.g.into = Into::Fonts,
            "stylesheet" => self.g.into = Into::Styles,
            "listtext" | "pntext" => {
                self.g.into = Into::Marker;
                self.marker.clear();
            }
            "fldinst" => {
                self.g.into = Into::Field;
                self.field.clear();
            }
            "colortbl" | "info" | "pict" | "object" | "header" | "headerl" | "headerr" | "headerf" | "footer" | "footerl" | "footerr"
            | "footerf" | "footnote" | "annotation" | "xe" | "tc" => self.g.into = Into::Nowhere,
            "f" if self.g.into == Into::Fonts => self.number = number.unwrap_or(0),
            "fcharset" => {
                let codepage = codepage(number.unwrap_or(0)).unwrap_or(self.codepage);
                self.fonts.insert(self.number, codepage);
            }
            "f" => self.g.codepage = self.fonts.get(&number.unwrap_or(0)).copied().unwrap_or(self.codepage),
            "s" if self.g.into == Into::Styles => self.number = number.unwrap_or(0),
            _ if self.g.into != Into::Page => {}
            // Words.
            "b" => self.g.style.bold = on,
            "i" => self.g.style.italic = on,
            "strike" | "striked" => self.g.style.strike = on,
            "ul" | "uldb" | "ulw" | "ulwave" | "uld" | "uldash" => self.g.style.under = on,
            "ulnone" => self.g.style.under = false,
            "highlight" => self.g.style.marked = on,
            "plain" => self.g.style = Style { link: self.g.style.link.take(), ..Style::default() },
            "tab" => self.text("\t"),
            "line" => self.text("\n"),
            "emdash" => self.text("—"),
            "endash" => self.text("–"),
            "bullet" => self.text("•"),
            "lquote" => self.text("‘"),
            "rquote" => self.text("’"),
            "ldblquote" => self.text("“"),
            "rdblquote" => self.text("”"),
            "emspace" | "enspace" | "qmspace" => self.text(" "),
            // Paragraphs.
            "pard" => self.p = Paragraph::default(),
            "s" => self.p.heading = number.and_then(|n| self.headings.get(&n).copied()),
            "outlinelevel" => {
                let level = number.and_then(|n| u8::try_from(n + 1).ok()).filter(|n| (1..=6).contains(n));
                self.p.heading = self.p.heading.or(level);
            }
            "ls" => self.p.listed = on,
            "ilvl" => self.p.level = number.unwrap_or(0).clamp(0, 8) as u8,
            "par" | "sect" | "page" => self.paragraph(),
            // Tables.
            "trowd" => self.p.cell = true,
            "intbl" => self.p.cell = true,
            "trhdr" => self.table.head = true,
            "cell" => {
                let cell = self.b.take();
                self.row.push(cell);
                self.marker.clear();
            }
            "row" => {
                self.p.cell = false;
                let row = take(&mut self.row);
                if !row.is_empty() {
                    self.table.rows.push(row);
                }
            }
            _ => {}
        }
        self.b.style = self.g.style.clone();
    }
    /// What the end of a group means.
    fn closed(&mut self, into: Into) {
        if into == Into::Field && self.g.into != Into::Field {
            let mut words = self.field.split('"');
            let kind = words.next().unwrap_or_default().trim();
            let (link, inside) = (words.next().unwrap_or_default().trim(), kind.contains("\\l"));
            if kind.starts_with("HYPERLINK") && !link.is_empty() {
                // It is for the group the field is in, whose text comes next.
                self.g.style.link = Some(if inside { format!("#{link}") } else { link.into() });
            }
        }
        self.b.style = self.g.style.clone();
    }
    fn paragraph(&mut self) {
        if self.p.cell {
            // Several paragraphs in one cell.
            self.b.word("\n");
            return;
        }
        let spans = self.b.take();
        let marker = take(&mut self.marker);
        if spans.is_empty() {
            return;
        }
        self.rows();
        if let Some(level) = self.p.heading {
            self.b.push(Kind::Heading(level, spans));
            return;
        }
        if self.p.listed || !marker.trim().is_empty() {
            let digits: String = marker.trim().chars().take_while(char::is_ascii_digit).collect();
            self.b.depth = self.p.level + 1;
            self.b.mark = digits.parse().map_or(Mark::Bullet, Mark::Number);
        }
        self.b.push(Kind::Text(spans));
        self.b.depth = 0;
    }
    /// Puts the table that ended on the page.
    fn rows(&mut self) {
        let table = take(&mut self.table);
        if !table.rows.is_empty() {
            self.b.push(Kind::Table(table));
        }
    }
}

/// How Windows reads the bytes of a font's character set.
fn codepage(charset: i32) -> Option<u32> {
    Some(match charset {
        0 => 1252,
        128 => 932,
        129 => 949,
        134 => 936,
        136 => 950,
        161 => 1253,
        162 => 1254,
        163 => 1258,
        177 => 1255,
        178 => 1256,
        186 => 1257,
        204 => 1251,
        222 => 874,
        238 => 1250,
        _ => return None,
    })
}

#[test]
fn rich_text_as_wordpad_writes_it() -> Result<()> {
    let file = br#"{\rtf1\ansi\ansicpg1252\deff0{\fonttbl{\f0\fnil\fcharset0 Calibri;}{\f1\fnil\fcharset178 Arial;}{\f2\fnil\fcharset2 Symbol;}}
{\colortbl ;\red255\green0\blue0;}{\stylesheet{\s1 heading 1;}{\s0 Normal;}}{\*\generator Riched20;}\viewkind4\uc1
\pard\s1\b Trip\b0\par
\pard Caf\'e9 \b bold\b0  and \i more\i0 , \u1605?\u1585?\f1 \'c7\f0  \{ok\}\line next\par
{\field{\*\fldinst{HYPERLINK "https://x.y/z"}}{\fldrslt{\ul site\ulnone}}} here\par
{\pntext\f2\'B7\tab}\pard{\*\pn\pnlvlblt}\ls1 first\par
{\pntext 2.\tab}second\par
\trowd\cellx1000\cellx2000\pard\intbl a\cell b\par c\cell\row
\pard after\par}"#;
    let blocks = read(file)?;
    let text = crate::block::markdown(&blocks, str::to_owned);
    assert_eq!(
        text,
        "# **Trip**\n\nCafé **bold** and *more*, مرا {ok}  \nnext\n\n[site](<https://x.y/z>) here\n\n- first\n2. second\n\n| a | b<br>c |\n| --- | --- |\n\nafter\n"
    );
    assert!(read(b"plain").is_err());
    assert!(read(&b"{\\rtf1 ".repeat(5000)).is_err());
    Ok(())
}
