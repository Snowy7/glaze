//! A small, forgiving reader for the tags and text of XML and HTML. It never looks anything up:
//! document types, processing instructions and comments are skipped.
use std::borrow::Cow;

#[derive(Debug, PartialEq)]
pub enum Part<'a> {
    /// A tag's name, what it says, and whether it closes itself.
    Open(&'a str, Attributes<'a>, bool),
    Close(&'a str),
    Text(Cow<'a, str>),
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Attributes<'a>(&'a str);
impl<'a> Attributes<'a> {
    pub const NONE: Self = Self("");
    /// The value called `name`, in any case.
    pub fn get(self, name: &str) -> Option<Cow<'a, str>> {
        let mut rest = self.0;
        loop {
            rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '/');
            if rest.is_empty() {
                return None;
            }
            let end = rest.find(|c: char| c.is_whitespace() || c == '=').unwrap_or(rest.len());
            let found = &rest[..end.max(1).min(rest.len())];
            rest = rest[found.len()..].trim_start();
            let mut value = "";
            if let Some(after) = rest.strip_prefix('=') {
                let after = after.trim_start();
                let quoted = after.chars().next().filter(|c| matches!(c, '"' | '\''));
                (value, rest) = match quoted {
                    Some(q) => after[1..].split_once(q).unwrap_or((&after[1..], "")),
                    None => after.split_at(after.find(char::is_whitespace).unwrap_or(after.len())),
                };
            }
            if found.eq_ignore_ascii_case(name) {
                return Some(unescape(value));
            }
        }
    }
}

/// The parts of a document, in order.
pub struct Parts<'a> {
    rest: &'a str,
    /// Inside `<script>` and `<style>` nothing is a tag but their own end.
    raw: Option<&'a str>,
    html: bool,
}
pub fn xml(text: &str) -> Parts<'_> {
    Parts { rest: text, raw: None, html: false }
}
pub fn html(text: &str) -> Parts<'_> {
    Parts { rest: text, raw: None, html: true }
}
impl<'a> Iterator for Parts<'a> {
    type Item = Part<'a>;
    fn next(&mut self) -> Option<Part<'a>> {
        loop {
            if self.rest.is_empty() {
                return None;
            }
            if let Some(name) = self.raw.take() {
                let end = close_of(self.rest, name);
                self.rest = &self.rest[end..];
                continue;
            }
            let at = self.rest.find('<').unwrap_or(self.rest.len());
            if at > 0 {
                let (text, rest) = self.rest.split_at(at);
                self.rest = rest;
                return Some(Part::Text(unescape(text)));
            }
            let tag = &self.rest[1..];
            for (open, close) in [("!--", "-->"), ("![CDATA[", "]]>"), ("!", ">"), ("?", ">")] {
                if let Some(body) = tag.strip_prefix(open) {
                    let (body, rest) = body.split_once(close).unwrap_or((body, ""));
                    self.rest = rest;
                    if open == "![CDATA[" && !body.is_empty() {
                        return Some(Part::Text(body.into()));
                    }
                    break;
                }
            }
            if self.rest.len() < tag.len() {
                continue;
            }
            if !tag.starts_with(|c: char| c == '/' || c.is_alphabetic() || c == '_') {
                // A lone "<" in a web page is just that.
                self.rest = tag;
                return Some(Part::Text("<".into()));
            }
            let end = tag_end(tag);
            let inside = &tag[..end];
            self.rest = tag.get(end + 1..).unwrap_or("");
            if let Some(name) = inside.strip_prefix('/') {
                return Some(Part::Close(name.trim()));
            }
            let split = inside.find(|c: char| c.is_whitespace() || c == '/').unwrap_or(inside.len());
            let name = &inside[..split];
            if self.html && ["script", "style"].iter().any(|raw| name.eq_ignore_ascii_case(raw)) {
                self.raw = Some(name);
            }
            return Some(Part::Open(name, Attributes(&inside[split..]), inside.ends_with('/')));
        }
    }
}

fn tag_end(tag: &str) -> usize {
    let mut quote = None;
    for (i, c) in tag.bytes().enumerate() {
        match (quote, c) {
            (None, b'>') => return i,
            (None, b'"' | b'\'') => quote = Some(c),
            (Some(q), c) if q == c => quote = None,
            _ => {}
        }
    }
    // A quote that never ends: the tag still does.
    tag.find('>').unwrap_or(tag.len())
}
fn close_of(text: &str, name: &str) -> usize {
    let mut from = 0;
    while let Some(at) = text[from..].find("</") {
        let at = from + at;
        if text.get(at + 2..at + 2 + name.len()).is_some_and(|n| n.eq_ignore_ascii_case(name)) {
            return at;
        }
        from = at + 2;
    }
    text.len()
}

/// Without a prefix such as `w:`.
pub fn local(name: &str) -> &str {
    name.rsplit_once(':').map_or(name, |(_, name)| name)
}

fn unescape(text: &str) -> Cow<'_, str> {
    if !text.contains('&') {
        return text.into();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        let end = rest.bytes().take(12).position(|b| b == b';');
        match end.and_then(|end| Some((entity(&rest[..end])?, end))) {
            Some((c, end)) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            None => out.push('&'),
        }
    }
    out.push_str(rest);
    out.into()
}
fn entity(name: &str) -> Option<char> {
    if let Some(number) = name.strip_prefix('#') {
        let code = match number.strip_prefix(['x', 'X']) {
            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
            None => number.parse().ok()?,
        };
        return char::from_u32(code).filter(|c| *c != '\0');
    }
    const NAMES: &[(&str, char)] = &[
        ("amp", '&'), ("lt", '<'), ("gt", '>'), ("quot", '"'), ("apos", '\''), ("nbsp", '\u{a0}'), ("copy", '©'),
        ("reg", '®'), ("trade", '™'), ("hellip", '…'), ("mdash", '—'), ("ndash", '–'), ("lsquo", '‘'), ("rsquo", '’'),
        ("ldquo", '“'), ("rdquo", '”'), ("sbquo", '‚'), ("bdquo", '„'), ("laquo", '«'), ("raquo", '»'), ("bull", '•'),
        ("middot", '·'), ("times", '×'), ("divide", '÷'), ("plusmn", '±'), ("deg", '°'), ("frac12", '½'), ("frac14", '¼'),
        ("frac34", '¾'), ("sup2", '²'), ("sup3", '³'), ("micro", 'µ'), ("para", '¶'), ("sect", '§'), ("euro", '€'),
        ("pound", '£'), ("yen", '¥'), ("cent", '¢'), ("larr", '←'), ("uarr", '↑'), ("rarr", '→'), ("darr", '↓'),
        ("harr", '↔'), ("rArr", '⇒'), ("hArr", '⇔'), ("le", '≤'), ("ge", '≥'), ("ne", '≠'), ("asymp", '≈'), ("infin", '∞'),
        ("minus", '−'), ("sum", '∑'), ("radic", '√'), ("alpha", 'α'), ("beta", 'β'), ("gamma", 'γ'), ("delta", 'δ'),
        ("lambda", 'λ'), ("mu", 'μ'), ("pi", 'π'), ("sigma", 'σ'), ("omega", 'ω'), ("Delta", 'Δ'), ("Omega", 'Ω'),
        ("ensp", '\u{2002}'), ("emsp", '\u{2003}'), ("thinsp", '\u{2009}'), ("shy", '\u{ad}'), ("zwj", '\u{200d}'),
        ("zwnj", '\u{200c}'), ("lrm", '\u{200e}'), ("rlm", '\u{200f}'), ("iexcl", '¡'), ("iquest", '¿'), ("agrave", 'à'),
        ("aacute", 'á'), ("acirc", 'â'), ("atilde", 'ã'), ("auml", 'ä'), ("aring", 'å'), ("aelig", 'æ'), ("ccedil", 'ç'),
        ("egrave", 'è'), ("eacute", 'é'), ("ecirc", 'ê'), ("euml", 'ë'), ("igrave", 'ì'), ("iacute", 'í'), ("icirc", 'î'),
        ("iuml", 'ï'), ("ntilde", 'ñ'), ("ograve", 'ò'), ("oacute", 'ó'), ("ocirc", 'ô'), ("otilde", 'õ'), ("ouml", 'ö'),
        ("oslash", 'ø'), ("ugrave", 'ù'), ("uacute", 'ú'), ("ucirc", 'û'), ("uuml", 'ü'), ("szlig", 'ß'), ("Auml", 'Ä'),
        ("Ouml", 'Ö'), ("Uuml", 'Ü'), ("Eacute", 'É'), ("Agrave", 'À'), ("Ccedil", 'Ç'), ("dagger", '†'), ("check", '✓'),
    ];
    NAMES.iter().find(|(n, _)| *n == name).map(|(_, c)| *c)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn broken_markup_is_read_as_far_as_it_makes_sense() {
        let parts: Vec<_> = html("a < b &amp; c<P class=x title='1>0'>&#x645;<br/><script>if(a<b)</script><!-- no --></p").collect();
        let Part::Open("P", attributes, false) = parts[3] else { panic!("{parts:?}") };
        assert_eq!(attributes.get("TITLE").as_deref(), Some("1>0"));
        assert_eq!(attributes.get("class").as_deref(), Some("x"));
        assert!(attributes.get("href").is_none());
        assert_eq!(parts[4], Part::Text("م".into()));
        assert!(matches!(parts[5], Part::Open("br", _, true)));
        assert!(matches!(parts[6], Part::Open("script", ..)) && parts[7] == Part::Close("script"));
        assert_eq!(parts[8], Part::Close("p"));
        let xml: Vec<_> = xml("<?xml version='1.0'?><!DOCTYPE x><a><![CDATA[1 < 2]]></a>").collect();
        assert_eq!(xml[1], Part::Text("1 < 2".into()));
    }
}
