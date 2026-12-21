//! Defensive Valve Data Format (text KeyValues / VDF / ACF) parser.
//!
//! Handles quoted and unquoted tokens, backslash escapes, `//` line comments, nested `{ ... }`
//! blocks, optional `[condition]` suffixes, UTF-8 BOM, and strict depth/size bounds. Also offers
//! a streaming extractor for `localconfig.vdf` so unrelated sections (tokens, sessions, friends)
//! are never retained in memory.

use anyhow::{Result, bail, ensure};

const MAX_DEPTH: usize = 64;
const MAX_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Node {
    Value(String),
    Section(Vec<(String, Node)>),
}

impl Node {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Value(s) => Some(s.as_str()),
            Self::Section(_) => None,
        }
    }

    pub fn as_u64(&self) -> Option<u64> {
        self.as_str()?.trim().parse().ok()
    }

    pub fn as_u32(&self) -> Option<u32> {
        self.as_str()?.trim().parse().ok()
    }

    pub fn as_section(&self) -> Option<&[(String, Node)]> {
        match self {
            Self::Section(entries) => Some(entries.as_slice()),
            Self::Value(_) => None,
        }
    }

    /// Case-insensitive child lookup on a section node.
    pub fn get(&self, key: &str) -> Option<&Node> {
        self.as_section()?
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v)
    }

    /// Walks a sequence of case-insensitive keys through nested sections.
    pub fn path(&self, keys: &[&str]) -> Option<&Node> {
        let mut cur = self;
        for key in keys {
            cur = cur.get(key)?;
        }
        Some(cur)
    }
}

/// Parses a complete text VDF document into a root `Node::Section`.
pub fn parse(input: &str) -> Result<Node> {
    ensure!(input.len() <= MAX_BYTES, "VDF exceeds 16 MiB limit");
    let text = input.strip_prefix('\u{FEFF}').unwrap_or(input);
    let mut lex = Lexer::new(text);
    let entries = parse_entries(&mut lex, false, 0)?;
    Ok(Node::Section(entries))
}

fn parse_entries(lex: &mut Lexer<'_>, expect_close: bool, depth: usize) -> Result<Vec<(String, Node)>> {
    ensure!(depth <= MAX_DEPTH, "VDF nesting exceeds maximum depth");
    let mut out = Vec::new();
    while let Some(tok) = lex.next_token()? {
        match tok {
            Token::CloseBrace => {
                ensure!(expect_close, "unexpected '}}' at top level");
                return Ok(out);
            }
            Token::OpenBrace => bail!("unexpected '{{' without a key"),
            Token::Text(key) => {
                // Ignore any optional `[condition]` tag attached to a key.
                lex.skip_condition();
                let Some(next) = lex.next_token()? else {
                    bail!("truncated VDF: missing value for key {key:?}");
                };
                match next {
                    Token::OpenBrace => {
                        let children = parse_entries(lex, true, depth + 1)?;
                        out.push((key, Node::Section(children)));
                    }
                    Token::Text(value) => {
                        lex.skip_condition();
                        out.push((key, Node::Value(value)));
                    }
                    Token::CloseBrace => bail!("truncated VDF: unexpected '}}' after key {key:?}"),
                }
            }
        }
    }
    ensure!(!expect_close, "truncated VDF: missing closing '}}'");
    Ok(out)
}

/// Per-app local playtime and last-played timestamps from `userdata/<id>/config/localconfig.vdf`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AppPlayInfo {
    pub last_played: u64,
    pub playtime_minutes: u64,
}

/// Extracts only `UserLocalConfigStore -> Software -> Valve -> Steam -> apps -> <appid> ->
/// { LastPlayed, Playtime }` from a `localconfig.vdf` without retaining any other sections
/// (such as friends, tokens, or session data) in memory.
pub fn parse_localconfig_apps(input: &str) -> Result<Vec<(String, AppPlayInfo)>> {
    ensure!(input.len() <= MAX_BYTES, "localconfig.vdf exceeds 16 MiB limit");
    let text = input.strip_prefix('\u{FEFF}').unwrap_or(input);
    let mut lex = Lexer::new(text);
    let mut apps = Vec::new();
    const TARGET: [&str; 5] = ["UserLocalConfigStore", "Software", "Valve", "Steam", "apps"];
    walk_to_apps(&mut lex, &TARGET, 0, &mut apps)?;
    Ok(apps)
}

fn walk_to_apps(
    lex: &mut Lexer<'_>,
    target: &[&str],
    depth: usize,
    out: &mut Vec<(String, AppPlayInfo)>,
) -> Result<()> {
    ensure!(depth <= MAX_DEPTH, "VDF nesting exceeds maximum depth");
    let expect_close = depth > 0;
    while let Some(tok) = lex.next_token()? {
        match tok {
            Token::CloseBrace => {
                ensure!(expect_close, "unexpected '}}' at top level");
                return Ok(());
            }
            Token::OpenBrace => bail!("unexpected '{{' without a key"),
            Token::Text(key) => {
                lex.skip_condition();
                let Some(next) = lex.next_token()? else {
                    bail!("truncated VDF: missing value for key {key:?}");
                };
                match next {
                    Token::OpenBrace => {
                        if let Some((&want, rest)) = target.split_first()
                            && key.eq_ignore_ascii_case(want)
                        {
                            if rest.is_empty() {
                                read_apps_block(lex, depth + 1, out)?;
                            } else {
                                walk_to_apps(lex, rest, depth + 1, out)?;
                            }
                        } else {
                            skip_block(lex, depth + 1)?;
                        }
                    }
                    Token::Text(_) => {
                        lex.skip_condition();
                    }
                    Token::CloseBrace => bail!("truncated VDF: unexpected '}}' after key {key:?}"),
                }
            }
        }
    }
    ensure!(!expect_close, "truncated VDF: missing closing '}}'");
    Ok(())
}

fn read_apps_block(
    lex: &mut Lexer<'_>,
    depth: usize,
    out: &mut Vec<(String, AppPlayInfo)>,
) -> Result<()> {
    ensure!(depth <= MAX_DEPTH, "VDF nesting exceeds maximum depth");
    while let Some(tok) = lex.next_token()? {
        match tok {
            Token::CloseBrace => return Ok(()),
            Token::OpenBrace => bail!("unexpected '{{' inside apps section"),
            Token::Text(appid) => {
                lex.skip_condition();
                let Some(next) = lex.next_token()? else {
                    bail!("truncated VDF inside apps section");
                };
                match next {
                    Token::OpenBrace => {
                        let info = read_single_app(lex, depth + 1)?;
                        if !appid.is_empty() && appid.bytes().all(|b| b.is_ascii_digit())
                            && (info.last_played > 0 || info.playtime_minutes > 0)
                        {
                            out.push((appid, info));
                        }
                    }
                    Token::Text(_) => lex.skip_condition(),
                    Token::CloseBrace => bail!("truncated VDF after app key"),
                }
            }
        }
    }
    bail!("truncated VDF: unclosed apps section")
}

fn read_single_app(lex: &mut Lexer<'_>, depth: usize) -> Result<AppPlayInfo> {
    ensure!(depth <= MAX_DEPTH, "VDF nesting exceeds maximum depth");
    let mut info = AppPlayInfo::default();
    while let Some(tok) = lex.next_token()? {
        match tok {
            Token::CloseBrace => return Ok(info),
            Token::OpenBrace => bail!("unexpected '{{' inside app entry"),
            Token::Text(key) => {
                lex.skip_condition();
                let Some(next) = lex.next_token()? else {
                    bail!("truncated VDF inside app entry");
                };
                match next {
                    Token::OpenBrace => skip_block(lex, depth + 1)?,
                    Token::Text(val) => {
                        lex.skip_condition();
                        if key.eq_ignore_ascii_case("LastPlayed") {
                            if let Ok(v) = val.trim().parse::<u64>() {
                                info.last_played = v;
                            }
                        } else if key.eq_ignore_ascii_case("Playtime")
                            && let Ok(v) = val.trim().parse::<u64>()
                        {
                            info.playtime_minutes = v;
                        }
                    }
                    Token::CloseBrace => bail!("truncated VDF after app field"),
                }
            }
        }
    }
    bail!("truncated VDF: unclosed app entry")
}

fn skip_block(lex: &mut Lexer<'_>, start_depth: usize) -> Result<()> {
    let mut depth = start_depth;
    let mut level = 1usize;
    while level > 0 {
        ensure!(depth <= MAX_DEPTH, "VDF nesting exceeds maximum depth");
        match lex.next_token()? {
            Some(Token::OpenBrace) => {
                level += 1;
                depth += 1;
            }
            Some(Token::CloseBrace) => {
                level -= 1;
                depth -= 1;
            }
            Some(Token::Text(_)) => {
                lex.skip_condition();
            }
            None => bail!("truncated VDF: unclosed '{{' block"),
        }
    }
    Ok(())
}

enum Token {
    OpenBrace,
    CloseBrace,
    Text(String),
}

struct Lexer<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Lexer<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            bytes: text.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws_and_comments(&mut self) {
        loop {
            while self
                .bytes
                .get(self.pos)
                .is_some_and(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
            {
                self.pos += 1;
            }
            if self.bytes.get(self.pos..self.pos + 2) == Some(b"//") {
                self.pos += 2;
                while self
                    .bytes
                    .get(self.pos)
                    .is_some_and(|&b| b != b'\n')
                {
                    self.pos += 1;
                }
                continue;
            }
            break;
        }
    }

    /// Skips an optional Valve platform conditional like `[$WIN32]` or `[!$OSX]`.
    fn skip_condition(&mut self) {
        let saved = self.pos;
        while self
            .bytes
            .get(self.pos)
            .is_some_and(|b| matches!(b, b' ' | b'\t'))
        {
            self.pos += 1;
        }
        if self.bytes.get(self.pos) == Some(&b'[') {
            self.pos += 1;
            while let Some(&b) = self.bytes.get(self.pos) {
                self.pos += 1;
                if b == b']' {
                    return;
                }
                if b == b'\n' {
                    break;
                }
            }
        }
        self.pos = saved;
    }

    fn next_token(&mut self) -> Result<Option<Token>> {
        self.skip_ws_and_comments();
        let Some(&b) = self.bytes.get(self.pos) else {
            return Ok(None);
        };
        match b {
            b'{' => {
                self.pos += 1;
                Ok(Some(Token::OpenBrace))
            }
            b'}' => {
                self.pos += 1;
                Ok(Some(Token::CloseBrace))
            }
            b'"' => self.read_quoted().map(|s| Some(Token::Text(s))),
            _ => Ok(Some(Token::Text(self.read_unquoted()))),
        }
    }

    fn read_quoted(&mut self) -> Result<String> {
        self.pos += 1; // opening quote
        let mut out = String::new();
        let mut start = self.pos;
        while let Some(&b) = self.bytes.get(self.pos) {
            match b {
                b'"' => {
                    out.push_str(std::str::from_utf8(&self.bytes[start..self.pos])?);
                    self.pos += 1;
                    return Ok(out);
                }
                b'\\' => {
                    out.push_str(std::str::from_utf8(&self.bytes[start..self.pos])?);
                    self.pos += 1;
                    let Some(&escaped) = self.bytes.get(self.pos) else {
                        bail!("truncated VDF: dangling backslash in string");
                    };
                    self.pos += 1;
                    match escaped {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        other => {
                            // Some manifests leave bare backslashes before non-escape letters.
                            out.push('\\');
                            out.push(other as char);
                        }
                    }
                    start = self.pos;
                }
                _ => self.pos += 1,
            }
        }
        bail!("truncated VDF: unterminated quoted string")
    }

    fn read_unquoted(&mut self) -> String {
        let start = self.pos;
        while let Some(&b) = self.bytes.get(self.pos) {
            if matches!(b, b' ' | b'\t' | b'\r' | b'\n' | b'{' | b'}' | b'"') {
                break;
            }
            self.pos += 1;
        }
        String::from_utf8_lossy(&self.bytes[start..self.pos]).into_owned()
    }
}
