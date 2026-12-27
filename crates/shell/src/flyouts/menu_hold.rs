//! A tray menu borrows the foreground without dismissing the overflow behind it, until something
//! in the menu is chosen.
//! Hooks only observe clicks/Escape while this interaction exists; they never consume input.
//!
//! An icon's menu is whatever its app shows for the right click: a Win32 menu (menu mode on the
//! foreground thread, `#32768` windows), or a popup of its own (WinForms, WPF, Qt, Chromium:
//! a caption-less tool or topmost popup that appeared after the click), from the icon's
//! process or from the process it handed the foreground to (a helper). Such a popup is part of
//! the menu, never "a window the menu opened", and a click in it is not a click elsewhere.
//! One that comes up under the overflow (OneDrive's panel) takes its place instead.

use std::cell::RefCell;
use std::time::{Duration, Instant};
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM},
    Graphics::{Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute}, Gdi::IntersectRect},
    UI::{Input::KeyboardAndMouse::{VK_ESCAPE, VK_RETURN}, WindowsAndMessaging::*},
};
use windows::core::BOOL;

const POLL: Duration = Duration::from_millis(50);
/// How long a right click waits for its menu: a busy app answers late.
const STARTUP: Duration = Duration::from_secs(5);
/// A menu may be raised just after it is shown: only under the overflow for this many polls
/// is it one the overflow is in the way of.
const COVERED: u32 = 3;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Decision {
    Wait,
    Resume,
    Release,
    Close,
}

/// What the hooks and the poll share (the hooks run on this thread, in its message wait).
#[derive(Default)]
struct Input {
    flyout: isize,
    /// The icon's process, when known.
    owner: Option<u32>,
    /// The windows visible before the right click: none of them is its menu.
    before: Vec<isize>,
    close: bool,
    /// The last press was in the menu: when it goes, something was chosen.
    chosen: bool,
}
thread_local! { static INPUT: RefCell<Input> = RefCell::new(Input::default()); }

pub(super) struct Hold {
    started: Instant,
    seen: bool,
    return_to: isize,
    menu_front: Option<isize>,
    resumed: bool,
    /// For how many polls the menu has been under the overflow.
    covered: u32,
    mouse: Option<HHOOK>,
    keyboard: Option<HHOOK>,
}

impl Hold {
    pub fn new(flyout: HWND, owner: Option<u32>, return_to: isize) -> Self {
        let mut before = Vec::new();
        // SAFETY: enumeration writes only to the local vector; hooks are owned by this UI thread.
        let (mouse, keyboard) = unsafe {
            let _ = EnumWindows(
                Some(visible_window),
                LPARAM((&mut before as *mut Vec<isize>) as isize),
            );
            (
                SetWindowsHookExW(WH_MOUSE_LL, Some(mouse), None, 0).ok(),
                SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard), None, 0).ok(),
            )
        };
        INPUT.with_borrow_mut(|input| {
            *input = Input {
                flyout: flyout.0 as isize,
                owner,
                before,
                close: false,
                chosen: false,
            }
        });
        Self {
            started: Instant::now(),
            seen: false,
            return_to,
            menu_front: None,
            resumed: false,
            covered: 0,
            mouse,
            keyboard,
        }
    }

    pub fn deadline(&self) -> Instant {
        Instant::now() + POLL
    }

    pub fn follow(&mut self) -> Decision {
        let (cancelled, chosen, flyout) = INPUT.with_borrow(|i| (i.close, i.chosen, i.flyout));
        // SAFETY: read-only window and GUI-thread queries, stale handles simply fail.
        let (front, native, visible) = unsafe {
            let front = GetForegroundWindow();
            let thread = GetWindowThreadProcessId(front, None);
            let mut gui = GUITHREADINFO {
                cbSize: size_of::<GUITHREADINFO>() as u32,
                ..Default::default()
            };
            let native = GetGUIThreadInfo(thread, &mut gui).is_ok()
                && (gui.flags & (GUI_INMENUMODE | GUI_POPUPMENUMODE | GUI_SYSTEMMENUMODE)).0 != 0;
            (front, native, IsWindowVisible(front).as_bool())
        };
        let popup = popup_menu_shown(HWND(flyout as *mut _));
        let menu = native || popup.is_some();
        self.covered = if popup == Some(Place::Under) { self.covered + 1 } else { 0 };
        let front_menu = is_menu(front);
        let front = front.0 as isize;
        let activated = self.seen && self.menu_front != Some(front) && front != self.return_to;
        let new = INPUT.with_borrow(|i| !i.before.contains(&front));
        // A window the menu opened (its app's settings, say) takes the overflow's place.
        let opened = visible && front != flyout && !front_menu && (activated || new);
        let done = opened || (self.seen && chosen);
        let mut decision = decide(cancelled || self.covered >= COVERED, menu, self.seen, self.started.elapsed() < STARTUP, done);
        self.seen |= menu;
        if menu {
            self.menu_front = Some(front);
        }
        if decision == Decision::Resume {
            // Windows may deny the foreground handback. Keep observing outside clicks/Escape
            // until focus really returns, rather than dismissing on a delayed deactivation.
            decision = handback(&mut self.resumed, front == flyout);
        }
        decision
    }
}

fn handback(attempted: &mut bool, focused: bool) -> Decision {
    if focused {
        Decision::Release
    } else if *attempted {
        Decision::Wait
    } else {
        *attempted = true;
        Decision::Resume
    }
}

/// `done`: the menu did something, so the overflow isn't needed any more.
fn decide(cancelled: bool, menu: bool, seen: bool, starting: bool, done: bool) -> Decision {
    if cancelled {
        Decision::Close
    } else if menu {
        Decision::Wait
    } else if done {
        Decision::Close
    } else if seen || !starting {
        Decision::Resume
    } else {
        Decision::Wait
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        for hook in [self.mouse.take(), self.keyboard.take()]
            .into_iter()
            .flatten()
        {
            // SAFETY: each hook belongs to this guard and its installing thread.
            let _ = unsafe { UnhookWindowsHookEx(hook) };
        }
        INPUT.with_borrow_mut(|i| *i = Input::default());
    }
}

unsafe extern "system" fn visible_window(window: HWND, data: LPARAM) -> BOOL {
    // SAFETY: caller passes a live Vec for this synchronous enumeration; no windows are changed.
    if unsafe { IsWindowVisible(window) }.as_bool() && !unsafe { IsIconic(window) }.as_bool() {
        unsafe { &mut *(data.0 as *mut Vec<isize>) }.push(window.0 as isize);
    }
    BOOL(1)
}

/// Whether a window of these class name, styles and extended styles looks like a menu: a Win32
/// menu, or a caption-less popup kept off the taskbar or on top (how WinForms, WPF, Qt and
/// Chromium draw theirs). An app's frameless main window has neither, so it is no menu.
fn menu_like(class: &[u16], style: WINDOW_STYLE, ex: WINDOW_EX_STYLE) -> bool {
    class.iter().copied().eq("#32768".encode_utf16())
        || (style.contains(WS_POPUP)
            && !style.contains(WS_CAPTION)
            && (ex.contains(WS_EX_TOOLWINDOW) || ex.contains(WS_EX_TOPMOST)))
}

fn class_name(window: HWND, buffer: &mut [u16; 128]) -> &[u16] {
    // SAFETY: read-only class lookup into a local buffer.
    let len = unsafe { GetClassNameW(window, buffer) }.max(0) as usize;
    &buffer[..len]
}

fn class_is(window: HWND, name: &str) -> bool {
    class_name(window, &mut [0; 128])
        .iter()
        .copied()
        .eq(name.encode_utf16())
}

/// Whether `window` is an icon's menu, or Glaze's own tray menu: see the module docs.
fn is_menu(window: HWND) -> bool {
    let (owner, before) =
        INPUT.with_borrow(|i| (i.owner, i.before.contains(&(window.0 as isize))));
    if before {
        return false;
    }
    let mut pid = 0;
    // SAFETY: read-only queries; a vanished window fails them and is no menu.
    let (style, ex, front) = unsafe {
        GetWindowThreadProcessId(window, Some(&mut pid));
        let mut front = 0;
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut front));
        (
            WINDOW_STYLE(GetWindowLongW(window, GWL_STYLE) as u32),
            WINDOW_EX_STYLE(GetWindowLongW(window, GWL_EXSTYLE) as u32),
            front,
        )
    };
    if pid == 0 {
        return false;
    }
    if pid == std::process::id() {
        return is_shell_tray_menu(window);
    }
    let mut class = [0; 128];
    let class = class_name(window, &mut class);
    // The engine's glass under a popup is never its menu.
    if class.iter().copied().eq("glaze.wallpaper.glass".encode_utf16()) {
        return false;
    }
    owner.is_none_or(|owner| owner == pid || front == pid) && menu_like(class, style, ex)
}

/// Where a menu is: `Under` is behind the overflow and partly covered by it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Free,
    Under,
}

/// The topmost menu window on screen now, if any (one taking the foreground or not: WinForms
/// keeps its app's hidden window in front).
fn popup_menu_shown(flyout: HWND) -> Option<Place> {
    struct Look {
        flyout: HWND,
        passed: bool,
        menu: Option<HWND>,
    }
    // Windows come from the top down.
    unsafe extern "system" fn shown(window: HWND, look: LPARAM) -> BOOL {
        // SAFETY: `look` is the caller's live struct for this synchronous enumeration.
        let look = unsafe { &mut *(look.0 as *mut Look) };
        if window == look.flyout {
            look.passed = true;
        } else if on_screen(window) && is_menu(window) {
            look.menu = Some(window);
            return BOOL(0);
        }
        BOOL(1)
    }
    let mut look = Look { flyout, passed: false, menu: None };
    // SAFETY: the callback writes only to `look`, which outlives the synchronous enumeration.
    let _ = unsafe { EnumWindows(Some(shown), LPARAM((&raw mut look) as isize)) };
    look.menu.map(|menu| if look.passed && overlap(menu, flyout) { Place::Under } else { Place::Free })
}

fn overlap(a: HWND, b: HWND) -> bool {
    let (mut ra, mut rb, mut both) = (RECT::default(), RECT::default(), RECT::default());
    // SAFETY: read-only queries into locals; a stale handle fails them.
    unsafe {
        GetWindowRect(a, &mut ra).is_ok()
            && GetWindowRect(b, &mut rb).is_ok()
            && IntersectRect(&mut both, &ra, &rb).as_bool()
    }
}

/// Visible, uncloaked and of some size.
fn on_screen(window: HWND) -> bool {
    let mut cloaked = 0u32;
    let mut rect = RECT::default();
    // SAFETY: read-only queries into locals; a stale handle fails them.
    unsafe {
        IsWindowVisible(window).as_bool()
            && GetWindowRect(window, &mut rect).is_ok()
            && rect.right > rect.left
            && rect.bottom > rect.top
            && (DwmGetWindowAttribute(
                window,
                DWMWA_CLOAKED,
                (&raw mut cloaked).cast(),
                size_of::<u32>() as u32,
            )
            .is_err()
                || cloaked == 0)
    }
}

fn is_shell_tray_menu(window: HWND) -> bool {
    if !class_is(window, "glaze.ui") {
        return false;
    }
    let mut title = [0u16; 64];
    // SAFETY: own-process popup's title, copied into a local buffer without sending messages.
    let len = unsafe { GetWindowTextW(window, &mut title) }.max(0) as usize;
    title[..len]
        .iter()
        .copied()
        .eq("Glaze commands".encode_utf16())
}

unsafe extern "system" fn mouse(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0
        && matches!(
            wp.0 as u32,
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_XBUTTONDOWN
        )
    {
        // SAFETY: a nonnegative low-level mouse callback carries a live MSLLHOOKSTRUCT.
        let point = unsafe { (*(lp.0 as *const MSLLHOOKSTRUCT)).pt };
        // SAFETY: read-only lookup at the event's point; no input is generated.
        let window = unsafe { GetAncestor(WindowFromPoint(point), GA_ROOT) };
        let ours = INPUT.with_borrow(|input| window.0 as isize == input.flyout);
        // A Win32 menu shown before the click (a submenu, its owner's) is still the menu.
        let inside = ours || class_is(window, "#32768") || is_menu(window);
        INPUT.with_borrow_mut(|input| {
            input.close |= !inside;
            input.chosen = inside && !ours;
        });
    }
    // SAFETY: observation only; preserve the original hook chain and every input event.
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

unsafe extern "system" fn keyboard(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 && matches!(wp.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN) {
        // SAFETY: a nonnegative low-level keyboard callback carries a live KBDLLHOOKSTRUCT.
        let key = unsafe { (*(lp.0 as *const KBDLLHOOKSTRUCT)).vkCode };
        INPUT.with_borrow_mut(|i| {
            i.close |= key == u32::from(VK_ESCAPE.0);
            i.chosen = key == u32::from(VK_RETURN.0);
        });
    }
    // SAFETY: observation only; Escape still reaches the app's menu.
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::w;

    thread_local! { static PROBE: RefCell<Option<Hold>> = const { RefCell::new(None) }; }
    thread_local! { static OBSERVED: RefCell<Vec<Decision>> = const { RefCell::new(Vec::new()) }; }

    unsafe extern "system" fn probe(window: HWND, _: u32, timer: usize, _: u32) {
        PROBE.with_borrow_mut(|hold| {
            OBSERVED.with_borrow_mut(|seen| seen.push(hold.as_mut().unwrap().follow()))
        });
        // SAFETY: this timer/menu belongs to the test thread; it never generates input.
        unsafe {
            let _ = KillTimer(Some(window), timer);
            let _ = EndMenu();
        }
    }

    /// Own test windows only. Run under the desktop lock; no mouse or keyboard is synthesized.
    #[test]
    #[ignore = "live native menu fixture; requires the desktop lock"]
    fn live_native_menu_with_a_visible_owner_stays_held_then_resumes() {
        // SAFETY: the fixture creates, shows and closes only its own window and native menu.
        unsafe {
            let owner = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                w!("STATIC"),
                w!("Glaze menu test"),
                WS_OVERLAPPEDWINDOW,
                -30000,
                -30000,
                160,
                100,
                None,
                None,
                None,
                None,
            )
            .unwrap();
            let _ = ShowWindow(owner, SW_SHOWNOACTIVATE);
            let _ = SetForegroundWindow(owner);
            let hold = Hold::new(HWND::default(), Some(std::process::id()), 0);
            assert!(
                hold.mouse.is_some() && hold.keyboard.is_some(),
                "temporary observers must install"
            );
            PROBE.with_borrow_mut(|probe| *probe = Some(hold));
            OBSERVED.with_borrow_mut(Vec::clear);
            let menu = CreatePopupMenu().unwrap();
            AppendMenuW(menu, MF_STRING, 1, w!("Fixture command")).unwrap();
            let timer = SetTimer(Some(owner), 1, 100, Some(probe));
            assert_ne!(timer, 0);
            let _ = TrackPopupMenu(menu, TPM_RETURNCMD, -30000, -30000, None, owner, None);
            let _ = KillTimer(Some(owner), timer);
            OBSERVED.with_borrow(|seen| assert_eq!(seen.as_slice(), &[Decision::Wait]));
            PROBE.with_borrow_mut(|probe| {
                assert_eq!(probe.as_mut().unwrap().follow(), Decision::Resume)
            });
            PROBE.with_borrow_mut(|probe| *probe = None);
            let _ = DestroyMenu(menu);
            let _ = DestroyWindow(owner);
        }
    }

    #[test]
    fn asynchronous_callback_keeps_the_hold_until_menu_start() {
        assert_eq!(decide(false, false, false, true, false), Decision::Wait);
        assert_eq!(decide(false, true, false, true, false), Decision::Wait);
        assert_eq!(decide(false, true, true, false, true), Decision::Wait);
    }

    #[test]
    fn denied_foreground_handback_keeps_observers_until_focus_really_returns() {
        let mut attempted = false;
        assert_eq!(handback(&mut attempted, false), Decision::Resume);
        assert_eq!(handback(&mut attempted, false), Decision::Wait);
        assert_eq!(handback(&mut attempted, true), Decision::Release);
    }

    #[test]
    fn apps_own_popup_menus_are_menus_but_windows_they_open_are_not() {
        let class = |name: &str| name.encode_utf16().collect::<Vec<_>>();
        let none = WINDOW_EX_STYLE(0);
        assert!(menu_like(&class("#32768"), WS_POPUP, none));
        // WinForms' ContextMenuStrip, WPF's ContextMenu, Qt's QMenu.
        assert!(menu_like(
            &class("WindowsForms10.Window.808.app.0.1"),
            WS_POPUP | WS_BORDER,
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST
        ));
        assert!(menu_like(&class("Popup"), WS_POPUP, WS_EX_TOPMOST));
        assert!(menu_like(&class("Qt5QWindowPopup"), WS_POPUP, WS_EX_TOOLWINDOW));
        // A frameless app window (Electron) and a settings window are what a menu opened.
        assert!(!menu_like(&class("Chrome_WidgetWin_1"), WS_POPUP | WS_THICKFRAME, none));
        assert!(!menu_like(&class("Settings"), WS_OVERLAPPEDWINDOW, WS_EX_TOPMOST));
    }

    #[test]
    fn menu_dismissal_resumes_but_an_opened_window_outside_click_or_escape_closes() {
        assert_eq!(decide(false, false, true, false, false), Decision::Resume);
        assert_eq!(decide(false, false, true, false, true), Decision::Close);
        assert_eq!(decide(true, true, true, false, false), Decision::Close);
        assert_eq!(decide(false, false, false, false, false), Decision::Resume);
    }
}
