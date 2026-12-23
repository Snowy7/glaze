//! Web pages, and the chapters of e-books, as blocks. Styles, scripts and layout are left out;
//! what is there to read stays.
use crate::{
    block::{Builder, Kind, Mark, Side, Style, Table},
    markup::{self, Attributes, Part},
};
use std::collections::HashMap;

#[derive(Default)]
pub struct Reader {
    pub b: Builder,
    /// The block each `id` is at.
    pub anchors: HashMap<String, usize>,
    /// The folder the page is in, inside its book.
    pub base: String,
    /// The page itself, which its own `#id` links are about.
    pub page: String,
    pub lists: Vec<Option<u64>>,
    styles: Vec<(String, Style)>,
    pub heading: Option<u8>,
    code: Option<(String, String)>,
    pub tables: Vec<(Table, bool)>,
    /// What is being left out, until it closes.
    skip: Option<(String, usize)>,
}

pub fn read(text: &str) -> Reader {
    let mut reader = Reader::default();
    reader.feed(text);
    reader.end();
    reader
}

impl Reader {
    /// Ready for the next page of a book: what this one never closed must not change it.
    pub fn next(&mut self) {
        let blocks = std::mem::take(&mut self.b.blocks);
        let anchors = std::mem::take(&mut self.anchors);
        *self = Self { b: Builder { blocks, ..Builder::default() }, anchors, ..Self::default() };
    }
    pub fn feed(&mut self, text: &str) {
        for part in markup::html(text) {
            self.part(part);
        }
    }
    /// Ends the paragraph, the heading or a line of a table's cell.
    pub fn end(&mut self) {
        if self.tables.last().is_some_and(|t| t.1) {
            if self.b.spans.last().is_some_and(|s| !s.text.ends_with('\n')) {
                self.b.word("\n");
            }
        } else if let Some(level) = self.heading.take() {
            let spans = self.b.take();
            if !spans.is_empty() {
                self.b.push(Kind::Heading(level, spans));
            }
        } else {
            self.b.end();
        }
    }
    fn part(&mut self, part: Part) {
        if let Some((name, deep)) = &mut self.skip {
            match part {
                Part::Open(open, _, false) if open.eq_ignore_ascii_case(name) => *deep += 1,
                Part::Close(close) if close.eq_ignore_ascii_case(name) => {
                    *deep -= 1;
                    if *deep == 0 {
                        self.skip = None;
                    }
                }
                _ => {}
            }
            return;
        }
        match part {
            Part::Text(text) => self.text(&text),
            Part::Open(name, attributes, closed) => {
                let name = markup::local(name).to_ascii_lowercase();
                self.open(&name, attributes);
                if closed && !matches!(&*name, "br" | "hr" | "img" | "image" | "input") {
                    self.close(&name);
                }
            }
            Part::Close(name) => self.close(&markup::local(name).to_ascii_lowercase()),
        }
    }
    fn text(&mut self, text: &str) {
        if let Some((_, code)) = &mut self.code {
            code.push_str(text);
        } else {
            let open = self.b.spans.last().is_some_and(|s| !s.text.ends_with([' ', '\n']));
            let mut words = String::with_capacity(text.len());
            let mut space = !open;
            for c in text.chars() {
                if c.is_ascii_whitespace() {
                    if !space {
                        words.push(' ');
                    }
                    space = true;
                } else {
                    words.push(c);
                    space = false;
                }
            }
            self.b.word(&words);
        }
    }
    /// Takes a tag of another kind of file as the web page's tag that means the same.
    pub fn open(&mut self, name: &str, a: Attributes) {
        if let Some(id) = a.get("id") {
            let page = &self.page;
            self.anchors.insert(format!("{page}#{id}"), self.b.blocks.len());
        }
        let style = &mut self.b.style;
        let before = style.clone();
        match name {
            "b" | "strong" => style.bold = true,
            "i" | "em" | "cite" | "var" | "dfn" => style.italic = true,
            "u" | "ins" => style.under = true,
            "s" | "del" | "strike" => style.strike = true,
            "mark" => style.marked = true,
            "code" if self.code.is_some() => {
                if let (Some((lang, _)), Some(class)) = (&mut self.code, a.get("class")) {
                    *lang = class.split_whitespace().find_map(|c| c.strip_prefix("language-")).unwrap_or("").into();
                }
                return;
            }
            "code" | "kbd" | "samp" | "tt" => style.code = true,
            "a" => {
                let link = a.get("href").filter(|h| !h.trim_start().to_ascii_lowercase().starts_with("javascript:"));
                let here = |h: &str| if self.page.is_empty() { h.to_owned() } else { target(&self.base, &self.page, h) };
                if let Some(h) = link {
                    style.link = Some(here(&h));
                }
            }
            "br" => self.b.word("\n"),
            "hr" => {
                self.end();
                self.b.push(Kind::Rule);
            }
            "img" | "image" => {
                let name = a.get("src").or_else(|| a.get("href")).or_else(|| a.get("xlink:href"));
                self.picture(name.as_deref().unwrap_or(""), a.get("alt").as_deref().unwrap_or(""));
            }
            "input" if a.get("type").is_some_and(|t| t.eq_ignore_ascii_case("checkbox")) => {
                if self.b.mark == Mark::Bullet {
                    self.b.mark = Mark::Check(a.get("checked").is_some(), None);
                }
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.end();
                if self.tables.is_empty() {
                    self.heading = Some(name.as_bytes()[1] - b'0');
                }
            }
            "pre" => {
                self.end();
                self.code = Some(Default::default());
            }
            "blockquote" => {
                self.end();
                self.b.quote = self.b.quote.saturating_add(1);
            }
            "ul" | "ol" | "menu" => {
                self.end();
                let first = a.get("start").and_then(|n| n.parse().ok()).unwrap_or(1);
                self.list((name == "ol").then_some(first));
            }
            "li" => {
                self.end();
                self.item();
            }
            "table" => {
                self.end();
                self.tables.push(Default::default());
            }
            "tr" => {
                self.cell();
                if let Some((table, _)) = self.tables.last_mut() {
                    table.rows.push(Vec::new());
                }
            }
            "td" | "th" => {
                self.cell();
                if let Some((table, inside)) = self.tables.last_mut() {
                    *inside = true;
                    if name == "th" && table.rows.len() == 1 {
                        table.head = true;
                    }
                }
            }
            "title" | "style" | "script" | "nav" | "svg" | "noscript" | "template" | "iframe" | "object" | "select" | "math" => {
                self.skip = Some((name.into(), 1));
            }
            name if stands_alone(name) => self.end(),
            _ => {}
        }
        if self.b.style != before {
            self.styles.push((name.into(), before));
        }
    }
    pub fn close(&mut self, name: &str) {
        if let Some(at) = self.styles.iter().rposition(|(open, _)| open == name) {
            self.b.style = self.styles.swap_remove(at).1;
            self.styles.truncate(at);
        }
        match name {
            "pre" => {
                if let Some((lang, text)) = self.code.take() {
                    let text = text.trim_matches('\n').to_owned();
                    self.b.push(Kind::Code { lang, text });
                }
            }
            "blockquote" => {
                self.end();
                self.b.quote = self.b.quote.saturating_sub(1);
            }
            "ul" | "ol" | "menu" => {
                self.end();
                self.list_end();
            }
            "li" => self.end(),
            "td" | "th" | "tr" => self.cell(),
            "table" => {
                self.cell();
                if let Some((mut table, _)) = self.tables.pop() {
                    table.rows.retain(|r| r.iter().any(|c| !c.is_empty()));
                    let columns = table.rows.iter().map(Vec::len).max().unwrap_or(0);
                    table.sides = vec![Side::Start; columns];
                    if !self.tables.is_empty() {
                        // A table in a table: its words belong to the cell it is in.
                        for cell in table.rows.into_iter().flatten() {
                            self.b.spans.extend(cell);
                            self.b.word(" ");
                        }
                    } else if columns == 1 {
                        for cell in table.rows.into_iter().flatten() {
                            self.b.push(Kind::Text(cell));
                        }
                    } else if columns > 1 {
                        self.b.push(Kind::Table(table));
                    }
                }
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => self.end(),
            name if stands_alone(name) => self.end(),
            _ => {}
        }
    }
    fn cell(&mut self) {
        if let Some((table, inside)) = self.tables.last_mut()
            && std::mem::take(inside)
        {
            let cell = self.b.take();
            match table.rows.last_mut() {
                Some(row) => row.push(cell),
                None => table.rows.push(vec![cell]),
            }
        }
    }
    pub fn list(&mut self, number: Option<u64>) {
        self.lists.push(number);
        self.b.depth = self.lists.len().min(12) as u8;
        self.b.mark = Mark::More;
    }
    pub fn list_end(&mut self) {
        self.lists.pop();
        self.b.depth = self.lists.len().min(12) as u8;
        self.b.mark = Mark::More;
    }
    pub fn item(&mut self) {
        self.b.mark = match self.lists.last_mut() {
            Some(Some(n)) => {
                *n += 1;
                Mark::Number(*n - 1)
            }
            _ => Mark::Bullet,
        };
        self.b.depth = self.b.depth.max(1);
    }
    /// A picture kept with the document is shown; one on the internet is only named, since
    /// opening a file must not tell anybody.
    pub fn picture(&mut self, name: &str, words: &str) {
        let away = name.contains("://") || name.starts_with("//");
        if away || self.tables.last().is_some_and(|t| t.1) {
            if !words.is_empty() {
                let link = std::mem::take(&mut self.b.style.link);
                self.b.style.link = link.clone().or_else(|| away.then(|| name.to_owned()));
                self.b.word(words);
                self.b.style.link = link;
            }
        } else if !name.is_empty() {
            let heading = self.heading;
            self.end();
            self.heading = heading;
            let name = if self.page.is_empty() { name.to_owned() } else { join(&self.base, name) };
            self.b.push(Kind::Picture { name, words: words.into() });
        }
    }
}

fn stands_alone(name: &str) -> bool {
    matches!(
        name,
        "p" | "div" | "section" | "article" | "header" | "footer" | "main" | "aside" | "figure" | "figcaption"
            | "address" | "form" | "fieldset" | "legend" | "dl" | "dt" | "dd" | "details" | "summary" | "center"
            | "caption" | "hgroup" | "body" | "head" | "option" | "label"
    )
}

/// A link of the page `page` in the folder `base`: a place in the same book, or what it was.
fn target(base: &str, page: &str, link: &str) -> String {
    if let Some(id) = link.strip_prefix('#') {
        format!("{page}#{id}")
    } else if link.contains(':') {
        link.into()
    } else {
        join(base, link)
    }
}

/// `name` as seen from the folder `base`, inside an archive.
pub fn join(base: &str, name: &str) -> String {
    let name = percent(name);
    let name = name.split('?').next().unwrap_or("");
    let from = if name.starts_with('/') { "" } else { base };
    let mut parts: Vec<&str> = from.split('/').filter(|p| !p.is_empty()).collect();
    for part in name.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    parts.join("/")
}

/// Undoes `%20` and the like.
pub fn percent(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let code = (bytes[i] == b'%')
            .then(|| text.get(i + 1..i + 3).and_then(|hex| u8::from_str_radix(hex, 16).ok()))
            .flatten();
        out.push(code.unwrap_or(bytes[i]));
        i += if code.is_some() { 3 } else { 1 };
    }
    String::from_utf8(out).unwrap_or_else(|_| text.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::markdown;
    #[test]
    fn a_page_keeps_what_there_is_to_read() {
        let page = read(
            "<head><title>A &amp; B</title><style>p{}</style></head><h1>Title</h1><p>One\n  <b>bold</b> and <a href='https://x.y'>a link</a>.\
             <ul><li>first<ul><li>inner</ul><li><p>second</p><p>more</p></ul><pre><code class='language-rs'>let a = 1;\n</code></pre>\
             <table><tr><th>a<th>b<tr><td>1<td><p>2</p></table><blockquote>said</blockquote><img src='https://x/y.png' alt='away'>",
        );
        let text = markdown(&page.b.blocks, str::to_owned);
        assert_eq!(
            text,
            "# Title\n\nOne **bold** and [a link](<https://x.y>).\n\n- first\n    - inner\n- second\n\n    more\n\n```rs\nlet a = 1;\n```\n\n\
             | a | b |\n| --- | --- |\n| 1 | 2 |\n\n> said\n\n[away](<https://x/y.png>)\n"
        );
    }
    #[test]
    fn paths_inside_a_book() {
        assert_eq!(join("OEBPS/text", "../img/a%20b.png"), "OEBPS/img/a b.png");
        assert_eq!(target("t", "t/one.xhtml", "two.xhtml#x"), "t/two.xhtml#x");
        assert_eq!(target("t", "t/one.xhtml", "#x"), "t/one.xhtml#x");
    }
}
