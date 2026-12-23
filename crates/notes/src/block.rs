//! What a document is made of once read, whatever kind of file it came from. Lists are flat:
//! each item is a block with a depth and a mark, so a long document can be drawn in part.
use std::ops::Range;

/// Text in one style.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Span {
    pub text: String,
    pub style: Style,
}
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Style {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub under: bool,
    pub code: bool,
    /// Marked, as with a highlighter.
    pub marked: bool,
    /// Where it leads: a web address, a file beside the document, `#heading`, or one of ours
    /// ([`NOTE`], [`TAG`]).
    pub link: Option<String>,
}
/// A link to another note, by its name.
pub const NOTE: &str = "note:";
/// A link to every note with a tag.
pub const TAG: &str = "tag:";

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Mark {
    #[default]
    None,
    Bullet,
    Number(u64),
    /// A box to tick, and where its `[ ]` is in the source, if it can be ticked there.
    Check(bool, Option<usize>),
    /// More of the item above.
    More,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Start,
    Center,
    End,
}
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Table {
    pub sides: Vec<Side>,
    /// The first row names the columns.
    pub head: bool,
    pub rows: Vec<Vec<Vec<Span>>>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Heading(u8, Vec<Span>),
    Text(Vec<Span>),
    Code { lang: String, text: String },
    Table(Table),
    /// A picture's name in its document, and what it shows in words.
    Picture { name: String, words: String },
    Rule,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub kind: Kind,
    pub mark: Mark,
    /// How deep in lists, from 1; 0 is outside of them.
    pub depth: u8,
    /// How deep in quotes.
    pub quote: u8,
    /// Where it is in a Markdown source.
    pub source: Range<usize>,
}
impl Block {
    pub fn new(kind: Kind) -> Self {
        Self { kind, mark: Mark::None, depth: 0, quote: 0, source: 0..0 }
    }
    pub fn text(&self) -> String {
        match &self.kind {
            Kind::Heading(_, s) | Kind::Text(s) => words(s),
            Kind::Code { text, .. } => text.clone(),
            Kind::Table(t) => {
                let rows = t.rows.iter().map(|r| r.iter().map(|c| words(c)).collect::<Vec<_>>().join("\t"));
                rows.collect::<Vec<_>>().join("\n")
            }
            Kind::Picture { words, .. } => words.clone(),
            Kind::Rule => String::new(),
        }
    }
}

pub fn words(spans: &[Span]) -> String {
    spans.iter().map(|s| s.text.as_str()).collect()
}

/// Everything there is to read, for counting, searching and agents.
pub fn plain(blocks: &[Block]) -> String {
    let mut out = String::new();
    for b in blocks {
        let text = b.text();
        if !text.is_empty() {
            out.push_str(&text);
            out.push('\n');
        }
    }
    out
}

/// The document's headings: the block each is at, its level and its words.
pub fn outline(blocks: &[Block]) -> Vec<(usize, u8, String)> {
    let heading = |(i, b): (usize, &Block)| match &b.kind {
        Kind::Heading(level, s) if !words(s).trim().is_empty() => Some((i, *level, words(s).trim().to_owned())),
        _ => None,
    };
    blocks.iter().enumerate().filter_map(heading).collect()
}

/// A heading's name in a link, as GitHub makes it.
pub fn anchor(heading: &str) -> String {
    heading
        .trim()
        .chars()
        .filter_map(|c| match c {
            ' ' | '-' => Some('-'),
            c if c.is_alphanumeric() || c == '_' => Some(c.to_ascii_lowercase()),
            _ => None,
        })
        .collect()
}

/// Collects blocks from a file whose markup nests, such as a web page or a Word document.
#[derive(Default)]
pub struct Builder {
    pub blocks: Vec<Block>,
    pub spans: Vec<Span>,
    pub style: Style,
    pub mark: Mark,
    pub depth: u8,
    pub quote: u8,
}
impl Builder {
    /// Adds words in the current style, joined to the last ones when that is the same.
    pub fn word(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        match self.spans.last_mut() {
            Some(last) if last.style == self.style => last.text.push_str(text),
            _ => self.spans.push(Span { text: text.into(), style: self.style.clone() }),
        }
    }
    /// The paragraph's words so far, without the space around them.
    pub fn take(&mut self) -> Vec<Span> {
        let mut spans = std::mem::take(&mut self.spans);
        while let Some(first) = spans.first_mut() {
            first.text = first.text.trim_start_matches([' ', '\n']).into();
            if !first.text.is_empty() {
                break;
            }
            spans.remove(0);
        }
        while let Some(last) = spans.last_mut() {
            last.text.truncate(last.text.trim_end_matches([' ', '\n']).len());
            if !last.text.is_empty() {
                break;
            }
            spans.pop();
        }
        spans
    }
    /// Ends the paragraph, if there is one.
    pub fn end(&mut self) {
        let spans = self.take();
        if !spans.is_empty() {
            self.push(Kind::Text(spans));
        }
    }
    pub fn push(&mut self, kind: Kind) {
        let mark = if self.depth == 0 { Mark::None } else { self.mark };
        if self.depth > 0 {
            self.mark = Mark::More;
        }
        self.blocks.push(Block { mark, depth: self.depth, quote: self.quote, ..Block::new(kind) });
    }
}

/// The document as Markdown, for keeping a page, a book or a Word file as a note. `picture`
/// says where a picture is kept.
pub fn markdown(blocks: &[Block], picture: impl Fn(&str) -> String) -> String {
    let mut out = String::new();
    let mut last: Option<&Block> = None;
    for b in blocks {
        let listed = |b: &Block| b.depth > 0;
        if let Some(last) = last {
            out.push('\n');
            if !(listed(last) && listed(b) && b.mark != Mark::More) {
                out.push_str(&"> ".repeat(b.quote.min(last.quote).into()));
                out.push('\n');
            }
        }
        last = Some(b);
        let mut indent = "> ".repeat(b.quote.into());
        let inner = "    ".repeat(b.depth.saturating_sub(1).into());
        let mark = match b.mark {
            Mark::None => String::new(),
            Mark::Bullet => format!("{inner}- "),
            Mark::Number(n) => format!("{inner}{n}. "),
            Mark::Check(done, _) => format!("{inner}- [{}] ", if done { 'x' } else { ' ' }),
            Mark::More => format!("{inner}    "),
        };
        let body = match &b.kind {
            Kind::Heading(level, s) => format!("{} {}", "#".repeat((*level).clamp(1, 6).into()), inline(s)),
            Kind::Text(s) => inline(s),
            Kind::Code { lang, text } => format!("```{lang}\n{}\n```", text.trim_end_matches('\n')),
            Kind::Rule => "---".into(),
            Kind::Picture { name, words } => format!("![{words}]({})", picture(name)),
            Kind::Table(t) => {
                let columns = t.rows.iter().map(Vec::len).max().unwrap_or(0);
                let mut lines = Vec::new();
                for (i, row) in t.rows.iter().enumerate() {
                    let cell = |c: usize| row.get(c).map(|s| inline(s).replace('|', "\\|").replace("  \n", "<br>")).unwrap_or_default();
                    lines.push(format!("| {} |", (0..columns).map(cell).collect::<Vec<_>>().join(" | ")));
                    if i == 0 {
                        let side = |c: usize| match t.sides.get(c) {
                            Some(Side::Center) => ":-:",
                            Some(Side::End) => "--:",
                            _ => "---",
                        };
                        lines.push(format!("| {} |", (0..columns).map(side).collect::<Vec<_>>().join(" | ")));
                    }
                }
                lines.join("\n")
            }
        };
        let rest = " ".repeat(mark.chars().count());
        for (i, line) in body.lines().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            out.push_str(&indent);
            out.push_str(if i == 0 { &mark } else { &rest });
            out.push_str(line);
        }
        indent.clear();
    }
    out.push('\n');
    out
}

fn inline(spans: &[Span]) -> String {
    let mut out = String::new();
    for s in spans {
        // Marks must touch the words they are for.
        let words = s.text.trim();
        let (before, after) = match s.text.find(words) {
            Some(at) if !words.is_empty() => (&s.text[..at], &s.text[at + words.len()..]),
            _ => {
                out.push_str(&s.text);
                continue;
            }
        };
        let mut text = if s.style.code {
            format!("`{words}`")
        } else {
            words.replace('\\', "\\\\").replace('*', "\\*").replace('`', "\\`").replace("[[", "\\[[").replace('\n', "  \n")
        };
        for (on, mark) in [(s.style.bold, "**"), (s.style.italic, "*"), (s.style.strike, "~~"), (s.style.marked, "==")] {
            if on {
                text = format!("{mark}{text}{mark}");
            }
        }
        if let Some(link) = &s.style.link {
            text = match (link.strip_prefix(NOTE), link.strip_prefix(TAG)) {
                (Some(note), _) if note == words => format!("[[{note}]]"),
                (Some(note), _) => format!("[[{note}|{words}]]"),
                (_, Some(_)) => words.into(),
                _ => format!("[{text}](<{link}>)"),
            };
        }
        out.push_str(before);
        out.push_str(&text);
        out.push_str(after);
    }
    out
}
