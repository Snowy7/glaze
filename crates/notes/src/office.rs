//! Word, PowerPoint and OpenDocument files and e-books: all of them ZIP archives of XML. Read
//! only what there is to read; never run or fetch anything.
use crate::{
    block::{Block, Kind, Mark},
    html::{self, Reader, join},
    markup::{self, Attributes, Part, local},
};
use anyhow::{Context, Result, ensure};
use std::{
    borrow::Cow,
    collections::HashMap,
    fs::File,
    io::{BufReader, Read},
    path::Path,
};
use zip::ZipArchive;

/// The largest part read into memory. A file can claim to unpack to any size.
const MAX_PART: u64 = 96 << 20;

pub struct Archive(ZipArchive<BufReader<File>>);
impl Archive {
    pub fn open(path: &Path) -> Result<Self> {
        let zip = ZipArchive::new(BufReader::new(File::open(path)?));
        Ok(Self(zip.context("This file is damaged, or isn’t the kind its name says.")?))
    }
    pub fn bytes(&mut self, name: &str) -> Result<Vec<u8>> {
        let part = self.0.by_name(name)?;
        let mut out = Vec::with_capacity(part.size().min(1 << 20) as usize);
        part.take(MAX_PART + 1).read_to_end(&mut out)?;
        ensure!(out.len() as u64 <= MAX_PART, "This file is too large to show.");
        Ok(out)
    }
    pub fn text(&mut self, name: &str) -> Result<String> {
        let bytes = self.bytes(name)?;
        let wide = |be: bool| {
            let unit = |b: &[u8]| if be { u16::from_be_bytes([b[0], b[1]]) } else { u16::from_le_bytes([b[0], b[1]]) };
            String::from_utf16_lossy(&bytes[2..].chunks_exact(2).map(unit).collect::<Vec<_>>())
        };
        Ok(match &bytes[..] {
            [0xff, 0xfe, ..] => wide(false),
            [0xfe, 0xff, ..] => wide(true),
            bytes => String::from_utf8_lossy(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes)).into_owned(),
        })
    }
    fn names(&self) -> impl Iterator<Item = &str> {
        self.0.file_names()
    }
}

/// What a part of an Office file refers to by id: a picture or another part, or a web address.
fn relations(a: &mut Archive, part: &str) -> HashMap<String, String> {
    let (folder, name) = part.rsplit_once('/').unwrap_or(("", part));
    let Ok(text) = a.text(&format!("{folder}/_rels/{name}.rels")) else { return HashMap::new() };
    let relation = |p| match p {
        Part::Open(name, a, _) if local(name) == "Relationship" => {
            let target = a.get("Target")?;
            let away = a.get("TargetMode").is_some_and(|m| m == "External");
            Some((a.get("Id")?.into_owned(), if away { target.into_owned() } else { join(folder, &target) }))
        }
        _ => None,
    };
    markup::xml(&text).filter_map(relation).collect()
}

/// `w:val`, whatever its prefix.
fn value<'a>(a: Attributes<'a>) -> Option<Cow<'a, str>> {
    a.get("w:val").or_else(|| a.get("val"))
}
/// A setting such as `<w:b/>`, on unless it says otherwise.
fn on(a: Attributes) -> bool {
    value(a).is_none_or(|v| !matches!(&*v, "0" | "false" | "off" | "none"))
}

#[derive(Default, Clone)]
struct Paragraph {
    heading: Option<u8>,
    quote: bool,
    list: Option<String>,
    level: u8,
}

fn styles(a: &mut Archive) -> HashMap<String, Paragraph> {
    let mut out: HashMap<String, Paragraph> = HashMap::new();
    let Ok(text) = a.text("word/styles.xml") else { return out };
    let mut id = String::new();
    for part in markup::xml(&text) {
        let Part::Open(name, a, _) = part else { continue };
        match local(name) {
            "style" => id = a.get("w:styleId").unwrap_or_default().into_owned(),
            "basedOn" => {
                if let Some(parent) = value(a).and_then(|p| out.get(&*p).cloned()) {
                    let own = out.entry(id.clone()).or_default();
                    own.heading = own.heading.or(parent.heading);
                    own.quote |= parent.quote;
                }
            }
            "name" => {
                let name = value(a).unwrap_or_default().to_lowercase();
                let own = out.entry(id.clone()).or_default();
                own.heading = match name.as_str() {
                    "title" => Some(1),
                    "subtitle" => Some(3),
                    name => name.strip_prefix("heading ").and_then(|n| n.parse().ok()).filter(|n| (1..=6).contains(n)),
                };
                own.quote = name.contains("quote");
            }
            "outlineLvl" => {
                if let Some(level) = value(a).and_then(|v| v.parse::<u8>().ok()).filter(|l| *l < 6) {
                    out.entry(id.clone()).or_default().heading.get_or_insert(level + 1);
                }
            }
            "numId" => out.entry(id.clone()).or_default().list = value(a).map(Cow::into_owned),
            _ => {}
        }
    }
    out
}
/// The lists whose levels count, by list and level.
fn numbered(a: &mut Archive) -> HashMap<(String, u8), bool> {
    let Ok(text) = a.text("word/numbering.xml") else { return HashMap::new() };
    let (mut kinds, mut out) = (HashMap::new(), HashMap::new());
    let (mut kind, mut level, mut list) = (String::new(), 0u8, String::new());
    for part in markup::xml(&text) {
        let Part::Open(name, a, _) = part else { continue };
        match local(name) {
            "abstractNum" => kind = a.get("w:abstractNumId").unwrap_or_default().into_owned(),
            "lvl" => level = a.get("w:ilvl").and_then(|l| l.parse().ok()).unwrap_or(0),
            "numFmt" => {
                kinds.insert((kind.clone(), level), value(a).is_none_or(|f| f != "bullet" && f != "none"));
            }
            "num" => list = a.get("w:numId").unwrap_or_default().into_owned(),
            "abstractNumId" => {
                let of = value(a).unwrap_or_default().into_owned();
                for level in 0..9 {
                    if let Some(counts) = kinds.get(&(of.clone(), level)) {
                        out.insert((list.clone(), level), *counts);
                    }
                }
            }
            _ => {}
        }
    }
    out
}

pub fn word(a: &mut Archive) -> Result<Vec<Block>> {
    let text = a.text("word/document.xml").context("This isn’t a Word document.")?;
    let refers = relations(a, "word/document.xml");
    let styles = styles(a);
    let numbered = numbered(a);
    let mut counts: HashMap<(String, u8), u64> = HashMap::new();
    let mut r = Reader::default();
    let mut p = Paragraph::default();
    // Whose settings are being read, what is skipped, and whether text is the document's.
    let (mut paragraph, mut run, mut reading) = (false, false, false);
    let mut skip: Option<(String, usize)> = None;
    for part in markup::xml(&text) {
        if let Some((name, deep)) = &mut skip {
            match part {
                Part::Open(open, _, false) if open == name => *deep += 1,
                Part::Close(close) if close == name => *deep -= 1,
                _ => {}
            }
            if *deep == 0 {
                skip = None;
            }
            continue;
        }
        match part {
            Part::Text(text) if reading => r.b.word(&text),
            Part::Text(_) => {}
            Part::Open(name, a, closed) => match local(name) {
                "del" | "moveFrom" | "Fallback" if !closed => skip = Some((name.into(), 1)),
                "p" => p = Paragraph::default(),
                "pPr" => paragraph = !closed,
                "rPr" => run = !closed,
                "pStyle" => {
                    if let Some(style) = value(a).and_then(|s| styles.get(&*s)) {
                        p = style.clone();
                    }
                }
                "outlineLvl" if paragraph => {
                    let level = value(a).and_then(|v| v.parse::<u8>().ok()).filter(|l| *l < 6);
                    p.heading = p.heading.or(level.map(|l| l + 1));
                }
                "numId" => p.list = value(a).map(Cow::into_owned),
                "ilvl" => p.level = value(a).and_then(|l| l.parse().ok()).unwrap_or(0).min(8),
                "r" => {
                    let link = r.b.style.link.take();
                    r.b.style = crate::block::Style { link, ..Default::default() };
                }
                "b" if run && !paragraph => r.b.style.bold = on(a),
                "i" if run && !paragraph => r.b.style.italic = on(a),
                "u" if run && !paragraph => r.b.style.under = on(a),
                "strike" | "dstrike" if run && !paragraph => r.b.style.strike = on(a),
                "highlight" if run && !paragraph => r.b.style.marked = on(a),
                "t" => reading = !closed,
                "tab" if !paragraph => r.b.word("\t"),
                "br" | "cr" if a.get("w:type").is_none_or(|t| t != "page") => r.b.word("\n"),
                "noBreakHyphen" => r.b.word("-"),
                "hyperlink" => {
                    let web = a.get("r:id").and_then(|id| refers.get(&*id).cloned());
                    r.b.style.link = web.or_else(|| a.get("w:anchor").map(|name| format!("#{name}")));
                }
                "bookmarkStart" => {
                    if let Some(name) = a.get("w:name") {
                        r.anchors.insert(format!("#{name}"), r.b.blocks.len());
                    }
                }
                "blip" => {
                    if let Some(name) = a.get("r:embed").and_then(|id| refers.get(&*id)) {
                        r.picture(name, "");
                    }
                }
                "tbl" => r.open("table", Attributes::NONE),
                "tr" => r.open("tr", Attributes::NONE),
                "tc" => r.open("td", Attributes::NONE),
                "tblLook" | "tblHeader" => {
                    let first = a.get("w:firstRow").is_none_or(|v| v == "1");
                    if let Some((table, _)) = r.tables.last_mut() {
                        table.head |= first;
                    }
                }
                _ => {}
            },
            Part::Close(name) => match local(name) {
                "t" => reading = false,
                "pPr" => paragraph = false,
                "rPr" => run = false,
                "hyperlink" => r.b.style.link = None,
                "tbl" => r.close("table"),
                "tr" => r.close("tr"),
                "tc" => r.close("td"),
                "p" => {
                    let empty = r.b.spans.iter().all(|s| s.text.trim().is_empty());
                    let list = p.list.take().filter(|l| l != "0" && p.heading.is_none() && !empty);
                    if r.tables.is_empty() {
                        r.heading = p.heading;
                        r.b.quote = p.quote.into();
                    }
                    if let Some(list) = list {
                        let at = (list.clone(), p.level);
                        r.b.depth = p.level + 1;
                        r.b.mark = Mark::Bullet;
                        if numbered.get(&at).copied().unwrap_or(false) {
                            counts.retain(|(l, level), _| *l != list || *level <= p.level);
                            let n = counts.entry(at).or_default();
                            *n += 1;
                            r.b.mark = Mark::Number(*n);
                        }
                    }
                    r.end();
                    r.heading = None;
                    r.b.quote = 0;
                    r.b.depth = 0;
                    r.b.style = Default::default();
                }
                _ => {}
            },
        }
    }
    r.end();
    Ok(r.b.blocks)
}

/// The words, pictures and tables of a presentation, slide by slide.
pub fn slides(a: &mut Archive) -> Result<Vec<Block>> {
    let show = a.text("ppt/presentation.xml").context("This isn’t a presentation.")?;
    let refers = relations(a, "ppt/presentation.xml");
    let order: Vec<String> = markup::xml(&show)
        .filter_map(|p| match p {
            Part::Open(name, a, _) if local(name) == "sldId" => refers.get(&*a.get("r:id")?).cloned(),
            _ => None,
        })
        .collect();
    let mut blocks = Vec::new();
    for (n, part) in order.iter().enumerate() {
        let Ok(text) = a.text(part) else { continue };
        let refers = relations(a, part);
        let mut r = Reader::default();
        let (mut title, mut body, mut reading, mut level) = (false, false, false, 0);
        let mut name = String::new();
        for part in markup::xml(&text) {
            match part {
                Part::Text(text) if reading => r.b.word(&text),
                Part::Text(_) => {}
                Part::Open(tag, a, closed) => match local(tag) {
                    "sp" => (title, body) = (false, false),
                    "ph" => {
                        let kind = a.get("type").unwrap_or_default();
                        title = matches!(&*kind, "title" | "ctrTitle");
                        body = matches!(&*kind, "" | "body");
                    }
                    "pPr" => level = a.get("lvl").and_then(|l| l.parse().ok()).unwrap_or(0).min(8),
                    "rPr" => {
                        r.b.style.bold = a.get("b").is_some_and(|v| v == "1");
                        r.b.style.italic = a.get("i").is_some_and(|v| v == "1");
                    }
                    "t" => reading = !closed,
                    "br" => r.b.word("\n"),
                    "blip" => {
                        if let Some(name) = a.get("r:embed").and_then(|id| refers.get(&*id)) {
                            r.picture(name, "");
                        }
                    }
                    "tbl" => r.open("table", Attributes::NONE),
                    "tr" => r.open("tr", Attributes::NONE),
                    "tc" => r.open("td", Attributes::NONE),
                    _ => {}
                },
                Part::Close(tag) => match local(tag) {
                    "t" => reading = false,
                    "p" => {
                        r.b.style = Default::default();
                        if title && r.tables.is_empty() {
                            name.push_str(crate::block::words(&r.b.take()).trim());
                            name.push(' ');
                        } else {
                            (r.b.depth, r.b.mark) = if body { (level + 1, Mark::Bullet) } else { (0, Mark::None) };
                            r.end();
                            (r.b.depth, level) = (0, 0);
                        }
                    }
                    "tbl" => r.close("table"),
                    "tr" => r.close("tr"),
                    "tc" => r.close("td"),
                    _ => {}
                },
            }
        }
        r.end();
        let name = name.trim();
        let name = if name.is_empty() { format!("Slide {}", n + 1) } else { format!("{}. {name}", n + 1) };
        if n > 0 {
            blocks.push(Block::new(Kind::Rule));
        }
        let text = crate::block::Span { text: name, ..Default::default() };
        blocks.push(Block::new(Kind::Heading(2, vec![text])));
        blocks.append(&mut r.b.blocks);
    }
    Ok(blocks)
}

/// A text document of LibreOffice and others.
pub fn open_document(a: &mut Archive) -> Result<Vec<Block>> {
    let text = a.text("content.xml").context("This isn’t an OpenDocument text.")?;
    let mut r = Reader::default();
    let mut inside = false;
    for part in markup::xml(&text) {
        let tag = |name: &str, a: Attributes| match name {
            "text:h" => format!("h{}", a.get("text:outline-level").and_then(|l| l.parse().ok()).unwrap_or(1).clamp(1, 6)),
            "text:p" => "p".into(),
            "text:list" => "ul".into(),
            "text:list-item" => "li".into(),
            "table:table" => "table".into(),
            "table:table-row" => "tr".into(),
            "table:table-cell" => "td".into(),
            _ => String::new(),
        };
        match part {
            Part::Open("office:text", ..) => inside = true,
            Part::Close("office:text") => inside = false,
            _ if !inside => {}
            Part::Text(text) => r.b.word(&text),
            Part::Open("text:s", a, _) => {
                let n = a.get("text:c").and_then(|n| n.parse().ok()).unwrap_or(1usize);
                r.b.word(&" ".repeat(n.min(64)));
            }
            Part::Open("text:tab", ..) => r.b.word("\t"),
            Part::Open("text:line-break", ..) => r.b.word("\n"),
            Part::Open("text:a", a, _) => r.b.style.link = a.get("xlink:href").map(Cow::into_owned),
            Part::Close("text:a") => r.b.style.link = None,
            Part::Open("draw:image", a, _) => r.picture(&a.get("xlink:href").unwrap_or_default(), ""),
            Part::Open(name, a, closed) => {
                let name = tag(name, a);
                if !name.is_empty() {
                    r.open(&name, Attributes::NONE);
                    if closed {
                        r.close(&name);
                    }
                }
            }
            Part::Close(name) => {
                let name = if name == "text:h" { "h1".into() } else { tag(name, Attributes::NONE) };
                if !name.is_empty() {
                    r.close(&name);
                }
            }
        }
    }
    r.end();
    Ok(r.b.blocks)
}

/// An e-book: its chapters one after the other, and where its own links lead.
pub fn book(a: &mut Archive) -> Result<Reader> {
    let find = |text: &str, tag: &str, attribute: &str| {
        markup::xml(text).find_map(|p| match p {
            Part::Open(name, a, _) if local(name) == tag => a.get(attribute).map(Cow::into_owned),
            _ => None,
        })
    };
    let container = a.text("META-INF/container.xml").context("This isn’t an e-book.")?;
    ensure!(!a.names().any(|n| n == "META-INF/rights.xml"), "This book is locked by its shop. Open it in the shop’s own app.");
    let package = html::percent(&find(&container, "rootfile", "full-path").context("This book is damaged.")?);
    let text = a.text(&package)?;
    let folder = package.rsplit_once('/').map_or("", |(f, _)| f);
    let mut out = Reader::default();
    let mut files = HashMap::new();
    let mut order = Vec::new();
    for part in markup::xml(&text) {
        let Part::Open(name, a, _) = part else { continue };
        match local(name) {
            "item" => {
                if let (Some(id), Some(href)) = (a.get("id"), a.get("href")) {
                    files.insert(id.into_owned(), join(folder, &href));
                }
            }
            "itemref" if a.get("linear").is_none_or(|l| l != "no") => {
                order.extend(a.get("idref").map(Cow::into_owned));
            }
            _ => {}
        }
    }
    for page in order.iter().filter_map(|id| files.get(id)) {
        let Ok(text) = a.text(page) else { continue };
        if !out.b.blocks.is_empty() && !matches!(out.b.blocks.last(), Some(Block { kind: Kind::Rule, .. })) {
            out.b.push(Kind::Rule);
        }
        out.anchors.insert(page.clone(), out.b.blocks.len());
        out.base = page.rsplit_once('/').map_or("", |(f, _)| f).into();
        out.page = page.clone();
        out.feed(&text);
        out.end();
        out.next();
    }
    ensure!(!out.b.blocks.is_empty(), "This book has nothing to show.");
    Ok(out)
}
