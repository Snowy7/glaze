//! What a file is, and what it shows: text to write in, or something to read.
use crate::{
    block::{self, Block},
    document::{self, Document},
    grid::Grid,
    html, markdown, office, pdf, rtf,
    sheet::{self, Sheet},
};
use anyhow::{Context, Result, bail};
use glaze_app::{glaze_ui::Image, picture};
use glaze_writing::code::{self, Rules};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

/// How a file's text is written, and what it reads as.
#[derive(Clone, Copy, Default)]
pub enum Kind {
    #[default]
    Plain,
    Markdown,
    Code(&'static Rules),
    /// A web page: read, with its source a press away.
    Web,
    /// Cells between commas, or between tabs.
    Cells(bool),
    /// Not text: read only.
    Fixed,
}
impl Kind {
    pub fn of(path: &Path) -> Self {
        let ending = path.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
        match ending.as_str() {
            "md" | "markdown" | "mdown" | "mkd" | "mdx" => Self::Markdown,
            "htm" | "html" | "xhtml" | "mht" => Self::Web,
            "csv" => Self::Cells(false),
            "tsv" | "tab" => Self::Cells(true),
            "" => {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                code::rules(name.trim_start_matches('.')).map_or(Self::Plain, Self::Code)
            }
            ending => code::rules(ending).map_or(Self::Plain, Self::Code),
        }
    }
    /// Whether it has a page to read next to the text to write.
    pub fn reads(self) -> bool {
        matches!(self, Self::Markdown | Self::Web | Self::Cells(_))
    }
}

/// A document to read, as the thread that opened it hands it over.
#[derive(Clone, Default)]
pub struct Paper {
    pub blocks: Vec<Block>,
    /// The blocks that links inside the document lead to.
    pub anchors: HashMap<String, usize>,
    pub pictures: Pictures,
}
/// Where a document's pictures are.
#[derive(Clone, Default, PartialEq)]
pub enum Pictures {
    #[default]
    None,
    Folder(PathBuf),
    Inside(PathBuf),
}
pub enum Content {
    Page(Paper),
    Sheets(Vec<Sheet>),
    Pdf(pdf::Loaded),
    /// A PDF that asks for its password.
    Locked,
}
pub struct Opened {
    pub doc: Document,
    pub kind: Kind,
    /// What there is to read, for what isn't opened to be written in.
    pub content: Option<Content>,
}

pub fn open(path: PathBuf) -> Result<Opened> {
    let fixed = |content| -> Result<Opened> {
        let doc = Document { modified: document::modified(&path), path: Some(path.clone()), ..Document::default() };
        Ok(Opened { doc, kind: Kind::Fixed, content: Some(content) })
    };
    let ending = path.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    if ending == "pdf" {
        return fixed(pdf::load(&path, None)?.map_or(Content::Locked, Content::Pdf));
    }
    if let Some(content) = packed(&path, &ending)? {
        return fixed(content);
    }
    if ending == "rtf" {
        return fixed(Content::Page(Paper { blocks: rtf::read(&std::fs::read(&path)?)?, ..Paper::default() }));
    }
    if matches!(ending.as_str(), "doc" | "xls" | "ppt") {
        bail!("Office’s older files can’t be read here. Save it as .{ending}x first.");
    }
    let doc = Document::load(path.clone())?;
    if doc.text.contains('\0') {
        let text = preview(&doc.text)?;
        let title = block::Span { text: "Read only · ␀ marks a null character".into(), ..Default::default() };
        let blocks = vec![
            Block::new(block::Kind::Heading(3, vec![title])),
            Block::new(block::Kind::Code { lang: String::new(), text }),
        ];
        return fixed(Content::Page(Paper { blocks, ..Paper::default() }));
    }
    let kind = Kind::of(&path);
    let content = kind.reads().then(|| read(kind, &doc, false)).transpose()?;
    Ok(Opened { doc, kind, content })
}
fn preview(text: &str) -> Result<String> {
    let nulls = text.bytes().filter(|b| *b == 0).count();
    if nulls > (text.len() / 32).max(1)
        || text.chars().any(|c| c.is_control() && !matches!(c, '\0' | '\n' | '\t'))
    {
        bail!("This file contains binary data. Choose a text file.");
    }
    Ok(text.replace('\0', "␀"))
}

#[test]
fn a_stray_null_is_visible_but_binary_data_is_refused() -> Result<()> {
    assert_eq!(preview("before\0after")?, "before␀after");
    assert!(preview("abc\0\0\0def").is_err());
    assert!(preview("abc\0\u{1}def").is_err());
    Ok(())
}
/// Files that are archives of markup: Office's, OpenDocument and e-books.
fn packed(path: &Path, ending: &str) -> Result<Option<Content>> {
    let paper = |blocks| Paper { blocks, pictures: Pictures::Inside(path.into()), ..Paper::default() };
    let open = || office::Archive::open(path);
    Ok(Some(match ending {
        "docx" | "docm" | "dotx" => Content::Page(paper(office::word(&mut open()?)?)),
        "pptx" | "pptm" | "ppsx" => Content::Page(paper(office::slides(&mut open()?)?)),
        "odt" | "ott" | "odp" => Content::Page(paper(office::open_document(&mut open()?)?)),
        "xlsx" | "xlsm" | "xltx" => Content::Sheets(sheet::workbook(&mut open()?)?),
        "epub" => {
            let book = office::book(&mut open()?)?;
            Content::Page(Paper { anchors: book.anchors, ..paper(book.b.blocks) })
        }
        _ => return Ok(None),
    }))
}

/// What a text reads as. `breaks` keeps the lines of a note as they were typed.
pub fn read(kind: Kind, doc: &Document, breaks: bool) -> Result<Content> {
    let folder = doc.path.as_deref().and_then(Path::parent);
    let pictures = folder.map_or(Pictures::None, |f| Pictures::Folder(f.into()));
    Ok(match kind {
        Kind::Cells(tabs) => Content::Sheets(vec![sheet::csv(&doc.text, tabs)?]),
        Kind::Web => {
            let page = html::read(&doc.text);
            Content::Page(Paper { blocks: page.b.blocks, anchors: page.anchors, pictures })
        }
        _ => {
            let blocks = markdown::read(&doc.text, breaks);
            let anchors = block::outline(&blocks).into_iter().map(|(at, _, name)| (block::anchor(&name), at)).collect();
            Content::Page(Paper { blocks, anchors, pictures })
        }
    })
}

impl Pictures {
    /// A picture by its name in the document, no wider than a page needs.
    pub fn load(&self, name: &str) -> Result<Image> {
        let mut image = match self {
            Self::None => bail!("no pictures"),
            Self::Folder(folder) => picture::open(&beside(folder, name).context("not beside the document")?)?.image,
            Self::Inside(file) => picture::read(&office::Archive::open(file)?.bytes(name)?[..])?,
        };
        while image.width > 3000 {
            image = picture::half(&image);
        }
        Ok(image)
    }
}
/// The file a relative name means. Web addresses, and other machines, are none.
pub fn beside(folder: &Path, name: &str) -> Option<PathBuf> {
    let name = name.strip_prefix("file:///").unwrap_or(name);
    if name.contains("://") || name.starts_with("data:") || name.starts_with("//") || name.starts_with("\\\\") {
        return None;
    }
    let name = html::percent(name.split(['#', '?']).next().unwrap_or(name));
    (!name.is_empty()).then(|| folder.join(name.replace('/', "\\")))
}

/// A file as pages to print, with nothing on the screen.
pub fn paper(path: &Path) -> Result<Paper> {
    let opened = open(path.into())?;
    Ok(match opened.content {
        Some(Content::Page(paper)) => paper,
        Some(Content::Sheets(sheets)) => Grid::new(sheets).paper(),
        Some(_) => bail!("That is a PDF already."),
        None => {
            let lang = path.extension().unwrap_or_default().to_string_lossy().into_owned();
            let text = opened.doc.text.as_ref().clone();
            Paper { blocks: vec![Block::new(block::Kind::Code { lang, text })], ..Paper::default() }
        }
    })
}

/// All of a file as text, for agents: documents and tables as Markdown, PDFs page by page.
pub fn text(opened: Opened, from: usize, pages: usize) -> Result<(String, Option<usize>)> {
    if !matches!(opened.kind, Kind::Fixed | Kind::Web) {
        return Ok((std::sync::Arc::unwrap_or_clone(opened.doc.text), None));
    }
    Ok(match opened.content.context("nothing to read")? {
        Content::Page(page) => (block::markdown(&page.blocks, str::to_owned), None),
        Content::Sheets(sheets) => (sheets.iter().map(cells).collect::<Vec<_>>().join("\n"), None),
        Content::Pdf(document) => (document.text(from, pages)?, Some(document.pages())),
        Content::Locked => bail!("This PDF asks for a password. Open it in Notes and type it there."),
    })
}
fn cells(sheet: &Sheet) -> String {
    let mut out = if sheet.name.is_empty() { String::new() } else { format!("# {}\n", sheet.name) };
    for row in 0..sheet.len() {
        out.push_str(&sheet.row(row).collect::<Vec<_>>().join("\t"));
        out.push('\n');
    }
    out
}
