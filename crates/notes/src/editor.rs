//! The glass host presents its own bitmap. Give RichEdit a separate redirected GDI
//! surface so its text, native caret, IME and selection survive every parent frame.
//!
//! Markdown and code are dressed as they are written ([`style`]): the editor holds rich text,
//! but only plain text goes in and comes out.
use crate::{
    app::{Action, Message, shortcut},
    clip::{self, Clip},
    code::Rules,
    page,
    print::Printer,
    style::{self, Ink, Look, Next, Piece},
};
use anyhow::{Context, Result, ensure};
use glaze_app::{
    Handle,
    glaze_ui::{Rect, Rgba, Theme, el::Modifiers, platform::windows::host},
    picture,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ops::Range,
    rc::{Rc, Weak},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::LibraryLoader::LoadLibraryW,
        UI::{
            Controls::{RichEdit::*, *},
            Input::KeyboardAndMouse::SetFocus,
            Shell::{DefSubclassProc, SetWindowSubclass},
            WindowsAndMessaging::*,
            HiDpi::GetDpiForWindow,
        },
    },
    core::{BSTR, HSTRING, Interface, PCWSTR, w},
};

thread_local! {
    static CHANNEL:RefCell<Option<Handle<Message>>>=const{RefCell::new(None)};
    static MUTE:Cell<bool>=const{Cell::new(false)};
    static READING: Cell<Option<u64>> = const { Cell::new(None) };
    static EDITORS:RefCell<Vec<Weak<Editor>>>=const{RefCell::new(Vec::new())};
}
pub fn reading(tab: Option<u64>) {
    READING.set(tab);
}
fn editor(hwnd: isize) -> Option<Rc<Editor>> {
    EDITORS.with_borrow(|all| all.iter().filter_map(Weak::upgrade).find(|e| e.hwnd.0 as isize == hwnd))
}
fn post(m: Message) {
    if !MUTE.get() {
        CHANNEL.with_borrow(|cell| {
            if let Some(h) = cell {
                h.send(m)
            }
        })
    }
}

unsafe extern "system" fn hook(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    if id == 0 {
        match msg {
            WM_CHAR if (w.0 >= 32 || w.0 == 13) && READING.get().is_some() => {
                // The sidebar and find fields have a windowless edit with a caret on the host.
                let mut state = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
                // SAFETY: only read this window thread's keyboard state into a local.
                if unsafe { GetGUIThreadInfo(GetWindowThreadProcessId(hwnd, None), &mut state) }.is_ok()
                    && state.hwndFocus == hwnd && state.hwndCaret != hwnd
                    && let Some(tab) = READING.get()
                {
                    post(Message::Typed(tab, w.0 as u16));
                    return LRESULT(0);
                }
            }
            WM_LBUTTONDOWN => {
                if let Some(tab) = READING.get() {
                    post(Message::PagePoint(tab, l.0 as i16 as f32, (l.0 >> 16) as i16 as f32));
                }
            }
            WM_SYSCOMMAND if w.0 & 0xfff0 == SC_KEYMENU as usize && l.0 == 0 => {
                post(Message::Action(Action::Bar(crate::app::BarMenu::File)));
                return LRESULT(0);
            }
            WM_COMMAND if w.0 >> 16 == EN_CHANGE as usize => {
                if !MUTE.get()
                    && let Some(e) = editor(l.0)
                {
                    e.shift();
                    e.dress();
                }
                post(Message::Edit(l.0));
            }
            WM_COMMAND if w.0 >> 16 == EN_VSCROLL as usize => {
                if let Some(e) = editor(l.0) {
                    e.mark_line();
                }
                post(Message::Caret);
            }
            WM_NOTIFY => {
                // SAFETY: a notification points to its header.
                let from = unsafe { (l.0 as *const NMHDR).as_ref() }.map_or(0, |n| n.hwndFrom.0 as isize);
                if let Some(e) = editor(from) {
                    e.left();
                    e.mark_line();
                }
                post(Message::Caret)
            }
            // A transfer from our own child was requested by a menu or a search field.
            WM_SETFOCUS if editor(w.0 as isize).is_none() => post(Message::Focus),
            WM_NCDESTROY => CHANNEL.with_borrow_mut(|h| *h = None),
            _ => {}
        }
    } else {
        let mods = host::modifiers();
        let here = editor(hwnd.0 as isize);
        if matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN) {
            if let Some(action) = shortcut(w.0 as u16, mods) {
                post(Message::Action(action));
                return LRESULT(0);
            }
            if let Some(e) = &here {
                e.eaten.set(e.key(w.0 as u16, mods));
                if e.eaten.get() {
                    return LRESULT(0);
                }
            }
        }
        if matches!(msg, WM_CHAR | WM_SYSCHAR) {
            let dressed = here.as_ref().is_some_and(|e| e.dress.is_some());
            // A key that was used puts in no character of its own. Text from elsewhere, such as
            // dictation, comes without keys and is never taken for one.
            let eaten = here.as_ref().is_some_and(|e| e.eaten.take());
            if (eaten && w.0 < 32)
                || (mods.ctrl && !mods.alt && (dressed && w.0 < 32 || matches!(w.0, 6 | 7 | 8 | 9 | 14 | 15 | 16 | 19 | 20 | 23)))
                || (mods.alt && matches!(w.0, 69 | 70 | 86 | 90 | 101 | 102 | 118 | 122))
            {
                return LRESULT(0);
            }
        }
        if matches!(msg, WM_PAINT | WM_SETFOCUS | WM_KILLFOCUS)
            && let Some(e) = &here
        {
            // SAFETY: let RichEdit place its caret and paint text before drawing in the margin.
            let result = unsafe { DefSubclassProc(hwnd, msg, w, l) };
            if msg == WM_PAINT {
                e.underline();
            }
            e.mark_line();
            return result;
        }
        if let Some(e) = &here {
            let point = POINT { x: l.0 as i16 as i32, y: (l.0 >> 16) as i16 as i32 };
            match msg {
                WM_LBUTTONDOWN if e.click(point, mods) => return LRESULT(0),
                WM_COPY | WM_CUT if e.copy(msg == WM_CUT) => return LRESULT(0),
                WM_PASTE if e.dress.is_some() => {
                    e.paste(false);
                    return LRESULT(0);
                }
                WM_RBUTTONUP => {
                    e.menu(point);
                    return LRESULT(0);
                }
                // The menu key: at the caret.
                WM_CONTEXTMENU => {
                    e.menu(e.caret());
                    return LRESULT(0);
                }
                _ => {}
            }
        }
        if msg == WM_DROPFILES {
            // SAFETY: forward ownership of the original HDROP to stillkit on the parent.
            unsafe {
                if let Ok(parent) = GetParent(hwnd) {
                    return SendMessageW(parent, msg, Some(w), Some(l));
                }
            }
        }
    }
    // SAFETY: unhandled messages pass down the current window's subclass chain.
    unsafe { DefSubclassProc(hwnd, msg, w, l) }
}

pub fn attach(parent: HWND, h: Handle<Message>) -> Result<()> {
    // SAFETY: load the Windows RichEdit class once for the lifetime of this process.
    unsafe {
        LoadLibraryW(w!("Msftedit.dll"))?;
        ensure!(
            SetWindowSubclass(parent, Some(hook), 0, 0).as_bool(),
            "Could not attach the editor."
        );
        SetWindowLongPtrW(
            parent,
            GWL_STYLE,
            GetWindowLongPtrW(parent, GWL_STYLE) | WS_CLIPCHILDREN.0 as isize,
        );
    }
    CHANNEL.with_borrow_mut(|cell| *cell = Some(h));
    Ok(())
}
#[derive(PartialEq)]
struct Style {
    family: String,
    size: i32,
    background: COLORREF,
    foreground: COLORREF,
    dark: bool,
    zoom: usize,
    wrap: bool,
    theme: ThemeInks,
}
/// What the dressed text is drawn in: the look's own colours, resolved once per theme.
#[derive(PartialEq, Clone, Copy)]
struct ThemeInks {
    text: COLORREF,
    faint: COLORREF,
    quiet: COLORREF,
    link: COLORREF,
    marker: COLORREF,
    code: [COLORREF; 5],
}
impl ThemeInks {
    fn of(t: &Theme) -> Self {
        use crate::code::Tone::*;
        use glaze_app::glaze_ui::theme::{contrast, over};
        // RichEdit draws opaque ink: what the page shows through is worked out here.
        let surface = t.color.surface;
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
            marker: color(over(page::marker(t), surface)),
            code: [Comment, Text, Number, Word, Name].map(|tone| on(page::ink(tone, t))),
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
/// How the text of an editor is dressed.
#[derive(Clone, Copy)]
pub enum Dress {
    Markdown,
    Code(&'static Rules),
}
/// Whether a letter is read from the right.
fn foreign(c: char) -> bool {
    matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}')
}
fn color(c: Rgba) -> COLORREF {
    let v = |x: f32| (x * 255.).round() as u32;
    COLORREF(v(c.r) | (v(c.g) << 8) | (v(c.b) << 16))
}

pub struct Editor {
    pub hwnd: HWND,
    parent: HWND,
    bounds: Cell<Option<Rect>>,
    style: RefCell<Option<Style>>,
    focus: Cell<bool>,
    dress: Option<Dress>,
    /// The editor's own object model, to dress text without touching the selection.
    document: Option<ITextDocument>,
    /// What the text is dressed in now, and how long it was then.
    pieces: RefCell<Vec<Piece>>,
    length: Cell<i32>,
    fonts: RefCell<HashMap<Look, ITextFont>>,
    /// Whether some paragraph is, or was, set right to left.
    turned: Cell<bool>,
    /// The key now down was used here: its character goes nowhere.
    eaten: Cell<bool>,
    wrong: RefCell<Wrong>,
}
/// Words that seem misspelt.
#[derive(Default)]
struct Wrong {
    places: Vec<Range<i32>>,
    /// The one being written, marked once the caret leaves it.
    held: Option<Range<i32>>,
    /// How long the text was when these were its places.
    length: i32,
}
impl Drop for Editor {
    fn drop(&mut self) {
        // SAFETY: owned only by this UI thread. The host may already have destroyed its children.
        unsafe {
            if IsWindow(Some(self.hwnd)).as_bool() {
                let _ = DestroyWindow(self.hwnd);
            }
        }
    }
}
impl Editor {
    pub fn parent(&self) -> HWND {
        self.parent
    }
    pub fn modified(&self) -> bool {
        self.send(EM_GETMODIFY, 0, 0) != 0
    }
    pub fn saved(&self) {
        self.send(EM_SETMODIFY, 0, 0);
    }
    pub fn new(parent: HWND, text: &str, dress: Option<Dress>) -> Result<Rc<Self>> {
        let dress = dress.filter(|_| text.len() <= style::LONGEST);
        // SAFETY: both the parent and child are owned by this thread. No borrowed callback data.
        let hwnd = unsafe {
            let hwnd = CreateWindowExW(
                WS_EX_ACCEPTFILES,
                MSFTEDIT_CLASS,
                w!(""),
                WS_CHILD
                    | WS_TABSTOP
                    | WS_VSCROLL
                    | WS_HSCROLL
                    | WINDOW_STYLE(
                        (ES_MULTILINE
                            | ES_WANTRETURN
                            | ES_NOHIDESEL
                            | ES_AUTOVSCROLL
                            | ES_AUTOHSCROLL) as u32
                            // Text dragged in would bring its own fonts.
                            | if dress.is_some() { ES_NOOLEDRAGDROP } else { 0 },
                    ),
                0,
                0,
                1,
                1,
                Some(parent),
                None,
                None,
                None,
            )?;
            if parent != HWND_MESSAGE {
                let style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style | WS_EX_LAYERED.0 as isize);
                if let Err(error) = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA) {
                    let _ = DestroyWindow(hwnd);
                    return Err(error).context("Giving the editor its own drawing surface");
                }
            }
            let _ = SetWindowSubclass(hwnd, Some(hook), 1, 0);
            hwnd
        };
        let mut e = Self {
            hwnd,
            parent,
            bounds: Cell::new(None),
            style: RefCell::default(),
            focus: Cell::new(true),
            dress,
            document: None,
            pieces: RefCell::default(),
            length: Cell::new(0),
            fonts: RefCell::default(),
            turned: Cell::new(false),
            eaten: Cell::new(false),
            wrong: RefCell::default(),
        };
        let mut ole: *mut std::ffi::c_void = std::ptr::null_mut();
        if e.send(EM_GETOLEINTERFACE, 0, (&raw mut ole) as isize) != 0 && !ole.is_null() {
            // SAFETY: the editor returned one counted reference, owned from here on.
            e.document = unsafe { IRichEditOle::from_raw(ole) }.cast().ok();
        }
        let e = Rc::new(e);
        EDITORS.with_borrow_mut(|all| {
            all.retain(|e| e.strong_count() > 0);
            all.push(Rc::downgrade(&e));
        });
        if e.dress.is_none() {
            e.send(EM_SETTEXTMODE, TM_PLAINTEXT.0 as usize, 0);
        }
        // Signs beside Arabic or Hebrew words go where Unicode puts them, not by the keyboard they
        // were typed with. Not `BOM_CONTEXTREADING`: with lines turned by it, undo loses text.
        let bidi = BIDIOPTIONS {
            cbSize: size_of::<BIDIOPTIONS>() as u32,
            wMask: BOM_UNICODEBIDI as u16,
            wEffects: BOE_UNICODEBIDI as u16,
        };
        e.send(EM_SETBIDIOPTIONS, 0, &raw const bidi as isize);
        e.send(EM_EXLIMITTEXT, 0, i32::MAX as isize - 1);
        let wide = HSTRING::from(text.replace('\n', "\r"));
        ensure!(
            e.send(WM_SETTEXT, 0, wide.as_ptr() as isize) != 0,
            "Could not load the text into the editor."
        );
        e.send(EM_SETMODIFY, 0, 0);
        e.send(
            EM_SETEVENTMASK,
            0,
            (ENM_CHANGE | ENM_SCROLL | ENM_SELCHANGE) as isize,
        );
        Ok(e)
    }
    fn send(&self, msg: u32, w: usize, l: isize) -> isize {
        // SAFETY: private synchronous calls on this thread. Callers retain all pointer arguments.
        unsafe { SendMessageW(self.hwnd, msg, Some(WPARAM(w)), Some(LPARAM(l))).0 }
    }
    pub fn hide(&self) {
        if self.bounds.take().is_some() {
            // SAFETY: this editor owns its child window.
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
        }
    }
    pub fn request_focus(&self) {
        self.focus.set(true)
    }
    pub fn toolbar_focus(&self) {
        self.focus.set(false);
        // SAFETY: transfer keyboard focus only within the already active window.
        unsafe {
            if GetForegroundWindow() == self.parent {
                let _ = SetFocus(Some(self.parent));
            }
        }
    }
    pub fn place(&self, r: Rect, t: &Theme, font: &str, size: i32, zoom: usize, wrap: bool) {
        let notes = matches!(self.dress, Some(Dress::Markdown));
        let theme = ThemeInks::of(t);
        let style = Style {
            family: match font {
                "" if notes => "Segoe UI Variable Text".into(),
                "" => "Consolas".into(),
                font => font.into(),
            },
            size,
            background: color(t.color.surface),
            foreground: theme.text,
            dark: t.dark(),
            zoom,
            wrap: wrap || notes,
            theme,
        };
        let wrap = style.wrap;
        let restyle = self.style.borrow().as_ref() != Some(&style);
        if restyle {
            MUTE.set(true);
            let modified = self.modified();
            let mut f = CHARFORMATW {
                cbSize: size_of::<CHARFORMATW>() as u32,
                dwMask: CFM_COLOR | CFM_SIZE | CFM_FACE,
                crTextColor: style.foreground,
                yHeight: size * 15,
                ..Default::default()
            };
            for (slot, c) in f.szFaceName[..31]
                .iter_mut()
                .zip(style.family.encode_utf16())
            {
                *slot = c
            }
            self.send(EM_SETBKGNDCOLOR, 0, style.background.0 as isize);
            self.send(EM_SETCHARFORMAT, SCF_DEFAULT as usize, &f as *const _ as isize);
            self.send(EM_SETCHARFORMAT, SCF_ALL as usize, &f as *const _ as isize);
            let selection = self.selection();
            if selection.cpMin == selection.cpMax {
                self.send(EM_SETCHARFORMAT, SCF_SELECTION as usize, &raw const f as isize);
            }
            self.send(EM_SETZOOM, zoom, 100);
            self.send(EM_SETTARGETDEVICE, 0, if wrap { 0 } else { 1 });
            // SAFETY: theme names are static and the window belongs to us.
            unsafe {
                let _ = SetWindowTheme(
                    self.hwnd,
                    if t.dark() {
                        w!("DarkMode_Explorer")
                    } else {
                        w!("Explorer")
                    },
                    PCWSTR::null(),
                );
                let _ = ShowScrollBar(self.hwnd, SB_HORZ, !wrap);
            }
            *self.style.borrow_mut() = Some(style);
            if notes && let Some(document) = &self.document {
                // SAFETY: the document belongs to this thread's editor.
                let spaced = unsafe {
                    document.Range(0, tomForward.0).and_then(|all| all.GetPara()).and_then(|p| p.SetLineSpacing(tomLineSpaceMultiple.0, 1.32))
                };
                if let Err(error) = spaced {
                    log::warn!("spacing a note's lines: {error}");
                }
            }
            self.fonts.borrow_mut().clear();
            self.pieces.borrow_mut().clear();
            self.length.set(0);
            MUTE.set(false);
            self.dress();
            MUTE.set(true);
            if !modified {
                self.saved()
            }
            MUTE.set(false);
            post(Message::Caret)
        }
        // SAFETY: never activate a background window, even when it was opened by an agent.
        unsafe {
            if self.bounds.replace(Some(r)) != Some(r) || restyle {
                let _ = SetWindowPos(
                    self.hwnd,
                    None,
                    r.left.round() as i32,
                    r.top.round() as i32,
                    r.width().round() as i32,
                    r.height().round() as i32,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOZORDER,
                );
                // Room around the words, with the scroll bar still at the window's edge.
                let scale = GetDpiForWindow(self.hwnd) as f32 / 96.0;
                let (across, down) = (r.width(), r.height());
                let side = if notes {
                    ((across - page::MEASURE * zoom as f32 / 100.0 * scale) / 2.0).max(16.0 * scale)
                } else {
                    16.0 * scale
                };
                let inside = RECT {
                    left: side as i32,
                    top: (if notes { 16.0 } else { 10.0 } * scale) as i32,
                    right: (across - side.min(across / 3.0)) as i32,
                    bottom: down as i32,
                };
                self.send(EM_SETRECT, 0, &raw const inside as isize);
                self.redraw();
            }
            if self.focus.get() && GetForegroundWindow() == self.parent {
                use windows::Win32::UI::Input::KeyboardAndMouse::GetFocus;
                let _ = SetFocus(Some(self.hwnd));
                self.focus.set(GetFocus() != self.hwnd);
            }
        }
        self.mark_line();
    }
    pub fn len(&self) -> isize {
        let args = GETTEXTLENGTHEX {
            flags: GTL_NUMCHARS | GTL_PRECISE,
            codepage: 1200,
        };
        self.send(EM_GETTEXTLENGTHEX, &args as *const _ as usize, 0)
    }
    pub fn text(&self) -> Result<String> {
        Ok(String::from_utf16(&self.wide()?)?.replace(['\r', '\u{b}'], "\n"))
    }
    fn wide(&self) -> Result<Vec<u16>> {
        let n = usize::try_from(self.len())?;
        let mut buf = vec![0u16; n + 1];
        let args = GETTEXTEX {
            cb: u32::try_from(buf.len() * 2)?,
            codepage: 1200,
            ..Default::default()
        };
        let count = self.send(
            EM_GETTEXTEX,
            &args as *const _ as usize,
            buf.as_mut_ptr() as isize,
        );
        ensure!(count == n as isize, "Could not read the whole document.");
        buf.truncate(n);
        Ok(buf)
    }
    pub fn selection(&self) -> CHARRANGE {
        let mut range = CHARRANGE::default();
        self.send(EM_EXGETSEL, 0, &mut range as *mut _ as isize);
        range
    }
    pub fn select(&self, start: i32, end: i32) {
        let range = CHARRANGE {
            cpMin: start,
            cpMax: end,
        };
        self.send(EM_EXSETSEL, 0, &range as *const _ as isize);
        self.send(EM_SCROLLCARET, 0, 0);
    }
    pub fn replace(&self, s: &str) {
        let text = HSTRING::from(s.replace('\n', "\r"));
        self.send(EM_REPLACESEL, 1, text.as_ptr() as isize);
    }
    pub fn type_unit(&self, unit: u16) {
        self.send(WM_CHAR, unit as usize, 1);
    }
    /// The caret's line and column. A line is what the file has as one, however it wraps.
    pub fn position(&self) -> (isize, isize) {
        let at = self.selection().cpMax;
        let find = |document: &ITextDocument| -> windows::core::Result<(isize, isize)> {
            // SAFETY: the document belongs to this thread's editor.
            unsafe {
                let range = document.Range(at, at)?;
                let line = range.GetIndex(tomParagraph.0)?;
                range.StartOf(tomParagraph.0, tomMove.0)?;
                Ok((line as isize, (at - range.GetStart()?) as isize + 1))
            }
        };
        self.document.as_ref().and_then(|d| find(d).ok()).unwrap_or((1, 1))
    }
    /// The lines in sight that have a number, and where each is.
    pub fn lines(&self, height: f32) -> Vec<(isize, i32)> {
        let Some(document) = &self.document else { return vec![] };
        let first = self.send(EM_GETFIRSTVISIBLELINE, 0, 0);
        let mut lines = vec![];
        let mut number = None;
        for i in first..(first + 500).min(self.send(EM_GETLINECOUNT, 0, 0)) {
            let mut pt = POINT::default();
            let start = self.send(EM_LINEINDEX, i as usize, 0);
            self.send(EM_POSFROMCHAR, &mut pt as *mut _ as usize, start);
            if pt.y > height as i32 {
                break;
            }
            // SAFETY: the document belongs to this thread's editor.
            let begins = start == 0
                || unsafe { document.Range(start as i32 - 1, start as i32).and_then(|r| r.GetChar()) }.is_ok_and(|c| c == 13);
            if begins {
                let n = match number {
                    Some(n) => n + 1,
                    // SAFETY: as above.
                    None => unsafe { document.Range(start as i32, start as i32).and_then(|r| r.GetIndex(tomParagraph.0)) }.unwrap_or(1) as isize,
                };
                number = Some(n);
                lines.push((n, pt.y));
            }
        }
        lines
    }

    /// Dresses what changed since the last time.
    fn dress(&self) {
        let (Some(dress), Some(document)) = (self.dress, &self.document) else { return };
        let Ok(text) = self.text() else { return };
        let new = match dress {
            _ if text.len() > style::LONGEST => Vec::new(),
            Dress::Markdown => style::markdown(&text),
            Dress::Code(rules) => style::code(rules, &text),
        };
        let length = new.last().map_or(0, |p| p.end);
        let grown = length - self.length.get();
        let part = style::changed(&self.pieces.borrow(), &new, grown);
        if !part.is_empty() {
            let modified = self.modified();
            MUTE.set(true);
            // SAFETY: the document belongs to this thread's editor. What is suspended is
            // resumed whatever happens between.
            let done = unsafe {
                let frozen = document.Freeze();
                let kept = document.Undo(tomSuspend.0);
                let done = self.apply(document, dress, &new[part], &text);
                if kept.is_ok() {
                    let _ = document.Undo(tomResume.0);
                }
                if frozen.is_ok() {
                    let _ = document.Unfreeze();
                }
                done
            };
            MUTE.set(false);
            if let Err(error) = done {
                log::warn!("dressing a text: {error:#}");
            }
            if !modified {
                self.saved();
            }
        }
        *self.pieces.borrow_mut() = new;
        self.length.set(length);
    }
    fn apply(&self, document: &ITextDocument, dress: Dress, pieces: &[Piece], text: &str) -> Result<()> {
        let mut fonts = self.fonts.borrow_mut();
        for p in pieces {
            let font = match fonts.entry(p.look) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => e.insert(self.font(document, p.look)?),
            };
            // SAFETY: the document belongs to this thread's editor.
            unsafe { document.Range(p.start, p.end)?.SetFont(&*font)? };
        }
        // Which way each paragraph reads, when some read from the right.
        if matches!(dress, Dress::Markdown) && (self.turned.get() || text.contains(foreign)) {
            self.turned.set(true);
            let (from, to) = (pieces[0].start, pieces[pieces.len() - 1].end);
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
    fn font(&self, document: &ITextDocument, look: Look) -> Result<ITextFont> {
        let style = self.style.borrow();
        let style = style.as_ref().context("not placed yet")?;
        let on = |on: bool| if on { tomTrue.0 } else { tomFalse.0 };
        let size = match look.level {
            0 if look.mono && matches!(self.dress, Some(Dress::Markdown)) => 0.9,
            1 => 1.75,
            2 => 1.4,
            3 => 1.18,
            _ => 1.0,
        };
        let family = if look.mono { "Consolas" } else { &style.family };
        // SAFETY: the copy belongs to this thread and to no text.
        unsafe {
            let font = document.Range(0, 0)?.GetFont()?.GetDuplicate()?;
            // Only what is set here is given to a text: not the script or language the copy had.
            font.Reset(tomUndefined)?;
            font.SetName(&BSTR::from(family))?;
            font.SetSize(style.size as f32 * 0.75 * size)?;
            font.SetBold(on(look.bold))?;
            font.SetItalic(on(look.italic))?;
            font.SetStrikeThrough(on(look.strike))?;
            font.SetUnderline(tomFalse.0)?;
            font.SetForeColor(style.theme.get(look.ink).0 as i32)?;
            font.SetBackColor(if look.marked { style.theme.marker.0 as i32 } else { tomAutoColor.0 })?;
            Ok(font)
        }
    }

    /// The paragraph a place is in: where it begins, and its text.
    fn paragraph(&self, at: i32) -> Option<(i32, String)> {
        let all = self.wide().ok()?;
        let at = (at.max(0) as usize).min(all.len());
        let start = all[..at].iter().rposition(|c| *c == 13).map_or(0, |i| i + 1);
        let end = all[at..].iter().position(|c| *c == 13).map_or(all.len(), |i| at + i);
        Some((start as i32, String::from_utf16_lossy(&all[start..end])))
    }
    /// Puts text over a stretch, as one step to undo. The caret goes after it.
    fn put(&self, start: i32, end: i32, text: &str) {
        let range = CHARRANGE { cpMin: start, cpMax: end };
        self.send(EM_EXSETSEL, 0, &range as *const _ as isize);
        self.replace(text);
    }
    pub fn selected_count(&self) -> usize {
        char::decode_utf16(self.selected_units()).count()
    }
    pub fn selected(&self) -> String {
        String::from_utf16_lossy(&self.selected_units()).replace(['\r', '\u{b}'], "\n")
    }
    // The status bar follows the selection even on mouse moves. Leave the rest of the file alone.
    fn selected_units(&self) -> Vec<u16> {
        let range = self.selection();
        if range.cpMin >= range.cpMax {
            return Vec::new();
        }
        let mut units = vec![0u16; (range.cpMax - range.cpMin) as usize + 1];
        let mut request = TEXTRANGEW { chrg: range, lpstrText: windows::core::PWSTR(units.as_mut_ptr()) };
        let n = self.send(EM_GETTEXTRANGE, 0, &raw mut request as isize);
        units.truncate(n.max(0) as usize);
        units
    }
    /// Whether a key means something here that the editor would do otherwise.
    fn key(&self, key: u16, mods: Modifiers) -> bool {
        let Some(dress) = self.dress else { return false };
        let notes = matches!(dress, Dress::Markdown);
        if mods.ctrl && !mods.alt {
            match key {
                67 | 45 => _ = self.copy(false),
                88 => _ = self.copy(true),
                86 => self.paste(mods.shift),
                // Moving, selecting, erasing, undoing.
                8 | 33..=40 | 46 | 65 | 89 | 90 | 16 | 17 => return false,
                // The editor's own formatting keys: a text has none.
                _ => {}
            }
            return true;
        }
        match key {
            45 if mods.shift => self.paste(false),
            46 if mods.shift => _ = self.copy(true),
            13 => {
                let next = if notes && !mods.shift { self.next_item() } else { None };
                match next {
                    Some((start, end, Next::Stop)) => self.put(start, end, ""),
                    Some((_, _, Next::Begin(mark))) => self.replace(&format!("\n{mark}")),
                    // Shift+Enter would put in a mark that files don't have.
                    None if mods.shift => self.replace("\n"),
                    None => return false,
                }
            }
            9 if notes && !mods.alt => return self.indent(mods.shift),
            _ => return false,
        }
        true
    }
    /// What Enter does when the caret is in an item, and the item's place.
    fn next_item(&self) -> Option<(i32, i32, Next)> {
        let range = self.selection();
        let (start, line) = self.paragraph(range.cpMax)?;
        let mark = style::marker(&line)?;
        // Before the item's words, Enter makes room above it.
        (range.cpMin == range.cpMax && range.cpMax - start >= mark as i32).then_some(())?;
        Some((start, start + line.encode_utf16().count() as i32, style::enter(&line)?))
    }
    /// Moves an item in or out of the one above it.
    fn indent(&self, out: bool) -> bool {
        let range = self.selection();
        let Some((start, line)) = self.paragraph(range.cpMax) else { return false };
        if style::marker(&line).is_none() {
            return false;
        }
        let by = if out { -((line.len() - line.trim_start_matches(' ').len()).min(4) as i32) } else { 4 };
        if out {
            self.put(start, start - by, "");
        } else {
            self.put(start, start, "    ");
        }
        let at = (range.cpMax + by).max(start);
        self.select(at, at);
        true
    }
    /// Copies the chosen text as plain text.
    pub fn copy(&self, cut: bool) -> bool {
        if self.dress.is_none() {
            return false;
        }
        let text = self.selected();
        if text.is_empty() {
            return true;
        }
        match picture::copy_text(self.parent, &text.replace('\n', "\r\n")) {
            Ok(()) if cut => self.replace(""),
            Ok(()) => {}
            Err(error) => post(Message::Say(glaze_app::explain(&error))),
        }
        true
    }
    pub fn paste(&self, plain: bool) {
        let notes = matches!(self.dress, Some(Dress::Markdown));
        match clip::read(self.parent) {
            Some(Clip::Markdown(formatted, _)) if notes && !plain => self.replace(&formatted),
            Some(Clip::Text(text) | Clip::Markdown(_, text)) => {
                let chosen = self.selected();
                let address = text.trim();
                let link = notes && !plain && !chosen.is_empty() && !chosen.contains('\n');
                if link && address.starts_with("http") && !address.contains(char::is_whitespace) {
                    self.replace(&format!("[{chosen}]({address})"));
                } else {
                    self.replace(&text);
                }
            }
            Some(Clip::Picture(bytes)) if notes => post(Message::Pasted(bytes)),
            _ => {}
        }
    }
    /// Puts marks around the chosen words, or takes them away.
    pub fn mark(&self, mark: &str) {
        let range = self.selection();
        let text = self.selected();
        let len = mark.len() as i32;
        if let Some(inside) = text.strip_prefix(mark).and_then(|t| t.strip_suffix(mark)) {
            self.replace(inside);
            self.select(range.cpMin, range.cpMax - 2 * len);
        } else {
            self.replace(&format!("{mark}{text}{mark}"));
            self.select(range.cpMin + len, range.cpMax + len);
        }
    }
    /// Makes the chosen words a link, with the caret where its address goes.
    pub fn link(&self) {
        let range = self.selection();
        let text = self.selected();
        self.replace(&format!("[{text}]()"));
        let at = if text.is_empty() { range.cpMin + 1 } else { range.cpMax + 3 };
        self.select(at, at);
    }
    /// Begins the caret's line with a mark, in place of the one it has.
    pub fn begin(&self, mark: &str) {
        let range = self.selection();
        let Some((start, line)) = self.paragraph(range.cpMax) else { return };
        let old = style::marker(&line).unwrap_or_else(|| {
            let marks = line.bytes().take_while(|b| *b == b'#').count();
            if marks > 0 && line[marks..].starts_with(' ') { marks + 1 } else { 0 }
        });
        let same = line[..old] == *mark;
        let mark = if same { "" } else { mark };
        self.put(start, start + old as i32, mark);
        let at = (range.cpMax + mark.len() as i32 - old as i32).max(start);
        self.select(at, at);
    }

    fn character(&self, point: POINT) -> i32 {
        self.send(EM_CHARFROMPOS, 0, &raw const point as isize) as i32
    }
    /// A click that does something: on a box to tick, or on a link with Ctrl held.
    fn click(&self, point: POINT, mods: Modifiers) -> bool {
        if !matches!(self.dress, Some(Dress::Markdown)) || mods.shift {
            return false;
        }
        let at = self.character(point);
        let Some((start, line)) = self.paragraph(at) else { return false };
        if mods.ctrl {
            let wide: Vec<u16> = line.encode_utf16().take((at - start).max(0) as usize).collect();
            post(Message::Follow(line, String::from_utf16_lossy(&wide).len()));
            return true;
        }
        let Some(mark) = style::marker(&line).filter(|m| line[..*m].ends_with("] ")) else { return false };
        let inside = start + mark as i32 - 3;
        if !(inside - 1..=inside + 1).contains(&at) {
            return false;
        }
        let old = self.selection();
        let done = line.as_bytes()[mark - 3] != b' ';
        self.put(inside, inside + 1, if done { " " } else { "x" });
        self.send(EM_EXSETSEL, 0, &old as *const _ as isize);
        true
    }
    fn caret(&self) -> POINT {
        let mut point = POINT::default();
        self.send(EM_POSFROMCHAR, &mut point as *mut _ as usize, self.selection().cpMax as isize);
        point
    }
    fn menu(&self, point: POINT) {
        if let Some(r) = self.bounds.get() {
            let at = self.character(point);
            let wrong = self.wrong.borrow().places.iter().find(|w| (w.start..=w.end).contains(&at)).cloned();
            let place = (point.x + r.left as i32, point.y + r.top as i32);
            post(match wrong {
                Some(wrong) => Message::Misspelt(wrong, place),
                None => Message::Action(Action::Menu(place.0, place.1)),
            });
        }
    }
    /// The text of a place, to be sure it is still the word that was meant.
    pub fn word(&self, place: &Range<i32>) -> String {
        let all = self.wide().unwrap_or_default();
        String::from_utf16_lossy(all.get(place.start as usize..place.end as usize).unwrap_or_default())
    }
    /// Puts another word in place of one, as one step to undo.
    pub fn correct(&self, place: &Range<i32>, word: &str) {
        self.put(place.start, place.end, word);
    }
    /// Marks words as misspelt.
    pub fn misspelt(&self, places: Vec<Range<i32>>) {
        let caret = self.selection().cpMax;
        let mut new = Wrong { places, held: None, length: self.len() as i32 };
        if let Some(i) = new.places.iter().position(|w| w.end == caret) {
            new.held = Some(new.places.remove(i));
        }
        let same = self.wrong.borrow().places == new.places;
        *self.wrong.borrow_mut() = new;
        if !same {
            self.redraw();
        }
    }
    fn redraw(&self) {
        // SAFETY: this editor owns its child window.
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }
    /// The caret moved: a word that was being written is done.
    fn left(&self) {
        let caret = self.selection().cpMax;
        let mut wrong = self.wrong.borrow_mut();
        if let Some(held) = wrong.held.take_if(|h| !(h.start..=h.end).contains(&caret)) {
            let at = wrong.places.partition_point(|w| w.start < held.start);
            wrong.places.insert(at, held);
            drop(wrong);
            self.redraw();
        }
    }
    /// Keeps the marks under their words while the text changes, until it is checked again.
    fn shift(&self) {
        let mut wrong = self.wrong.borrow_mut();
        if wrong.places.is_empty() && wrong.held.is_none() {
            return;
        }
        let (length, caret) = (self.len() as i32, self.selection().cpMax);
        let grown = length - wrong.length;
        wrong.length = length;
        // From here to there was changed, in the places as they were.
        let (from, to) = (caret - grown.max(0), caret - grown.min(0) - grown.max(0));
        let held = wrong.held.take();
        wrong.places.extend(held);
        wrong.places.retain_mut(|w| {
            if w.start >= to {
                *w = w.start + grown..w.end + grown;
                return w.start != caret;
            }
            w.end < from
        });
    }
    /// Keep a small mark alongside the active line, outside the text and undo history.
    fn mark_line(&self) {
        if self.bounds.get().is_none() || MUTE.get() {
            return;
        }
        let style = self.style.borrow();
        let Some(style) = style.as_ref() else { return };
        let mut inside = RECT::default();
        self.send(EM_GETRECT, 0, &raw mut inside as isize);
        if inside.left < 10 {
            return;
        }
        // SAFETY: read only our thread's caret and draw in our own editor's empty margin.
        unsafe {
            let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
            let focused = GetGUIThreadInfo(GetWindowThreadProcessId(self.hwnd, None), &mut info).is_ok()
                && info.hwndCaret == self.hwnd && info.hwndFocus == self.hwnd;
            let dc = GetDC(Some(self.hwnd));
            let scale = GetDpiForWindow(self.hwnd) as f32 / 96.0;
            let mut strip = RECT {
                left: inside.left - (9.0 * scale) as i32,
                right: inside.left - (6.0 * scale) as i32,
                top: 0,
                bottom: inside.bottom,
            };
            let brush = HBRUSH(GetStockObject(DC_BRUSH).0);
            let old = SetDCBrushColor(dc, style.background);
            FillRect(dc, &strip, brush);
            if focused {
                strip.top = info.rcCaret.top.max(inside.top);
                strip.bottom = info.rcCaret.bottom.min(inside.bottom);
                SetDCBrushColor(dc, style.theme.faint);
                FillRect(dc, &strip, brush);
            }
            SetDCBrushColor(dc, old);
            ReleaseDC(Some(self.hwnd), dc);
        }
    }
    /// Draws a row of dots under each misspelt word in sight.
    fn underline(&self) {
        let wrong = self.wrong.borrow();
        let (Some(document), false) = (&self.document, wrong.places.is_empty()) else { return };
        let Some(r) = self.bounds.get() else { return };
        let first = self.send(EM_LINEINDEX, self.send(EM_GETFIRSTVISIBLELINE, 0, 0) as usize, 0) as i32;
        let last = self.character(POINT { x: r.width() as i32, y: r.height() as i32 });
        // SAFETY: a context for this editor's own window, released after drawing.
        unsafe {
            let dot = ((GetDpiForWindow(self.hwnd) as f32 / 96.0 * 1.6).round() as i32).max(1);
            let dc = GetDC(Some(self.hwnd));
            let red = CreateSolidBrush(COLORREF(0x004040e8));
            for w in wrong.places.iter().filter(|w| w.end >= first && w.start <= last) {
                let edge = |at: i32| -> windows::core::Result<POINT> {
                    let mut p = POINT::default();
                    document.Range(at, at)?.GetPoint(tomConstants(tomStart.0 | TA_BASELINE.0 as i32), &mut p.x, &mut p.y)?;
                    let _ = ScreenToClient(self.hwnd, &mut p);
                    Ok(p)
                };
                let (Ok(a), Ok(b)) = (edge(w.start), edge(w.end)) else { continue };
                let (left, right, top) = (a.x.min(b.x), a.x.max(b.x), a.y + dot + dot / 2);
                let mut x = left;
                while a.y == b.y && x + dot <= right {
                    FillRect(dc, &RECT { left: x, top, right: x + dot, bottom: top + dot }, red);
                    x += dot * 2;
                }
            }
            let _ = DeleteObject(red.into());
            ReleaseDC(Some(self.hwnd), dc);
        }
    }
    pub fn command(&self, message: u32) {
        self.send(message, 0, 0);
    }
    pub fn all(&self) {
        self.select(0, -1);
    }
    /// Where the caret is in the text, in bytes.
    pub fn byte(&self) -> usize {
        let all = self.wide().unwrap_or_default();
        String::from_utf16_lossy(&all[..(self.selection().cpMax.max(0) as usize).min(all.len())]).len()
    }
    pub fn print(&self, printer: &Printer, name: &str) -> Result<()> {
        printer.job(name, || {
            let twips = |length, dots| printer.cap(length) * 1440 / printer.cap(dots).max(1);
            let page = RECT { left: 0, top: 0, right: twips(HORZRES, LOGPIXELSX), bottom: twips(VERTRES, LOGPIXELSY) };
            let mut range = FORMATRANGE {
                hdc: printer.dc,
                hdcTarget: printer.dc,
                rcPage: page,
                rc: RECT { left: 720, top: 720, right: page.right - 720, bottom: page.bottom - 720 },
                chrg: CHARRANGE { cpMin: 0, cpMax: self.len() as i32 },
            };
            let whole = range.rc;
            let result = loop {
                if range.chrg.cpMin >= range.chrg.cpMax {
                    break Ok(());
                }
                // Each page gives back how much of it was used.
                range.rc = whole;
                let result = printer.page(|| {
                    let next = self.send(EM_FORMATRANGE, 1, &mut range as *mut _ as isize) as i32;
                    ensure!(next > range.chrg.cpMin, "Could not print this text.");
                    range.chrg.cpMin = next;
                    Ok(())
                });
                if result.is_err() {
                    break result;
                }
            };
            self.send(EM_FORMATRANGE, 0, 0);
            result
        })
    }
}

#[test]
fn rich_edit_round_trip() -> Result<()> {
    // SAFETY: a message-only parent has no desktop surface or input focus.
    unsafe {
        LoadLibraryW(w!("Msftedit.dll"))?;
    }
    let s = "مرحبا\n🚀\n";
    let e = Editor::new(HWND_MESSAGE, s, None)?;
    assert_eq!(e.text()?, s);
    e.select(4, 8);
    assert_eq!(e.selected(), "ا\n🚀");
    assert_eq!(e.selected_count(), 3);
    e.select(0, 5);
    e.replace("hello");
    assert_eq!(e.text()?, "hello\n🚀\n");
    e.send(WM_UNDO, 0, 0);
    assert_eq!(e.text()?, s);
    Ok(())
}

#[test]
fn a_dressed_text_stays_the_text_it_was_and_undoes_only_typing() -> Result<()> {
    // SAFETY: a message-only parent has no desktop surface or input focus.
    unsafe {
        LoadLibraryW(w!("Msftedit.dll"))?;
    }
    let s = "# عنوان\n**bold** 🚀\n- [ ] do";
    let e = Editor::new(HWND_MESSAGE, s, Some(Dress::Markdown))?;
    let theme = Theme::new(glaze_app::glaze_ui::Style::Liquid, glaze_app::glaze_ui::Scheme::Dark, Rgba::new(0., 0.5, 1., 1.));
    e.place(Rect::new(0., 0., 400., 300.), &theme, "", 16, 100, true);
    assert_eq!(e.text()?, s);
    let document = e.document.clone().context("no document")?;
    let at = |text: &str| s[..s.find(text).unwrap()].encode_utf16().count() as i32;
    // SAFETY: the document belongs to this thread's editor.
    unsafe {
        let font = |a: i32| document.Range(a, a + 1)?.GetFont();
        assert_eq!(font(at("bold"))?.GetBold()?, tomTrue.0);
        assert!(font(at("عنوان"))?.GetSize()? > font(at("bold"))?.GetSize()?);
        assert_ne!(font(at("**"))?.GetForeColor()?, font(at("bold"))?.GetForeColor()?);
    }
    assert!(!e.modified());
    // Enter goes on with the list; what was typed is undone, not how it looks.
    let end = s.encode_utf16().count() as i32;
    e.select(end, end);
    assert!(e.key(13, Modifiers::NONE));
    assert_eq!(e.text()?, format!("{s}\n- [ ] "));
    e.dress();
    e.send(WM_UNDO, 0, 0);
    assert_eq!(e.text()?, s);
    // Marks go around words and off again.
    let bold = at("do");
    e.select(bold, bold + 2);
    e.mark("**");
    assert!(e.text()?.ends_with("**do**"));
    e.select(bold, bold + 6);
    e.mark("**");
    assert_eq!(e.text()?, s);
    // A line that turns to the other side comes back whole.
    e.select(0, at("\n"));
    e.replace("# hello");
    e.dress();
    e.send(WM_UNDO, 0, 0);
    assert_eq!(e.text()?, s);
    Ok(())
}

#[test]
fn typed_signs_read_as_the_words_around_them_whatever_the_keyboard() -> Result<()> {
    // SAFETY: as Notes' own thread, where text services find what they need.
    unsafe { windows::Win32::System::Ole::OleInitialize(None)? };
    // SAFETY: a message-only parent has no desktop surface or input focus.
    unsafe {
        LoadLibraryW(w!("Msftedit.dll"))?;
    }
    let theme = Theme::new(glaze_app::glaze_ui::Style::Liquid, glaze_app::glaze_ui::Scheme::Dark, Rgba::new(0., 0.5, 1., 1.));
    for (s, right) in [("Done with **that**. (Yes)!", false), ("هذا **مهم**. نعم!", true)] {
        let e = Editor::new(HWND_MESSAGE, "", Some(Dress::Markdown))?;
        e.place(Rect::new(0., 0., 900., 300.), &theme, "", 16, 100, true);
        let document = e.document.clone().context("no document")?;
        for (i, c) in s.chars().enumerate() {
            e.send(WM_CHAR, c as usize, 1);
            if !c.is_alphabetic() {
                // SAFETY: the document belongs to this thread's editor.
                unsafe {
                    let typed: ITextFont2 = document.Range(i as i32, i as i32 + 1)?.GetFont()?.cast()?;
                    // As the other side's keyboard would.
                    typed.SetCharRep(if right { tomAnsi.0 } else { tomArabic.0 })?;
                }
            }
            e.dress();
        }
        assert_eq!(e.text()?, s);
        let opened = Editor::new(HWND_MESSAGE, s, Some(Dress::Markdown))?;
        opened.place(Rect::new(0., 0., 900., 300.), &theme, "", 16, 100, true);
        for e in [e, opened] {
            let places = (0..s.chars().count()).map(|i| {
                let mut at = POINT::default();
                e.send(EM_POSFROMCHAR, &mut at as *mut _ as usize, i as isize);
                if right { -at.x } else { at.x }
            });
            let places: Vec<_> = places.collect();
            assert!(places.is_sorted(), "{s}: {places:?}");
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "visibility.rs"]
mod visibility;
