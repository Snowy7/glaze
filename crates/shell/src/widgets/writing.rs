//! The note while it is written: a RichEdit the widget draws where the words were, dressed as
//! Notes' own page is (`glaze_writing`). Lists go on by themselves and boxes tick, and only plain
//! text goes in and comes out.
use crate::flyouts::launcher::actions;
use anyhow::{Context, Result};
use glaze_ui::{TextField, TextStyle, text_field::FieldInput};
use glaze_writing::{Dress, Dresser, Page, Wear};
use std::cell::{Cell, RefCell};
use windows::Win32::{
    Foundation::POINT,
    UI::Controls::RichEdit::{
        BIDIOPTIONS, BOE_UNICODEBIDI, BOM_UNICODEBIDI, EM_SETBIDIOPTIONS, EM_SETSCROLLPOS, ITextDocument, ITextPara,
        tomLineSpaceExactly, tomResume, tomSuspend,
    },
};

struct Sheet<'a>(&'a TextField);
impl Page for Sheet<'_> {
    fn send(&self, msg: u32, w: usize, l: isize) -> isize {
        // SAFETY: `Page` passes what each message asks for, and keeps it through the call.
        unsafe { self.0.message(msg, w, l) }
    }
}

/// The letters of the note and the room between its lines, as the widget draws it.
#[derive(Clone, PartialEq)]
pub struct Look {
    pub wear: Wear,
    /// The height of a line, plain and of the first three headings, in points.
    pub lines: [f32; 4],
    /// After each paragraph, in points.
    pub gap: f32,
}

pub struct Writing {
    /// Before `field`: the document may not outlive it ([`TextField::document`]).
    document: ITextDocument,
    field: TextField,
    dresser: Dresser,
    look: RefCell<Option<Look>>,
    /// The heading level of each line, as they were spaced last.
    levels: RefCell<Vec<usize>>,
    /// Where the caret goes, in bytes, and how far the note was scrolled, until it is first laid out.
    start: Cell<Option<(usize, f32)>>,
}
impl Writing {
    /// Makes `field` a page to write `text` in, with the caret at `caret` and `scroll` pixels down.
    pub fn begin(field: &TextField, text: &str, caret: usize, scroll: f32) -> Result<Self> {
        field.make_rich();
        let document = field.document().context("RichEdit has no document")?;
        // Signs beside Arabic or Hebrew words go where Unicode puts them, as in Notes.
        let bidi = BIDIOPTIONS {
            cbSize: size_of::<BIDIOPTIONS>() as u32,
            wMask: BOM_UNICODEBIDI as u16,
            wEffects: BOE_UNICODEBIDI as u16,
        };
        Sheet(field).send(EM_SETBIDIOPTIONS, 0, &raw const bidi as isize);
        field.set_text(text)?;
        field.set_filter(|field, input| match input {
            FieldInput::Key(key, mods) => pressed(&Sheet(field), key, mods),
            FieldInput::Press(x, y, mods) => !mods.shift && Sheet(field).tick(POINT { x, y }),
        });
        Ok(Self {
            field: field.clone(),
            document,
            dresser: Dresser::default(),
            look: RefCell::default(),
            levels: RefCell::default(),
            start: Cell::new(Some((caret, scroll))),
        })
    }
    /// Takes the look the note is drawn in, once the field has its place.
    pub fn wear(&self, look: Look) {
        if self.look.borrow().as_ref() != Some(&look) {
            let plain = TextStyle::new(look.wear.family.as_str(), look.wear.size / 0.75);
            let ink = look.wear.inks.text.0;
            let part = |shift: u32| (ink >> shift & 255) as f32 / 255.0;
            self.field.set_style(&plain, glaze_ui::Rgba::new(part(0), part(8), part(16), 1.0));
            self.dresser.reset();
            self.levels.borrow_mut().clear();
            *self.look.borrow_mut() = Some(look);
            self.dress();
        }
        if let Some((caret, scroll)) = self.start.take() {
            let sheet = Sheet(&self.field);
            let at = POINT { x: 0, y: scroll as i32 };
            sheet.send(EM_SETSCROLLPOS, 0, &raw const at as isize);
            let text = self.field.text().unwrap_or_default();
            let caret = text.get(..caret).unwrap_or(&text).encode_utf16().count() as i32;
            sheet.select(caret, caret);
        }
    }
    /// Gives each line its height, which a heading and what is typed after deleting everything
    /// don't have by themselves.
    fn space(&self, look: &Look, text: &str) -> windows::core::Result<()> {
        let levels: Vec<usize> = text.split('\n').map(heading).collect();
        let off = |a: f32, b: f32| (a - b).abs() > 0.05;
        // SAFETY: the document belongs to this thread's field; what is suspended is resumed.
        unsafe {
            let bare = |at: i32, level: usize| -> windows::core::Result<Option<ITextPara>> {
                let para = self.document.Range(at, at)?.GetPara()?;
                let right = para.GetLineSpacingRule()? == tomLineSpaceExactly.0
                    && !off(para.GetLineSpacing()?, look.lines[level])
                    && !off(para.GetSpaceAfter()?, look.gap);
                Ok((!right).then_some(para))
            };
            if *self.levels.borrow() == levels && bare(0, levels[0])?.is_none() {
                return Ok(());
            }
            let kept = self.document.Undo(tomSuspend.0);
            let mut at = 0;
            let spaced = text.split('\n').zip(&levels).try_for_each(|(line, &level)| {
                if let Some(para) = bare(at, level)? {
                    para.SetLineSpacing(tomLineSpaceExactly.0, look.lines[level])?;
                    para.SetSpaceAfter(look.gap)?;
                }
                at += line.encode_utf16().count() as i32 + 1;
                Ok(())
            });
            if kept.is_ok() {
                let _ = self.document.Undo(tomResume.0);
            }
            *self.levels.borrow_mut() = levels;
            spaced
        }
    }
    /// The text changed: what changed is dressed.
    pub fn dress(&self) {
        let look = self.look.borrow();
        let (Some(look), Ok(text)) = (look.as_ref(), self.field.text()) else { return };
        if let Err(error) = self.space(look, &text) {
            log::warn!("spacing a note's lines: {error}");
        }
        if let Err(error) = self.dresser.dress(&self.document, Dress::Markdown, &text, &look.wear) {
            log::warn!("dressing a note: {error:#}");
        }
    }
}

/// The level of the heading a line is: 1 to 3, or 0.
pub fn heading(line: &str) -> usize {
    let level = line.bytes().take_while(|b| *b == b'#').count();
    if (1..=3).contains(&level) && line.as_bytes().get(level) == Some(&b' ') { level } else { 0 }
}

/// Whether a key means something here that RichEdit would do otherwise.
fn pressed(sheet: &Sheet, key: u16, mods: glaze_ui::el::Modifiers) -> bool {
    if mods.ctrl && !mods.alt {
        match key {
            // Ctrl itself and Shift; moving, erasing, choosing all, undoing.
            16 | 17 | 8 | 27 | 33..=40 | 46 | 65 | 89 | 90 => return false,
            66 => sheet.mark("**"),
            73 => sheet.mark("*"),
            45 | 67 => edit(sheet.0, Edit::Copy),
            86 => edit(sheet.0, Edit::Paste),
            88 => edit(sheet.0, Edit::Cut),
            // The rest of RichEdit's own formatting: a note has none.
            _ => {}
        }
        return true;
    }
    match key {
        45 if mods.shift => edit(sheet.0, Edit::Paste),
        46 if mods.shift => edit(sheet.0, Edit::Cut),
        _ => return sheet.typed(key, mods, true),
    }
    true
}

/// What a menu over a text offers.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Edit {
    Cut,
    Copy,
    Paste,
    All,
}
/// Text goes out and comes in without its looks.
pub fn edit(field: &TextField, what: Edit) {
    let sheet = Sheet(field);
    match what {
        Edit::Cut | Edit::Copy => {
            let text = sheet.selected();
            if !text.is_empty() && actions::copy(&text.replace('\n', "\r\n")) && what == Edit::Cut {
                sheet.replace("");
            }
        }
        Edit::Paste => {
            if let Some(text) = actions::copied() {
                let text = text.replace("\r\n", "\n").replace('\r', "\n");
                // One line stays one line.
                sheet.replace(&if field.multiline() { text } else { text.trim().replace('\n', " ") });
            }
        }
        Edit::All => field.select_all(),
    }
}
/// Whether some of the text is chosen.
pub fn chosen(field: &TextField) -> bool {
    let range = Sheet(field).selection();
    range.cpMin < range.cpMax
}
/// Puts the caret after `at` bytes of the field's text.
pub fn put_caret(field: &TextField, at: usize) {
    let text = field.text().unwrap_or_default();
    let at = text.get(..at).unwrap_or(&text).encode_utf16().count() as i32;
    Sheet(field).select(at, at);
}

#[cfg(test)]
mod tests {
    use super::*;
    use glaze_ui::{Kind, Rect, Rgba, Role, Surface, theme};
    use glaze_writing::Inks;
    use windows::Win32::UI::WindowsAndMessaging::{WM_CHAR, WM_KEYDOWN, WM_UNDO};

    fn look() -> Look {
        let theme = theme::Theme::new(theme::Style::Liquid, theme::Scheme::Dark, theme::SYSTEM_BLUE);
        let inks = Inks::of(&theme, theme.color.surface.with_alpha(1.0));
        let wear = Wear { family: "Segoe UI Variable Text".into(), size: 9.75, headings: [1.35, 1.15, 1.0], inks };
        Look { wear, lines: [12.75, 17.25, 14.25, 12.75], gap: 2.0 }
    }

    #[test]
    fn a_long_note_follows_its_caret_and_keeps_its_spacing_when_emptied() {
        let surface = Surface::new(Kind::Popup { activate: false }, "Note test", Role::TextInput).unwrap();
        let rect = Rect::new(0.0, 0.0, 200.0, 120.0);
        let field = TextField::new(surface.hwnd(), rect, true, 13.0, Rgba::HIT).unwrap();
        let writing = Writing::begin(&field, &["line"; 20].join("\n"), 0, 0.0).unwrap();
        field.prepare().unwrap();
        writing.wear(look());
        let tall = field.scrolled().2;
        let sheet = Sheet(&field);
        for first in ["line", "مرحبا"] {
            field.select_all();
            sheet.send(WM_KEYDOWN, 0x2e, 1);
            writing.dress();
            assert_eq!(field.text().unwrap(), "");
            for line in 0..20 {
                if line > 0 {
                    sheet.send(WM_KEYDOWN, 13, 1);
                    sheet.send(WM_CHAR, 13, 1);
                }
                for c in if line == 0 { first } else { "line" }.chars() {
                    sheet.send(WM_CHAR, c as usize, 1);
                }
                writing.dress();
            }
            assert_eq!(field.text().unwrap().lines().count(), 20);
            let (at, page, whole) = field.scrolled();
            assert!((whole - tall).abs() <= 2.0, "{first}: {whole}, not {tall}");
            assert!(at + page >= whole - 4.0, "{first}: {at} + {page} of {whole}");
        }
    }

    #[test]
    fn what_comes_back_looks_as_it_did() {
        let surface = Surface::new(Kind::Popup { activate: false }, "Undo test", Role::TextInput).unwrap();
        let rect = Rect::new(0.0, 0.0, 200.0, 120.0);
        let field = TextField::new(surface.hwnd(), rect, true, 13.0, Rgba::HIT).unwrap();
        let text = "مرحبا بالعالم\nplain **bold** سلام\n# Big مرحبا\nlast";
        let writing = Writing::begin(&field, text, 0, 0.0).unwrap();
        field.prepare().unwrap();
        writing.wear(look());
        let letters = || {
            let mut letters: Vec<(String, f32, i32)> = Vec::new();
            for at in 0..text.encode_utf16().count() as i32 {
                // SAFETY: the document belongs to this thread's field.
                let font = unsafe { writing.document.Range(at, at + 1).unwrap().GetFont().unwrap() };
                // SAFETY: as above.
                let letter = unsafe { (font.GetName().unwrap().to_string(), font.GetSize().unwrap(), font.GetBold().unwrap()) };
                if letters.last() != Some(&letter) {
                    letters.push(letter);
                }
            }
            letters
        };
        let before = letters();
        let arabic = |letter: &(String, f32, i32)| letter.0 == "Segoe UI";
        assert_eq!(before.iter().filter(|l| arabic(l)).count(), 4, "{before:?}");
        let sheet = Sheet(&field);
        field.select_all();
        sheet.send(WM_KEYDOWN, 0x2e, 1);
        writing.dress();
        for c in "new".chars() {
            sheet.send(WM_CHAR, c as usize, 1);
            writing.dress();
        }
        while field.text().unwrap() != text {
            assert_ne!(sheet.send(WM_UNDO, 0, 0), 0, "{:?}", field.text());
            writing.dress();
        }
        assert_eq!(letters(), before);
        // How it looks was never typed: there is nothing more to take back.
        sheet.send(WM_UNDO, 0, 0);
        assert_eq!((field.text().unwrap().as_str(), letters()), (text, before));
    }
}
