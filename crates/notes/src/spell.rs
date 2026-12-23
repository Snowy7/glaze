//! Spelling, by the checker and the dictionaries that Windows has for the person's languages.
//! Nothing leaves the PC, and words added here are known to every app that asks Windows.
use crate::{app::Message, pdf};
use anyhow::{Context, Result};
use glaze_app::{Handle, Pool};
use std::{cell::RefCell, collections::HashMap, ops::Range, sync::Arc};
use windows::{
    System::UserProfile::GlobalizationPreferences,
    Win32::{
        Globalization::{ISpellChecker, ISpellCheckerFactory, SpellCheckerFactory},
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree},
    },
    core::{HSTRING, PWSTR},
};

/// Longer texts are logs and data, not something somebody writes.
pub const LONGEST: usize = 400_000;
/// Better words offered for one.
const OFFERS: usize = 4;

pub enum Job {
    Check {
        tab: u64,
        version: u64,
        text: Arc<String>,
        /// What of it is being edited.
        part: Range<usize>,
        /// A word to accept first: for good, or while Notes is open.
        keep: Option<(String, bool)>,
    },
    /// Asks for better words, for a menu at a place.
    Offer(Fix, (i32, i32)),
}
/// A word that seems wrong, where it is in the editor, and what it may be instead.
#[derive(Clone, Default, PartialEq)]
pub struct Fix {
    pub place: Range<i32>,
    pub word: String,
    pub offers: Vec<String>,
}

/// The thread that checks. It starts with the first text to check.
pub fn pool(handle: &Handle<Message>) -> Pool<Job> {
    thread_local!(static SPELLER: RefCell<Option<Speller>> = const { RefCell::new(None) });
    Pool::new(handle, "note-spelling", 1, |job, h| {
        SPELLER.with_borrow_mut(|speller| {
            let speller = speller.get_or_insert_with(|| {
                Speller::new().unwrap_or_else(|error| {
                    log::warn!("spelling is not checked: {error:#}");
                    Speller::default()
                })
            });
            match job {
                Job::Check { tab, version, text, part, keep } => {
                    if let Some((word, always)) = keep {
                        speller.keep(word, always);
                    }
                    h.send(Message::Spelled(tab, version, speller.wrong(text.get(part).unwrap_or_default())));
                }
                Job::Offer(mut fix, at) => {
                    fix.offers = speller.offers(&fix.word).unwrap_or_default();
                    h.send(Message::Offers(fix, at));
                }
            }
        });
    })
}

/// The scripts told apart: a word is checked by the languages that are written in its own.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Script {
    Latin,
    Greek,
    Cyrillic,
    Hebrew,
    Arabic,
}
impl Script {
    fn of(c: char) -> Option<Self> {
        Some(match c {
            'a'..='z' | 'A'..='Z' | '\u{c0}'..='\u{24f}' | '\u{1e00}'..='\u{1eff}' => Self::Latin,
            '\u{370}'..='\u{3ff}' | '\u{1f00}'..='\u{1fff}' => Self::Greek,
            '\u{400}'..='\u{52f}' => Self::Cyrillic,
            '\u{590}'..='\u{5ff}' => Self::Hebrew,
            '\u{600}'..='\u{6ff}' | '\u{750}'..='\u{77f}' => Self::Arabic,
            _ => return None,
        })
    }
    fn of_language(tag: &str) -> Self {
        match tag.split('-').next().unwrap_or_default() {
            "el" => Self::Greek,
            "ru" | "uk" | "bg" | "be" | "mk" | "kk" => Self::Cyrillic,
            "sr" if !tag.contains("Latn") => Self::Cyrillic,
            "he" => Self::Hebrew,
            "ar" | "fa" | "ur" | "ps" | "ug" => Self::Arabic,
            _ => Self::Latin,
        }
    }
}

#[derive(Default)]
struct Speller {
    checkers: Vec<(Script, ISpellChecker)>,
    /// Whether words are right, as far as they were asked about.
    known: HashMap<String, bool>,
}
impl Speller {
    fn new() -> Result<Self> {
        pdf::start();
        // SAFETY: documented calls on this thread's own objects.
        unsafe {
            let factory: ISpellCheckerFactory = CoCreateInstance(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER)?;
            let mut checkers = Vec::new();
            for language in GlobalizationPreferences::Languages()? {
                if factory.IsSupported(&language)?.as_bool() {
                    checkers.push((Script::of_language(&language.to_string()), factory.CreateSpellChecker(&language)?));
                }
            }
            Ok(Self { checkers, ..Self::default() })
        }
    }
    /// The places of words that no language knows, as the editor counts.
    fn wrong(&mut self, text: &str) -> Vec<Range<i32>> {
        let words = words(text);
        for script in [Script::Latin, Script::Greek, Script::Cyrillic, Script::Hebrew, Script::Arabic] {
            let new = |w: &&(Range<i32>, &str, Script)| w.2 == script && !self.known.contains_key(w.1);
            let mut open: Vec<&str> = words.iter().filter(new).map(|w| w.1).collect();
            open.sort_unstable();
            open.dedup();
            let asked = open.clone();
            for (_, checker) in self.checkers.iter().filter(|c| c.0 == script) {
                open = mistakes(checker, &open).unwrap_or_default();
            }
            let checked = self.checkers.iter().any(|c| c.0 == script);
            for word in asked {
                self.known.insert(word.into(), !checked || open.binary_search(&word).is_err());
            }
        }
        words.into_iter().filter(|w| self.known.get(w.1) == Some(&false)).map(|w| w.0).collect()
    }
    fn checker(&self, word: &str) -> Option<&ISpellChecker> {
        let script = word.chars().find_map(Script::of)?;
        self.checkers.iter().find(|c| c.0 == script).map(|c| &c.1)
    }
    fn offers(&self, word: &str) -> Result<Vec<String>> {
        let checker = self.checker(word).context("no language for it")?;
        // SAFETY: each word handed over is ours to free.
        unsafe {
            let all = checker.Suggest(&HSTRING::from(word))?;
            let mut out = Vec::new();
            while out.len() < OFFERS {
                let mut next = [PWSTR::null()];
                if all.Next(&mut next, None).is_err() || next[0].is_null() {
                    break;
                }
                out.push(next[0].to_string().unwrap_or_default());
                CoTaskMemFree(Some(next[0].0.cast()));
            }
            Ok(out)
        }
    }
    fn keep(&mut self, word: String, always: bool) {
        // SAFETY: a documented call on this thread's checker.
        if always
            && let Some(checker) = self.checker(&word)
            && let Err(error) = unsafe { checker.Add(&HSTRING::from(&*word)) }
        {
            log::warn!("adding a word: {error}");
        }
        self.known.insert(word, true);
    }
}
/// The words among these, in their order, that a language doesn't know. Asked in one go: the
/// checker lives in another process.
fn mistakes<'a>(checker: &ISpellChecker, words: &[&'a str]) -> Result<Vec<&'a str>> {
    if words.is_empty() {
        return Ok(Vec::new());
    }
    let mut starts = Vec::with_capacity(words.len());
    let mut at = 0;
    for word in words {
        starts.push(at);
        at += word.encode_utf16().count() as u32 + 1;
    }
    let mut out: Vec<&str> = Vec::new();
    // SAFETY: documented calls; what they hand over is counted.
    unsafe {
        let errors = checker.Check(&HSTRING::from(words.join("\n")))?;
        loop {
            let mut error = None;
            let _ = errors.Next(&mut error);
            let Some(error) = error else { break };
            let word = words[starts.partition_point(|s| *s <= error.StartIndex().unwrap_or(0)).saturating_sub(1)];
            if out.last() != Some(&word) {
                out.push(word);
            }
        }
    }
    Ok(out)
}

/// The words of a text to check, with their places counted in UTF-16. Left out is what only looks
/// like words: addresses, paths, tags, code, names with signs, digits or capitals inside.
fn words(text: &str) -> Vec<(Range<i32>, &str, Script)> {
    let mut out = Vec::new();
    let (mut at, mut fenced) = (0i32, false);
    for line in text.split_inclusive('\n') {
        let long = line.encode_utf16().count() as i32;
        let fence = line.trim_start().starts_with("```");
        if fence {
            fenced = !fenced;
        }
        if fence || fenced {
            at += long;
            continue;
        }
        let mut code = false;
        let mut place = at;
        for piece in line.split_inclusive(char::is_whitespace) {
            let ticks = piece.matches('`').count() % 2 == 1;
            let odd = piece.contains(['@', '\\', '/', '_', '`', '<', '=', '|']) || piece.contains(|c: char| c.is_ascii_digit());
            let tag = piece.starts_with('#') && piece[1..].starts_with(char::is_alphanumeric);
            if !code && !odd && !tag && !piece.contains("[[") && !piece.contains("]]") {
                split(piece, place, &mut out);
            }
            code ^= ticks;
            place += piece.encode_utf16().count() as i32;
        }
        at += long;
    }
    out
}
fn split<'a>(piece: &'a str, at: i32, out: &mut Vec<(Range<i32>, &'a str, Script)>) {
    let inside = |c: char| c.is_alphabetic() || matches!(c, '\u{300}'..='\u{36f}' | '\u{64b}'..='\u{652}');
    let mut rest = 0;
    while let Some(from) = piece[rest..].find(inside).map(|i| rest + i) {
        let mut to = from;
        let mut letters = piece[from..].chars().peekable();
        while let Some(c) = letters.next() {
            // An apostrophe between letters is a part of the word.
            if !inside(c) && !(matches!(c, '\'' | '’') && letters.peek().is_some_and(|c| inside(*c))) {
                break;
            }
            to += c.len_utf8();
        }
        let word = &piece[from..to];
        let mut chars = word.chars();
        let script = chars.next().and_then(Script::of);
        let calm = chars.clone().count() > 0 && !chars.any(char::is_uppercase);
        if let Some(script) = script.filter(|s| calm && word.chars().all(|c| Script::of(c).is_none_or(|o| o == *s))) {
            let start = at + piece[..from].encode_utf16().count() as i32;
            out.push((start..start + word.encode_utf16().count() as i32, word, script));
        }
        rest = to;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_words_somebody_wrote_are_checked() {
        let text = "# Trip😀 don’t\nSee `cargo tst` at https://x.yz, #tagg [[Nte]] iPhone NASA v2 كتاب\n```\ncoode\n```\nend.";
        let found: Vec<_> = words(text).into_iter().map(|w| w.1).collect();
        assert_eq!(found, ["Trip", "don’t", "See", "at", "كتاب", "end"]);
        let wide: Vec<u16> = text.encode_utf16().collect();
        for (place, word, _) in words(text) {
            assert_eq!(String::from_utf16_lossy(&wide[place.start as usize..place.end as usize]), word);
        }
    }
    /// With the languages this PC has. English is the one it can be sure of.
    #[test]
    fn windows_knows_the_mistakes() -> Result<()> {
        let mut speller = Speller::new()?;
        if speller.checker("word").is_some() {
            let text = "A beautifull day with recieve and a friend";
            assert_eq!(speller.wrong(text).into_iter().map(|r| &text[r.start as usize..r.end as usize]).collect::<Vec<_>>(), ["beautifull", "recieve"]);
            assert!(speller.offers("recieve")?.contains(&"receive".into()));
            speller.keep("beautifull".into(), false);
            assert_eq!(speller.wrong(text).len(), 1);
        }
        Ok(())
    }
}
