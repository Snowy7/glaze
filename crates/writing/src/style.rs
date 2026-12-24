//! How text looks while it is written: Markdown shows what its marks mean, with the marks
//! themselves quiet, and code has its colours. Only the look changes, never the text.
use crate::code::{self, Rules, Tone};
use glaze_ui::{Rgba, Theme};
use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};
use std::ops::Range;

/// Longer texts stay plain, so typing never waits.
pub const LONGEST: usize = 256 * 1024;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Ink {
    #[default]
    Text,
    /// Marks: there when looked for.
    Faint,
    Quiet,
    Link,
    Code(Tone),
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct Look {
    /// A heading's level.
    pub level: u8,
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub mono: bool,
    pub marked: bool,
    pub ink: Ink,
}
/// A stretch of one look, in UTF-16 units as the editor counts them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Piece {
    pub start: i32,
    pub end: i32,
    pub look: Look,
}

/// Behind marked words.
pub fn marker_ink(theme: &Theme) -> Rgba {
    if theme.dark() { Rgba::new(0.98, 0.8, 0.25, 0.32) } else { Rgba::new(1.0, 0.85, 0.2, 0.5) }
}

/// The ink of a kind of code, calm on both a light and a dark page.
pub fn ink(tone: Tone, theme: &Theme) -> Rgba {
    let of = |light: u32, dark: u32| {
        let v = if theme.dark() { dark } else { light };
        let part = |shift: u32| ((v >> shift) & 255) as f32 / 255.0;
        Rgba::new(part(16), part(8), part(0), 1.0)
    };
    match tone {
        Tone::Comment => theme.color.tertiary,
        Tone::Text => of(0x2e7d4f, 0x9cd6a8),
        Tone::Number => of(0xa85a00, 0xf0b278),
        Tone::Word => of(0x8a3fa0, 0xd29be8),
        Tone::Name => of(0x1f6fb2, 0x8cc4f5),
    }
}
/// Where a tag that starts here ends: letters and numbers, not only numbers.
pub fn tag(text: &str) -> Option<usize> {
    let body = text.strip_prefix('#')?;
    let end = body.find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '-' | '/'))).unwrap_or(body.len());
    let name = &body[..end];
    (name.chars().any(char::is_alphabetic) && !name.ends_with('/')).then_some(end + 1)
}

/// Every byte's look, painted over in the order things nest.
struct Canvas<'a> {
    text: &'a str,
    looks: Vec<Look>,
}
impl Canvas<'_> {
    fn paint(&mut self, range: Range<usize>, with: impl Fn(&mut Look)) {
        self.looks.get_mut(range).unwrap_or_default().iter_mut().for_each(with);
    }
    fn faint(&mut self, range: Range<usize>) {
        self.paint(range, |l| l.ink = Ink::Faint);
    }
    /// The marks on both sides of a stretch.
    fn marks(&mut self, range: &Range<usize>, len: usize) {
        self.faint(range.start..(range.start + len).min(range.end));
        self.faint(range.end.saturating_sub(len).max(range.start)..range.end);
    }
    fn pieces(self) -> Vec<Piece> {
        let mut out: Vec<Piece> = Vec::new();
        let mut at = 0;
        for (i, c) in self.text.char_indices() {
            let look = self.looks[i];
            let end = at + c.len_utf16() as i32;
            match out.last_mut() {
                Some(last) if last.look == look => last.end = end,
                _ => out.push(Piece { start: at, end, look }),
            }
            at = end;
        }
        out
    }
}

pub fn code(rules: &Rules, text: &str) -> Vec<Piece> {
    let look = Look { mono: true, ..Look::default() };
    let mut canvas = Canvas { text, looks: vec![look; text.len()] };
    for (range, tone) in code::tones(rules, text) {
        canvas.paint(range, |l| l.ink = Ink::Code(tone));
    }
    canvas.pieces()
}

pub fn markdown(text: &str) -> Vec<Piece> {
    let mut c = Canvas { text, looks: vec![Look::default(); text.len()] };
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_WIKILINKS
        | Options::ENABLE_YAML_STYLE_METADATA_BLOCKS;
    let mut link = 0;
    // Items whose own words have not come yet: what is before them is the item's mark.
    let mut item: Option<usize> = None;
    let mut fence: Option<(Option<&Rules>, Range<usize>)> = None;
    let bytes = text.as_bytes();
    for (event, range) in Parser::new_ext(text, options).into_offset_iter() {
        if let Some(start) = item
            && !matches!(event, Event::Start(Tag::Paragraph))
        {
            item = None;
            c.faint(start..range.start.max(start));
        }
        match event {
            Event::Start(tag) => match tag {
                Tag::Heading { level, .. } => {
                    let level = level as u8;
                    c.paint(range.clone(), |l| {
                        l.level = level;
                        l.bold = true;
                    });
                    let marks = bytes[range.clone()].iter().take_while(|b| **b == b'#').count();
                    if marks > 0 {
                        c.faint(range.start..range.start + marks);
                    } else if let Some(line) = text[range.clone()].trim_end().rfind('\n') {
                        // A heading by the line drawn under it.
                        c.faint(range.start + line..range.end);
                    }
                }
                Tag::Strong => {
                    c.paint(range.clone(), |l| l.bold = true);
                    c.marks(&range, 2);
                }
                Tag::Emphasis => {
                    c.paint(range.clone(), |l| l.italic = true);
                    c.marks(&range, 1);
                }
                Tag::Strikethrough => {
                    c.paint(range.clone(), |l| {
                        l.strike = true;
                        l.ink = Ink::Quiet;
                    });
                    let marks = bytes[range.clone()].iter().take_while(|b| **b == b'~').count();
                    c.paint(range.clone(), |l| l.strike = true);
                    c.marks(&range, marks);
                }
                Tag::Link { .. } | Tag::Image { .. } => {
                    c.faint(range);
                    link += 1;
                }
                Tag::BlockQuote(_) => {
                    c.paint(range.clone(), |l| l.ink = Ink::Quiet);
                    let mut at = range.start;
                    for line in text[range].split_inclusive('\n') {
                        let marks = line.find(|ch: char| !matches!(ch, '>' | ' ')).unwrap_or(line.len());
                        c.faint(at..at + marks);
                        at += line.len();
                    }
                }
                Tag::Item => item = Some(range.start),
                Tag::CodeBlock(kind) => {
                    c.paint(range.clone(), |l| {
                        l.mono = true;
                        l.ink = Ink::Faint;
                    });
                    let rules = match kind {
                        CodeBlockKind::Fenced(info) => code::rules(info.split([' ', ',', '{']).next().unwrap_or("")),
                        CodeBlockKind::Indented => None,
                    };
                    fence = Some((rules, range.start..range.start));
                }
                Tag::Table(_) => {
                    c.paint(range.clone(), |l| l.mono = true);
                    for (i, _) in text[range.clone()].match_indices('|') {
                        c.faint(range.start + i..range.start + i + 1);
                    }
                    // The line under the heading.
                    if let Some(rule) = text[range.clone()].split_inclusive('\n').nth(1) {
                        let at = rule.as_ptr() as usize - text.as_ptr() as usize;
                        c.faint(at..at + rule.len());
                    }
                }
                Tag::HtmlBlock | Tag::MetadataBlock(_) => c.paint(range, |l| {
                    l.mono = true;
                    l.ink = Ink::Quiet;
                }),
                _ => {}
            },
            Event::End(TagEnd::Link | TagEnd::Image) => link -= 1,
            Event::End(TagEnd::CodeBlock) => {
                if let Some((Some(rules), inside)) = fence.take() {
                    for (tone_at, tone) in code::tones(rules, &text[inside.clone()]) {
                        c.paint(inside.start + tone_at.start..inside.start + tone_at.end, |l| l.ink = Ink::Code(tone));
                    }
                }
            }
            Event::Text(_) => {
                if let Some((_, inside)) = &mut fence {
                    if inside.start == inside.end {
                        *inside = range.clone();
                    }
                    inside.end = range.end;
                    c.paint(range, |l| l.ink = Ink::Text);
                } else if link > 0 {
                    c.paint(range, |l| l.ink = Ink::Link);
                } else {
                    words(&mut c, range);
                }
            }
            Event::Code(_) => {
                c.paint(range.clone(), |l| {
                    l.mono = true;
                    l.marked = false;
                });
                let marks = bytes[range.clone()].iter().take_while(|b| **b == b'`').count();
                c.marks(&range, marks);
            }
            Event::InlineHtml(_) => c.paint(range, |l| l.ink = Ink::Quiet),
            Event::TaskListMarker(done) => {
                c.paint(range.clone(), |l| {
                    l.mono = true;
                    l.ink = Ink::Link;
                });
                if done {
                    let end = text[range.end..].find('\n').map_or(text.len(), |e| range.end + e);
                    c.paint(range.end..end, |l| l.ink = Ink::Quiet);
                }
            }
            Event::Rule => c.faint(range),
            _ => {}
        }
    }
    c.pieces()
}
/// What only notes have: `#tags`, `==marked==` and bare addresses.
fn words(c: &mut Canvas, range: Range<usize>) {
    let text = &c.text[range.clone()];
    let mut at = 0;
    while let Some(found) = text[at..].find(['#', '=', 'h']) {
        let i = at + found;
        let rest = &text[i..];
        let fresh = c.text[..range.start + i].chars().next_back().is_none_or(|p| p.is_whitespace() || p == '(');
        let (len, ink) = match rest.as_bytes()[0] {
            b'#' if fresh => (tag(rest), Ink::Link),
            b'h' if fresh && (rest.starts_with("https://") || rest.starts_with("http://")) => {
                (Some(rest.find(char::is_whitespace).unwrap_or(rest.len())), Ink::Link)
            }
            b'=' if rest.starts_with("==") => {
                let end = rest[2..].find("==").filter(|e| *e > 0 && !rest[2..2 + e].starts_with([' ', '='])).map(|e| e + 4);
                if let Some(end) = end {
                    let whole = range.start + i..range.start + i + end;
                    c.paint(whole.clone(), |l| l.marked = true);
                    c.marks(&whole, 2);
                    at = i + end;
                    continue;
                }
                (None, Ink::Text)
            }
            _ => (None, Ink::Text),
        };
        match len {
            Some(len) => {
                c.paint(range.start + i..range.start + i + len, |l| l.ink = ink);
                at = i + len;
            }
            None => at = i + 1,
        }
    }
}

/// The part of the text to dress again after an edit, from what the editor shows now and what
/// it should show, which is `grown` units longer: the pieces to apply.
pub fn changed(old: &[Piece], new: &[Piece], grown: i32) -> Range<usize> {
    let first = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let left = old.len().min(new.len()) - first;
    let same = |(a, b): &(&Piece, &Piece)| a.look == b.look && a.start + grown == b.start && a.end + grown == b.end;
    let last = old.iter().rev().zip(new.iter().rev()).take(left).take_while(same).count();
    first..new.len() - last
}

/// What Enter does on a line of a list or a quote.
#[derive(Debug, PartialEq)]
pub enum Next {
    /// The new line begins with this.
    Begin(String),
    /// The item is empty: the list ends here.
    Stop,
}
pub fn enter(line: &str) -> Option<Next> {
    let mark = marker(line)?;
    let (indent, rest) = line.split_at(line.len() - line.trim_start().len());
    let mark_text = &line[indent.len()..mark];
    if line[mark..].trim().is_empty() {
        return Some(Next::Stop);
    }
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let next = if digits > 0 {
        let n: u64 = rest[..digits].parse().ok()?;
        format!("{}{}", n + 1, &mark_text[digits..])
    } else {
        mark_text.replacen("[x]", "[ ]", 1).replacen("[X]", "[ ]", 1)
    };
    Some(Next::Begin(format!("{indent}{next}")))
}
/// Where the words of a list's item or a quote begin.
pub fn marker(line: &str) -> Option<usize> {
    let rest = line.trim_start();
    let indent = line.len() - rest.len();
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let mark = match rest.as_bytes().get(digits)? {
        b'-' | b'*' | b'+' | b'>' if digits == 0 => 1,
        b'.' | b')' if (1..10).contains(&digits) => digits + 1,
        _ => return None,
    };
    rest[mark..].starts_with(' ').then_some(())?;
    let mut end = indent + mark + 1;
    let body = &line[end..];
    if ["[ ] ", "[x] ", "[X] "].iter().any(|b| body.starts_with(b)) {
        end += 4;
    }
    Some(end)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn shown(text: &str) -> Vec<(String, Look)> {
        let wide: Vec<u16> = text.encode_utf16().collect();
        let words = |p: &Piece| String::from_utf16(&wide[p.start as usize..p.end as usize]).unwrap();
        markdown(text).iter().map(|p| (words(p), p.look)).collect()
    }
    #[test]
    fn marks_are_quiet_and_words_show_what_they_mean() {
        let plain = Look::default();
        let all = shown("# عنوان 🚀\nsome **bold** and `x` #tag\n- [ ] do\n");
        let find = |s: &str| all.iter().find(|p| p.0 == s).unwrap_or_else(|| panic!("{s:?} in {all:?}")).1;
        assert_eq!(find("#"), Look { level: 1, bold: true, ink: Ink::Faint, ..plain });
        assert_eq!(find(" عنوان 🚀\n"), Look { level: 1, bold: true, ..plain });
        assert_eq!(find("bold"), Look { bold: true, ..plain });
        assert_eq!(find("**"), Look { bold: true, ink: Ink::Faint, ..plain });
        assert_eq!(find("x"), Look { mono: true, ..plain });
        assert_eq!(find("#tag"), Look { ink: Ink::Link, ..plain });
        assert_eq!(find("- "), Look { ink: Ink::Faint, ..plain });
        assert_eq!(find("[ ]"), Look { mono: true, ink: Ink::Link, ..plain });
        let all = shown("```rust\nlet a;\n```\n[a](b) ==c==");
        let find = |s: &str| all.iter().find(|p| p.0 == s).unwrap_or_else(|| panic!("{s:?} in {all:?}")).1;
        assert_eq!(find("let").ink, Ink::Code(Tone::Word));
        assert_eq!(find("a").ink, Ink::Link);
        assert!(find("c").marked);
    }
    #[test]
    fn an_edit_dresses_only_its_own_part() {
        let old = markdown("# One\ntext **bold** more\n\nlast *one*");
        let new = markdown("# One\ntext **bolder** more\n\nlast *one*");
        let part = changed(&old, &new, 2);
        let words: i32 = new[part.clone()].iter().map(|p| p.end - p.start).sum();
        assert_eq!(words, 6, "{part:?}");
        assert!(changed(&new, &new, 0).is_empty());
        let all = changed(&[], &new, 0);
        assert_eq!(all, 0..new.len());
    }
    #[test]
    fn enter_goes_on_with_a_list_and_ends_an_empty_one() {
        let begin = |s: &str| Some(Next::Begin(s.into()));
        assert_eq!(enter("  - [x] milk"), begin("  - [ ] "));
        assert_eq!(enter("9. nine"), begin("10. "));
        assert_eq!(enter("> said"), begin("> "));
        assert_eq!(enter("- "), Some(Next::Stop));
        assert_eq!(enter("-5 degrees"), None);
        assert_eq!(enter("2025 was"), None);
    }
}
