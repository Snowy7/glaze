use crate::{
    code::{Rules, Tone},
    style::{self, Ink, Look, Piece},
};
use anyhow::Result;
use glaze_ui::{
    Rgba, Theme,
    theme::{contrast, over},
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
};
use windows::{
    Win32::{Foundation::COLORREF, UI::Controls::RichEdit::*},
    core::{BSTR, Interface},
};

/// How a text is dressed.
#[derive(Clone, Copy)]
pub enum Dress {
    Markdown,
    Code(&'static Rules),
}

/// What the dressed text is drawn in: the look's own colours, resolved once per theme.
#[derive(PartialEq, Clone, Copy)]
pub struct Inks {
    pub text: COLORREF,
    pub faint: COLORREF,
    pub quiet: COLORREF,
    pub link: COLORREF,
    pub marker: COLORREF,
    pub code: [COLORREF; 5],
}
impl Inks {
    /// RichEdit draws opaque ink: what shows through on `surface` is worked out here.
    pub fn of(t: &Theme, surface: Rgba) -> Self {
        use Tone::*;
        let label = over(t.color.label, surface);
        let on = |c: Rgba| {
            let mut ink = over(c, surface);
            for _ in 0..8 {
                if contrast(ink, surface) >= 4.6 {
                    break;
                }
                ink = over(label.with_alpha(0.2), ink);
            }
            color(ink)
        };
        Self {
            text: on(t.color.label),
            faint: on(t.color.tertiary),
            quiet: on(t.color.secondary),
            link: on(t.color.accent),
            marker: color(over(style::marker_ink(t), surface)),
            code: [Comment, Text, Number, Word, Name].map(|tone| on(style::ink(tone, t))),
        }
    }
    fn get(&self, ink: Ink) -> COLORREF {
        match ink {
            Ink::Text => self.text,
            Ink::Faint => self.faint,
            Ink::Quiet => self.quiet,
            Ink::Link => self.link,
            Ink::Code(tone) => self.code[tone as usize],
        }
    }
}

/// The letters a page is written in.
#[derive(PartialEq, Clone)]
pub struct Wear {
    pub family: String,
    /// The plain text's size in points, and how much larger the first three headings are.
    pub size: f32,
    pub headings: [f32; 3],
    pub inks: Inks,
}

/// Whether a letter is read from the right.
pub fn foreign(c: char) -> bool {
    matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}')
}
pub fn color(c: Rgba) -> COLORREF {
    let v = |x: f32| (x * 255.).round() as u32;
    COLORREF(v(c.r) | (v(c.g) << 8) | (v(c.b) << 16))
}

/// Keeps one document dressed, touching only what changed.
#[derive(Default)]
pub struct Dresser {
    /// What the text is dressed in now, and how long it was then.
    pieces: RefCell<Vec<Piece>>,
    length: Cell<i32>,
    fonts: RefCell<HashMap<Look, ITextFont>>,
    /// Whether some paragraph is, or was, set right to left.
    turned: Cell<bool>,
}
impl Dresser {
    /// The text looks different from now on: all of it is dressed again.
    pub fn reset(&self) {
        self.fonts.borrow_mut().clear();
        self.pieces.borrow_mut().clear();
        self.length.set(0);
    }
    /// Dresses `text`, which `document` holds, where it changed since the last time. The
    /// selection and what can be undone stay as they are.
    pub fn dress(&self, document: &ITextDocument, dress: Dress, text: &str, wear: &Wear) -> Result<()> {
        let new = match dress {
            _ if text.len() > style::LONGEST => Vec::new(),
            Dress::Markdown => style::markdown(text),
            Dress::Code(rules) => style::code(rules, text),
        };
        let length = new.last().map_or(0, |p| p.end);
        let part = style::changed(&self.pieces.borrow(), &new, length - self.length.get());
        let done = if part.is_empty() {
            Ok(())
        } else {
            // SAFETY: the document belongs to this thread. What is suspended is resumed whatever
            // happens between.
            unsafe {
                let frozen = document.Freeze();
                let kept = document.Undo(tomSuspend.0);
                let done = self.apply(document, dress, &new[part], text, wear);
                if kept.is_ok() {
                    let _ = document.Undo(tomResume.0);
                }
                if frozen.is_ok() {
                    let _ = document.Unfreeze();
                }
                done
            }
        };
        *self.pieces.borrow_mut() = new;
        self.length.set(length);
        done
    }
    fn apply(&self, document: &ITextDocument, dress: Dress, pieces: &[Piece], text: &str, wear: &Wear) -> Result<()> {
        let mut fonts = self.fonts.borrow_mut();
        for p in pieces {
            let font = match fonts.entry(p.look) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => e.insert(font(document, dress, p.look, wear)?),
            };
            // SAFETY: the document belongs to this thread.
            unsafe { document.Range(p.start, p.end)?.SetFont(&*font)? };
        }
        let (from, to) = (pieces[0].start, pieces[pieces.len() - 1].end);
        // Segoe UI Variable has no Arabic or Hebrew letters, and what RichEdit takes instead is
        // smaller than what the rest of Windows does: Segoe UI's own.
        if wear.family.starts_with("Segoe UI Variable") {
            for word in foreign_words(text).filter(|word| word.end > from && word.start < to) {
                // SAFETY: as above.
                unsafe { document.Range(word.start.max(from), word.end.min(to))?.GetFont()?.SetName(&BSTR::from("Segoe UI"))? };
            }
        }
        // Which way each paragraph reads, when some read from the right.
        if matches!(dress, Dress::Markdown) && (self.turned.get() || text.contains(foreign)) {
            self.turned.set(true);
            let mut at = 0;
            for line in text.split('\n') {
                let end = at + line.encode_utf16().count() as i32;
                if end >= from && at <= to {
                    let right = line.chars().find(|c| c.is_alphabetic()).is_some_and(foreign);
                    // SAFETY: as above.
                    unsafe {
                        let para: ITextPara2 = document.Range(at, at)?.GetPara()?.cast()?;
                        para.SetEffects(if right { tomParaEffectRTL.0 } else { 0 }, tomParaEffectRTL.0)?;
                        para.SetAlignment(if right { tomAlignRight.0 } else { tomAlignLeft.0 })?;
                    }
                }
                at = end + 1;
            }
        }
        Ok(())
    }
}
/// The stretches of `text` whose letters are read from the right, in UTF-16 units.
fn foreign_words(text: &str) -> impl Iterator<Item = std::ops::Range<i32>> {
    let mut letters = text.chars().scan(0, |at, c| {
        let start = *at;
        *at += c.len_utf16() as i32;
        Some((start..*at, foreign(c)))
    });
    std::iter::from_fn(move || {
        let (first, _) = letters.by_ref().find(|(_, foreign)| *foreign)?;
        let end = letters.by_ref().take_while(|(_, foreign)| *foreign).last().map_or(first.end, |(last, _)| last.end);
        Some(first.start..end)
    })
}
fn font(document: &ITextDocument, dress: Dress, look: Look, wear: &Wear) -> Result<ITextFont> {
    let on = |on: bool| if on { tomTrue.0 } else { tomFalse.0 };
    let size = match look.level {
        0 if look.mono && matches!(dress, Dress::Markdown) => 0.9,
        level @ 1..=3 => wear.headings[level as usize - 1],
        _ => 1.0,
    };
    let family = if look.mono { "Consolas" } else { &wear.family };
    // SAFETY: the copy belongs to this thread and to no text.
    unsafe {
        let font = document.Range(0, 0)?.GetFont()?.GetDuplicate()?;
        // Only what is set here is given to a text: not the script or language the copy had.
        font.Reset(tomUndefined)?;
        font.SetName(&BSTR::from(family))?;
        font.SetSize(wear.size * size)?;
        font.SetBold(on(look.bold))?;
        font.SetItalic(on(look.italic))?;
        font.SetStrikeThrough(on(look.strike))?;
        font.SetUnderline(tomFalse.0)?;
        font.SetForeColor(wear.inks.get(look.ink).0 as i32)?;
        font.SetBackColor(if look.marked { wear.inks.marker.0 as i32 } else { tomAutoColor.0 })?;
        Ok(font)
    }
}
