//! Colours for code: one small reader of comments, strings, numbers and known words, with a line
//! of rules for each family of languages. It is wrong now and then, and never slow.
use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tone {
    Comment,
    Text,
    Number,
    /// A word of the language.
    Word,
    /// A type, a tag or a key.
    Name,
}

pub struct Rules {
    /// What starts a comment that ends with its line.
    line: &'static [&'static str],
    block: Option<(&'static str, &'static str)>,
    quotes: &'static str,
    words: &'static str,
    /// Words count in any case, as in SQL.
    loose: bool,
    /// `name:` and `name =` are keys, as in settings files.
    keys: bool,
    tags: bool,
}
const PLAIN: Rules = Rules { line: &[], block: None, quotes: "\"'", words: "", loose: false, keys: false, tags: false };
const C: Rules = Rules {
    line: &["//"],
    block: Some(("/*", "*/")),
    quotes: "\"'`",
    words: "abstract as assert async await auto base bool boolean break byte case catch char class const constexpr continue \
            crate debugger decimal default defer delegate delete do double dyn else enum event explicit export extends extern \
            false final finally fixed float fn for foreach friend from func function get go goto if impl implements import in \
            inline instanceof int interface internal is let lock long loop map match mod module move mut namespace native new \
            nil null nullptr object operator out override package params private protected pub public range readonly ref return \
            sealed select self Self set short signed sizeof static str string struct super switch template this throw throws \
            trait true try type typedef typeof typename u8 u16 u32 u64 i8 i16 i32 i64 f32 f64 usize isize uint undefined union \
            unsafe unsigned use using var virtual void volatile when where while with yield",
    ..PLAIN
};
const SCRIPT: Rules = Rules {
    line: &["#"],
    words: "and alias as assert async await begin break case class continue def del do done echo elif else elsif end ensure \
            esac except exit export extends False false fi finally for from function global if import in is lambda local \
            module next nil None nonlocal not null or param pass print process raise readonly require rescue return self \
            set shift source super switch then True true try unless until when while with yield",
    ..PLAIN
};
const SETTINGS: Rules = Rules { line: &["#", ";"], words: "true false null yes no on off", keys: true, ..PLAIN };
const JSON: Rules = Rules { line: &["//"], block: Some(("/*", "*/")), words: "true false null", keys: true, ..PLAIN };
const QUERY: Rules = Rules {
    line: &["--"],
    block: Some(("/*", "*/")),
    words: "add all alter and as asc begin between by case check column commit constraint create cross database default delete \
            desc distinct drop else end exists foreign from full function group having if in index inner insert into is join \
            key left like limit not null offset on or order outer primary procedure references return right rollback select \
            set table then transaction trigger truncate union unique update values view when where with",
    loose: true,
    ..PLAIN
};
const LUA: Rules = Rules {
    line: &["--"],
    block: Some(("--[[", "]]")),
    words: "and break do else elseif end false for function goto if in local nil not or repeat return then true until while",
    ..PLAIN
};
const STYLE: Rules = Rules { line: &[], block: Some(("/*", "*/")), words: "important media import supports keyframes", keys: true, ..PLAIN };
const MARKUP: Rules = Rules { block: Some(("<!--", "-->")), tags: true, ..PLAIN };
const BATCH: Rules = Rules {
    line: &["::", "rem ", "REM "],
    quotes: "\"",
    words: "call cd copy del do echo else endlocal exist exit for goto if in md move not off on pause rd ren set setlocal shift start",
    loose: true,
    ..PLAIN
};

/// The rules for a language's name or a file's ending.
pub fn rules(name: &str) -> Option<&'static Rules> {
    Some(match name.to_ascii_lowercase().as_str() {
        "rs" | "rust" | "c" | "h" | "cc" | "cpp" | "c++" | "cxx" | "hpp" | "cs" | "csharp" | "c#" | "java" | "js" | "mjs"
        | "cjs" | "javascript" | "jsx" | "ts" | "mts" | "typescript" | "tsx" | "go" | "golang" | "swift" | "kt" | "kts"
        | "kotlin" | "php" | "dart" | "scala" | "groovy" | "gradle" | "wgsl" | "glsl" | "hlsl" | "shader" | "zig" | "proto" => &C,
        "py" | "pyw" | "python" | "rb" | "ruby" | "sh" | "bash" | "zsh" | "fish" | "shell" | "ps1" | "psm1" | "psd1"
        | "powershell" | "pwsh" | "pl" | "perl" | "r" | "jl" | "julia" | "nix" | "cmake" | "make" | "makefile" | "mk"
        | "dockerfile" | "docker" | "ex" | "exs" | "elixir" | "tcl" => &SCRIPT,
        "yaml" | "yml" | "toml" | "ini" | "cfg" | "conf" | "properties" | "env" | "editorconfig" | "gitconfig" | "reg"
        | "inf" | "desktop" => &SETTINGS,
        "json" | "jsonc" | "json5" | "geojson" | "ipynb" | "webmanifest" => &JSON,
        "sql" | "mysql" | "pgsql" | "sqlite" => &QUERY,
        "lua" | "hs" | "haskell" | "elm" => &LUA,
        "css" | "scss" | "less" | "sass" => &STYLE,
        "html" | "htm" | "xml" | "xhtml" | "svg" | "xaml" | "vue" | "svelte" | "astro" | "csproj" | "props" | "targets"
        | "plist" | "rss" | "manifest" => &MARKUP,
        "bat" | "cmd" | "batch" => &BATCH,
        _ => return None,
    })
}

/// What to colour in `text`, in order.
pub fn tones(rules: &Rules, text: &str) -> Vec<(Range<usize>, Tone)> {
    let mut out: Vec<(Range<usize>, Tone)> = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    let mut tag = false;
    while i < bytes.len() {
        let rest = &text[i..];
        let c = bytes[i];
        // The line so far is empty, or this could be inside a word.
        let fresh = i == 0 || bytes[i - 1].is_ascii_whitespace();
        if let Some((open, close)) = rules.block
            && rest.starts_with(open)
        {
            let end = rest[open.len()..].find(close).map_or(rest.len(), |e| e + open.len() + close.len());
            out.push((i..i + end, Tone::Comment));
            i += end;
        } else if rules.line.iter().any(|l| rest.starts_with(l) && (fresh || l.starts_with(['/', '-']))) {
            let end = rest.find('\n').unwrap_or(rest.len());
            out.push((i..i + end, Tone::Comment));
            i += end;
        } else if rules.quotes.contains(c as char) && c < 128 && (!rules.tags || tag) {
            let triple = [c; 3];
            let long = rest.as_bytes().starts_with(&triple);
            let mark = if long { 3 } else { 1 };
            let end = quoted(&rest.as_bytes()[mark..], c, long, c == b'`').map(|e| e + mark);
            match end {
                // One quote with nothing to end it on its line is a sign: 'a in Rust, or don't.
                None => i += 1,
                Some(end) => {
                    let after = rest[end..].trim_start_matches([' ', '\t']);
                    let key = rules.keys && after.starts_with(':');
                    out.push((i..i + end, if key { Tone::Name } else { Tone::Text }));
                    i += end;
                }
            }
        } else if c.is_ascii_digit() {
            let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '_'))).unwrap_or(rest.len());
            let end = rest[..end].trim_end_matches('.').len();
            out.push((i..i + end, Tone::Number));
            i += end;
        } else if rules.tags && c == b'<' {
            tag = true;
            let name = rest[1..].trim_start_matches('/');
            let start = rest.len() - name.len();
            let end = name.find(|c: char| c.is_whitespace() || matches!(c, '>' | '/')).unwrap_or(name.len());
            if end > 0 && name.starts_with(|c: char| c.is_alphabetic() || c == '!' || c == '?') {
                out.push((i + start..i + start + end, Tone::Word));
            }
            i += start + end.max(usize::from(end == 0 && start == 0));
        } else if rules.tags && c == b'>' {
            tag = false;
            i += 1;
        } else if c.is_ascii_alphabetic() || c == b'_' || c >= 128 {
            let part = |c: char| c.is_alphanumeric() || c == '_' || (rules.keys || rules.tags) && matches!(c, '-' | '.');
            let end = rest.find(|c: char| !part(c)).unwrap_or(rest.len()).max(rest.chars().next().map_or(1, char::len_utf8));
            let word = &rest[..end];
            let after = rest[end..].trim_start_matches([' ', '\t']);
            let line_start = text[..i].trim_end_matches([' ', '\t', '-']).ends_with('\n') || text[..i].trim().is_empty();
            let known = !rules.words.is_empty() && rules.words.split_ascii_whitespace().any(|w| if rules.loose { w.eq_ignore_ascii_case(word) } else { w == word });
            let tone = if known {
                Some(Tone::Word)
            } else if rules.keys && line_start && after.starts_with([':', '=']) || tag && after.starts_with('=') {
                Some(Tone::Name)
            } else if !rules.keys && !rules.tags && word.starts_with(char::is_uppercase) && word.contains(char::is_lowercase) {
                Some(Tone::Name)
            } else {
                None
            };
            if let Some(tone) = tone {
                out.push((i..i + end, tone));
            }
            i += end;
        } else {
            i += 1;
        }
    }
    out
}
/// The end of a string after its opening mark, closing mark included.
fn quoted(text: &[u8], mark: u8, long: bool, lines: bool) -> Option<usize> {
    let mut i = 0;
    while i < text.len() {
        match text[i] {
            b'\\' => i += 1,
            b'\n' if !long && !lines => return None,
            c if c == mark && !long => return Some(i + 1),
            c if c == mark && text[i..].starts_with(&[mark; 3]) => return Some(i + 3),
            _ => {}
        }
        i += 1;
    }
    (long || lines).then_some(text.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn code_is_told_apart() {
        let read = |lang: &str, text: &'static str| -> Vec<(&'static str, Tone)> {
            tones(rules(lang).unwrap(), text).into_iter().map(|(r, t)| (&text[r], t)).collect()
        };
        use Tone::*;
        assert_eq!(
            read("rust", "let a: &'a Str = \"x // y\"; // مرحبا\n/* b */ 0x1f"),
            [("let", Word), ("Str", Name), ("\"x // y\"", Text), ("// مرحبا", Comment), ("/* b */", Comment), ("0x1f", Number)]
        );
        assert_eq!(read("json", "{\"a\": \"b\", \"c\": true}"), [("\"a\"", Name), ("\"b\"", Text), ("\"c\"", Name), ("true", Word)]);
        assert_eq!(read("toml", "[a]\nb-c = 1 # no"), [("b-c", Name), ("1", Number), ("# no", Comment)]);
        assert_eq!(read("html", "<a href=\"x\">it's</a>"), [("a", Word), ("href", Name), ("\"x\"", Text), ("a", Word)]);
        assert_eq!(read("py", "x = '''a\nb''' if 1.5"), [("'''a\nb'''", Text), ("if", Word), ("1.5", Number)]);
    }
}
