//! Markdown as blocks: GitHub's kind, with links between notes and tags.
use crate::{
    block::{Block, Kind, Mark, NOTE, Side, Span, Style, TAG, Table},
    html,
};
use pulldown_cmark::{Alignment, BlockQuoteKind, CodeBlockKind, Event, LinkType, Options, Parser, Tag, TagEnd};

/// `breaks` keeps each line of a paragraph on its own line, as people write notes.
pub fn read(source: &str, breaks: bool) -> Vec<Block> {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_WIKILINKS
        | Options::ENABLE_GFM
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;
    let mut r = html::Reader::default();
    let mut styles: Vec<Style> = Vec::new();
    let mut code: Option<(String, String)> = None;
    let mut table: Option<Table> = None;
    let mut page: Option<String> = None;
    let mut facts = false;
    let mut picture: Option<(String, String)> = None;
    for (event, range) in Parser::new_ext(source, options).into_offset_iter() {
        let known = r.b.blocks.len();
        match event {
            Event::Start(tag) => {
                let before = r.b.style.clone();
                match tag {
                    Tag::Heading { .. } | Tag::Paragraph => {}
                    Tag::BlockQuote(kind) => {
                        r.end();
                        r.b.quote = r.b.quote.saturating_add(1);
                        let name = match kind {
                            Some(BlockQuoteKind::Note) => "Note",
                            Some(BlockQuoteKind::Tip) => "Tip",
                            Some(BlockQuoteKind::Important) => "Important",
                            Some(BlockQuoteKind::Warning) => "Warning",
                            Some(BlockQuoteKind::Caution) => "Caution",
                            None => "",
                        };
                        if !name.is_empty() {
                            let style = Style { bold: true, ..Style::default() };
                            r.b.push(Kind::Text(vec![Span { text: name.into(), style }]));
                        }
                    }
                    Tag::CodeBlock(kind) => {
                        r.end();
                        let lang = match kind {
                            CodeBlockKind::Fenced(info) => info.split([' ', ',', '{']).next().unwrap_or("").to_owned(),
                            CodeBlockKind::Indented => String::new(),
                        };
                        code = Some((lang, String::new()));
                    }
                    Tag::MetadataBlock(_) => {
                        facts = true;
                        code = Some(Default::default());
                    }
                    Tag::HtmlBlock => page = Some(String::new()),
                    Tag::List(first) => {
                        r.end();
                        r.list(first);
                    }
                    Tag::Item => {
                        r.end();
                        r.item();
                    }
                    Tag::FootnoteDefinition(name) => r.b.word(&format!("[{name}] ")),
                    Tag::Table(sides) => {
                        let side = |a: &Alignment| match a {
                            Alignment::Center => Side::Center,
                            Alignment::Right => Side::End,
                            _ => Side::Start,
                        };
                        table = Some(Table { head: true, sides: sides.iter().map(side).collect(), rows: Vec::new() });
                    }
                    Tag::TableHead | Tag::TableRow => {
                        if let Some(t) = &mut table {
                            t.rows.push(Vec::new());
                        }
                    }
                    Tag::Strong => r.b.style.bold = true,
                    Tag::Emphasis => r.b.style.italic = true,
                    Tag::Strikethrough => r.b.style.strike = true,
                    Tag::Link { link_type: LinkType::WikiLink { .. }, dest_url, .. } => {
                        r.b.style.link = Some(format!("{NOTE}{dest_url}"));
                    }
                    Tag::Link { dest_url, .. } => r.b.style.link = Some(dest_url.into_string()),
                    Tag::Image { dest_url, .. } => picture = Some((dest_url.into_string(), String::new())),
                    _ => {}
                }
                if r.b.style != before {
                    styles.push(before);
                }
            }
            Event::End(tag) => match tag {
                TagEnd::Strong | TagEnd::Emphasis | TagEnd::Strikethrough | TagEnd::Link => {
                    r.b.style = styles.pop().unwrap_or_default();
                }
                TagEnd::Heading(level) => {
                    let spans = enrich(r.b.take());
                    r.b.push(Kind::Heading(level as u8, spans));
                }
                TagEnd::Paragraph | TagEnd::Item | TagEnd::FootnoteDefinition => r.end(),
                TagEnd::BlockQuote(_) => {
                    r.end();
                    r.b.quote = r.b.quote.saturating_sub(1);
                }
                TagEnd::List(_) => {
                    r.end();
                    r.list_end();
                }
                TagEnd::CodeBlock => {
                    if let Some((lang, text)) = code.take() {
                        let text = text.strip_suffix('\n').map(str::to_owned).unwrap_or(text);
                        r.b.push(Kind::Code { lang, text });
                    }
                }
                TagEnd::MetadataBlock(_) => {
                    facts = false;
                    let text = code.take().unwrap_or_default().1;
                    let fact = |line: &str| {
                        let (name, value) = line.split_once(':')?;
                        let cell = |s: &str| vec![Span { text: s.trim().trim_matches('"').into(), ..Span::default() }];
                        (!value.trim().is_empty()).then(|| vec![cell(name), cell(value)])
                    };
                    let rows: Vec<_> = text.lines().filter_map(fact).collect();
                    if !rows.is_empty() {
                        r.b.push(Kind::Table(Table { sides: vec![Side::Start; 2], head: false, rows }));
                    }
                }
                TagEnd::HtmlBlock => {
                    if let Some(text) = page.take() {
                        r.feed(&text);
                        r.end();
                    }
                }
                TagEnd::TableCell => {
                    let cell = enrich(r.b.take());
                    if let Some(row) = table.as_mut().and_then(|t| t.rows.last_mut()) {
                        row.push(cell);
                    }
                }
                TagEnd::Table => {
                    if let Some(t) = table.take() {
                        r.b.push(Kind::Table(t));
                    }
                }
                TagEnd::Image => {
                    if let Some((name, words)) = picture.take() {
                        if table.is_some() {
                            r.b.word(&words);
                        } else {
                            r.picture(&name, &words);
                        }
                    }
                }
                _ => {}
            },
            Event::Text(text) => match (&mut code, &mut picture) {
                (Some((_, code)), _) => code.push_str(&text),
                (_, Some((_, words))) => words.push_str(&text),
                _ => r.b.word(&text),
            },
            Event::Code(text) => {
                let before = std::mem::replace(&mut r.b.style.code, true);
                r.b.word(&text);
                r.b.style.code = before;
            }
            Event::Html(text) if !facts => match &mut page {
                Some(page) => page.push_str(&text),
                None => r.feed(&text),
            },
            Event::InlineHtml(text) => r.feed(&text),
            Event::FootnoteReference(name) => r.b.word(&format!("[{name}]")),
            Event::SoftBreak => r.b.word(if breaks { "\n" } else { " " }),
            Event::HardBreak => r.b.word("\n"),
            Event::Rule => r.b.push(Kind::Rule),
            Event::TaskListMarker(done) => r.b.mark = Mark::Check(done, Some(range.start)),
            _ => {}
        }
        for block in &mut r.b.blocks[known..] {
            block.source = range.clone();
            if let Kind::Text(spans) = &mut block.kind {
                *spans = enrich(std::mem::take(spans));
            }
        }
    }
    r.end();
    r.b.blocks
}

/// Finds what people write without marks: web addresses, `#tags` and `==marked==` words.
fn enrich(spans: Vec<Span>) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::with_capacity(spans.len());
    for span in spans {
        if span.style.code || span.style.link.is_some() || !span.text.contains(['#', ':', '=']) {
            out.push(span);
            continue;
        }
        let (text, style) = (&span.text, &span.style);
        let mut from = 0;
        let mut at = 0;
        while at < text.len() {
            let rest = &text[at..];
            let start = text[..at].chars().next_back().is_none_or(|c| c.is_whitespace() || "([{\"'".contains(c));
            let found = if start && (rest.starts_with("https://") || rest.starts_with("http://")) {
                let end = rest.find(|c: char| c.is_whitespace() || "<>\"".contains(c)).unwrap_or(rest.len());
                let end = rest[..end].trim_end_matches(['.', ',', ';', ':', '!', '?', ')', '\'']).len();
                Some((end, end, 0, Style { link: Some(rest[..end].into()), ..style.clone() }))
            } else if start && rest.starts_with('#') {
                tag(rest).map(|end| (end, end, 0, Style { link: Some(format!("{TAG}{}", &rest[1..end])), ..style.clone() }))
            } else if let Some(inside) = rest.strip_prefix("==") {
                let end = inside.find("==").filter(|&e| e > 0 && !inside[..e].starts_with([' ', '=']));
                end.map(|e| (e + 4, e + 2, 2, Style { marked: true, ..style.clone() }))
            } else {
                None
            };
            match found {
                Some((end, last, first, style)) => {
                    if from < at {
                        out.push(Span { text: text[from..at].into(), style: span.style.clone() });
                    }
                    out.push(Span { text: rest[first..last].into(), style });
                    at += end;
                    from = at;
                }
                None => at += rest.chars().next().map_or(1, char::len_utf8),
            }
        }
        if from < text.len() {
            out.push(Span { text: text[from..].into(), style: span.style });
        }
    }
    out
}
/// Where a tag that starts here ends: letters and numbers, not only numbers.
pub fn tag(text: &str) -> Option<usize> {
    let body = text.strip_prefix('#')?;
    let end = body.find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '-' | '/'))).unwrap_or(body.len());
    let name = &body[..end];
    (name.chars().any(char::is_alphabetic) && !name.ends_with('/')).then_some(end + 1)
}

/// The tags in a source, in the order they come, each once.
pub fn tags(source: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut code = false;
    for line in source.lines() {
        let line = line.trim_start();
        if line.starts_with("```") || line.starts_with("~~~") {
            code = !code;
        }
        if code {
            continue;
        }
        for (i, _) in line.match_indices('#') {
            if line[..i].chars().next_back().is_none_or(|c| c.is_whitespace() || c == '(')
                && let Some(end) = tag(&line[i..])
            {
                let name = line[i + 1..i + end].to_lowercase();
                if !out.contains(&name) {
                    out.push(name);
                }
            }
        }
    }
    out
}

/// The notes a source links to.
pub fn links(source: &str) -> Vec<String> {
    let inside = source.split("[[").skip(1).filter_map(|s| s.split_once("]]")).map(|s| s.0);
    inside
        .filter(|s| !s.contains('\n'))
        .map(|s| s.split(['|', '#']).next().unwrap_or("").trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect()
}

/// The source with the box at `at` ticked or cleared.
pub fn tick(source: &str, at: usize, done: bool) -> Option<String> {
    let mark = source.get(at..at + 3)?;
    if !(mark.starts_with('[') && mark.ends_with(']')) {
        return None;
    }
    let mut out = source.to_owned();
    out.replace_range(at + 1..at + 2, if done { "x" } else { " " });
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::markdown;
    #[test]
    fn what_people_write_becomes_what_they_mean() {
        let source = "---\ntitle: Plan\n---\n# Plan\n\nSee [[Other note]] and [[Other note|that]] for #work/big, not #12.\n\n\
                      - [ ] buy **milk**\n- [x] done\n  1. inner\n\n> [!TIP]\n> Try ==this== at https://a.b/c.\n\n```rust\nfn a() {}\n```\n\n\
                      | a | b |\n|---|--:|\n| 1 | `x` |\n\n<p align=center><img src=\"logo.png\" alt=\"Logo\"></p>\n";
        let blocks = read(source, false);
        let kinds: Vec<_> = blocks.iter().map(|b| (b.mark, b.depth, b.quote, b.text())).collect();
        assert_eq!(kinds[0].3, "title\tPlan");
        assert_eq!(kinds[1].3, "Plan");
        let Kind::Text(spans) = &blocks[2].kind else { panic!() };
        let links: Vec<_> = spans.iter().filter_map(|s| s.style.link.as_deref()).collect();
        assert_eq!(links, ["note:Other note", "note:Other note", "tag:work/big"]);
        let (box_, at) = match kinds[3].0 {
            Mark::Check(done, Some(at)) => (done, at),
            other => panic!("{other:?}"),
        };
        assert!(!box_ && source[at..].starts_with("[ ] buy"));
        assert!(tick(source, at, true).unwrap().contains("- [x] buy"));
        assert!(matches!(kinds[4].0, Mark::Check(true, _)));
        assert_eq!((kinds[5].0, kinds[5].1), (Mark::Number(1), 2));
        assert_eq!((kinds[6].2, kinds[6].3.as_str()), (1, "Tip"));
        let Kind::Text(spans) = &blocks[7].kind else { panic!() };
        assert!(spans.iter().any(|s| s.style.marked && s.text == "this"));
        assert!(spans.iter().any(|s| s.style.link.as_deref() == Some("https://a.b/c")));
        assert_eq!(blocks[8].kind, Kind::Code { lang: "rust".into(), text: "fn a() {}".into() });
        assert!(matches!(&blocks[9].kind, Kind::Table(t) if t.head && t.sides[1] == Side::End && t.rows.len() == 2));
        assert_eq!(blocks[10].kind, Kind::Picture { name: "logo.png".into(), words: "Logo".into() });
        assert_eq!(tags(source), ["work/big"]);
        assert_eq!(super::links(source), ["Other note", "Other note"]);
        // Written out and read again, it is the same document.
        let again = read(&markdown(&blocks[1..], str::to_owned), false);
        let text = |b: &[Block]| b.iter().map(|b| (b.mark == Mark::Bullet, b.depth, b.quote, b.text())).collect::<Vec<_>>();
        assert_eq!(text(&again)[..6], text(&blocks[1..])[..6]);
    }
}
