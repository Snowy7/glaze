//! The video underlay is click-through and has no GDI surface. RichEdit needs both
//! input and GDI, so place a real child over the rectangle measured by el::paint.
use crate::app::{Message, shortcut};
use anyhow::{Result, ensure};
use glaze_app::{
    Handle,
    glaze_ui::{Rect, Rgba, Theme, platform::windows::host},
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        Storage::Xps::*,
        System::LibraryLoader::LoadLibraryW,
        UI::{
            Controls::{Dialogs::*, RichEdit::*, *},
            Input::KeyboardAndMouse::SetFocus,
            Shell::{DefSubclassProc, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
    core::{HSTRING, PCWSTR, w},
};

thread_local! {
    static CHANNEL:RefCell<Option<Handle<Message>>>=const{RefCell::new(None)};
    static MUTE:Cell<bool>=const{Cell::new(false)};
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
            WM_COMMAND if w.0 >> 16 == EN_CHANGE as usize => post(Message::Edit(l.0)),
            WM_COMMAND if w.0 >> 16 == EN_VSCROLL as usize => post(Message::Caret),
            WM_NOTIFY => post(Message::Caret),
            WM_SETFOCUS => post(Message::Focus),
            WM_NCDESTROY => CHANNEL.with_borrow_mut(|h| *h = None),
            _ => {}
        }
    } else {
        if matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN) {
            let mods = host::modifiers();
            if let Some(action) = shortcut(w.0 as u16, mods) {
                post(Message::Action(action));
                return LRESULT(0);
            }
        }
        if matches!(msg, WM_CHAR | WM_SYSCHAR) {
            let mods = host::modifiers();
            if (mods.ctrl && matches!(w.0, 6 | 7 | 8 | 9 | 14 | 15 | 16 | 19 | 20 | 23))
                || (mods.alt && matches!(w.0, 90 | 122))
            {
                return LRESULT(0);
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
    pub fn new(parent: HWND, text: &str) -> Result<Rc<Self>> {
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
                            | ES_AUTOHSCROLL) as u32,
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
            let _ = SetWindowSubclass(hwnd, Some(hook), 1, 0);
            hwnd
        };
        let e = Rc::new(Self {
            hwnd,
            parent,
            bounds: Cell::new(None),
            style: RefCell::default(),
            focus: Cell::new(true),
        });
        e.send(EM_SETTEXTMODE, TM_PLAINTEXT.0 as usize, 0);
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
        let style = Style {
            family: if font.is_empty() {
                t.font.family.to_string()
            } else {
                font.into()
            },
            size,
            background: color(t.color.surface),
            foreground: color(t.color.label),
            dark: t.dark(),
            zoom,
            wrap,
        };
        if self.style.borrow().as_ref() != Some(&style) {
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
            self.send(EM_SETCHARFORMAT, SCF_ALL as usize, &f as *const _ as isize);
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
            if !modified {
                self.saved()
            }
            MUTE.set(false);
            post(Message::Caret)
        }
        // SAFETY: never activate a background window, even when it was opened by an agent.
        unsafe {
            if self.bounds.replace(Some(r)) != Some(r) {
                let _ = SetWindowPos(
                    self.hwnd,
                    None,
                    r.left.round() as i32,
                    r.top.round() as i32,
                    r.width().round() as i32,
                    r.height().round() as i32,
                    SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOZORDER,
                );
            }
            if self.focus.get() && GetForegroundWindow() == self.parent {
                self.focus.set(false);
                let _ = SetFocus(Some(self.hwnd));
            }
        }
    }
    pub fn len(&self) -> isize {
        let args = GETTEXTLENGTHEX {
            flags: GTL_NUMCHARS | GTL_PRECISE,
            codepage: 1200,
        };
        self.send(EM_GETTEXTLENGTHEX, &args as *const _ as usize, 0)
    }
    pub fn text(&self) -> Result<String> {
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
        Ok(String::from_utf16(&buf[..n])?.replace('\r', "\n"))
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
    pub fn position(&self) -> (isize, isize) {
        let at = self.selection().cpMax as isize;
        let line = self.send(EM_EXLINEFROMCHAR, 0, at);
        (line + 1, at - self.send(EM_LINEINDEX, line as usize, 0) + 1)
    }
    pub fn lines(&self, height: f32) -> Vec<(isize, i32)> {
        let first = self.send(EM_GETFIRSTVISIBLELINE, 0, 0);
        let mut lines = vec![];
        for i in first..(first + 500).min(self.send(EM_GETLINECOUNT, 0, 0)) {
            let mut pt = POINT::default();
            let start = self.send(EM_LINEINDEX, i as usize, 0);
            self.send(EM_POSFROMCHAR, &mut pt as *mut _ as usize, start);
            if pt.y > height as i32 {
                break;
            }
            lines.push((i + 1, pt.y))
        }
        lines
    }
    pub fn print(&self) -> Result<()> {
        let mut pd = PRINTDLGW {
            lStructSize: size_of::<PRINTDLGW>() as u32,
            hwndOwner: self.parent,
            Flags: PD_RETURNDC | PD_NOSELECTION | PD_NOPAGENUMS | PD_USEDEVMODECOPIESANDCOLLATE,
            nCopies: 1,
            ..Default::default()
        };
        // SAFETY: modal on the owning UI thread. All returned handles are released below.
        unsafe {
            let ok = PrintDlgW(&mut pd).as_bool();
            for h in [pd.hDevMode, pd.hDevNames] {
                if !h.is_invalid() {
                    let _ = GlobalFree(Some(h));
                }
            }
            if !ok {
                return Ok(());
            }
            let dc = pd.hDC;
            let info = DOCINFOW {
                cbSize: size_of::<DOCINFOW>() as i32,
                lpszDocName: w!("Glaze Notepad"),
                ..Default::default()
            };
            let cap = |i| GetDeviceCaps(Some(dc), i);
            let page = RECT {
                left: 0,
                top: 0,
                right: cap(HORZRES) * 1440 / cap(LOGPIXELSX).max(1),
                bottom: cap(VERTRES) * 1440 / cap(LOGPIXELSY).max(1),
            };
            let mut range = FORMATRANGE {
                hdc: dc,
                hdcTarget: dc,
                rcPage: page,
                rc: RECT {
                    left: 720,
                    top: 720,
                    right: page.right - 720,
                    bottom: page.bottom - 720,
                },
                chrg: CHARRANGE {
                    cpMin: 0,
                    cpMax: self.len() as i32,
                },
            };
            let mut ok = StartDocW(dc, &info) > 0;
            while ok && range.chrg.cpMin < range.chrg.cpMax {
                if StartPage(dc) <= 0 {
                    ok = false;
                    break;
                }
                let next = self.send(EM_FORMATRANGE, 1, &mut range as *mut _ as isize) as i32;
                ok = next > range.chrg.cpMin && EndPage(dc) > 0;
                range.chrg.cpMin = next;
            }
            self.send(EM_FORMATRANGE, 0, 0);
            if ok {
                ok = EndDoc(dc) > 0
            } else {
                AbortDoc(dc);
            }
            let _ = DeleteDC(dc);
            ensure!(ok, "Could not print. Check the printer and try again.");
        }
        Ok(())
    }
}

#[test]
fn rich_edit_round_trip() -> Result<()> {
    // SAFETY: a message-only parent has no desktop surface or input focus.
    unsafe {
        LoadLibraryW(w!("Msftedit.dll"))?;
    }
    let s = "مرحبا\n🚀\n";
    let e = Editor::new(HWND_MESSAGE, s)?;
    assert_eq!(e.text()?, s);
    e.select(0, 5);
    e.replace("hello");
    assert_eq!(e.text()?, "hello\n🚀\n");
    e.send(WM_UNDO, 0, 0);
    assert_eq!(e.text()?, s);
    Ok(())
}
