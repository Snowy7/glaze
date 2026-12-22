//! Edit mode: Studio edits the real desktop. Windows' own Minimize All clears the desktop,
//! Studio becomes the docked panel above it, and a keyboard hook keeps Alt+Tab, Alt+Esc,
//! Ctrl+Esc and the Windows key from leaving until Done or Esc. Leaving restores Studio's
//! window where it was and Undo Minimize All brings the other windows back as Windows left
//! them (snapped and maximized windows included).
//!
//! Ctrl+Alt+Del and Ctrl+Shift+Esc are never blocked. The hook belongs to Studio's process, so
//! if Studio ends, Windows drops it; dropping a [`Session`] also unhooks and restores windows.

use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_CONTROL, VK_ESCAPE, VK_LWIN, VK_RWIN, VK_TAB};
use windows::Win32::UI::Shell::{DefSubclassProc, IShellDispatch, RemoveWindowSubclass, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetWindowPlacement, HC_ACTION, HHOOK, HWND_NOTOPMOST, HWND_TOPMOST,
    KBDLLHOOKSTRUCT, LLKHF_ALTDOWN, MINMAXINFO, SW_HIDE, SW_SHOW,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetForegroundWindow, SetWindowPlacement, SetWindowPos,
    SetWindowsHookExW, ShowWindow, UnhookWindowsHookEx, WH_KEYBOARD_LL,
    WINDOWPLACEMENT, WM_GETMINMAXINFO,
};

/// While true, the keyboard hook swallows the keys that would leave edit mode.
static LOCKED: AtomicBool = AtomicBool::new(false);
/// The docked panel's minimum width in physical pixels, for the window subclass.
static MIN_WIDTH: AtomicI32 = AtomicI32::new(360);
const SUBCLASS: usize = 0x6D_6564; // "med"
/// Explorer minimizes asynchronously; Studio shows itself only after that has happened.
const SETTLE: Duration = Duration::from_millis(320);

/// An edit-mode session: what to give back when it ends.
pub struct Session {
    window: HWND,
    placement: WINDOWPLACEMENT,
    hook: Option<HHOOK>,
    show_at: Option<Instant>,
    minimized: std::sync::mpsc::Receiver<bool>,
    restore: Option<std::sync::mpsc::Sender<()>>,
    restored: std::sync::mpsc::Receiver<()>,
}

impl Session {
    /// Clears the desktop and turns Studio's window into the docked panel at `bounds`.
    pub fn enter(window: HWND, bounds: (i32, i32, i32, i32), thread: u32) -> Self {
        glaze_telemetry::used(glaze_telemetry::Feature::EditMode);
        let mut placement = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() };
        // SAFETY: our own window; `placement` is a correctly sized out-parameter.
        let _ = unsafe { GetWindowPlacement(window, &mut placement) };
        MIN_WIDTH.store(bounds.2.min(360), Ordering::Relaxed);
        // SAFETY: hiding our own window so Minimize All leaves it alone; the subclass only
        // lowers WM_GETMINMAXINFO's minimum and is removed in `Drop`.
        unsafe {
            let _ = ShowWindow(window, SW_HIDE);
            let _ = SetWindowSubclass(window, Some(min_size), SUBCLASS, 0);
        }
        let (ready, minimized) = std::sync::mpsc::channel();
        let (restore, leave) = std::sync::mpsc::channel();
        let (finished, restored) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            // Keep rapid exit/re-entry in order, even when Explorer is still answering.
            static SESSIONS: std::sync::Mutex<()> = std::sync::Mutex::new(());
            let _guard = SESSIONS.lock().unwrap_or_else(|e| e.into_inner());
            if leave.try_recv().is_ok() { return; }
            let ok = minimize_all(true);
            let _ = ready.send(ok);
            crate::wake(thread);
            if ok {
                let _ = leave.recv();
                minimize_all(false);
            }
            let _ = finished.send(());
        });
        // SAFETY: our own window, still hidden while Explorer starts minimizing.
        unsafe {
            let _ = SetWindowPos(window, Some(HWND_TOPMOST), bounds.0, bounds.1, bounds.2, bounds.3, SWP_NOACTIVATE);
        }
        Self { window, placement, hook: None, show_at: Some(Instant::now() + Duration::from_millis(800)),
            minimized, restore: Some(restore), restored }
    }

    pub fn deadline(&self) -> Option<Instant> { self.show_at }

    /// The normal pump keeps processing input. A hung Explorer cannot keep Studio hidden.
    pub fn tick(&mut self) {
        if let Ok(ok) = self.minimized.try_recv() {
            self.show_at = Some(if ok { Instant::now() + SETTLE } else { Instant::now() });
        }
        if !self.show_at.is_some_and(|when| when <= Instant::now()) { return; }
        self.show_at = None;
        // SAFETY: the window belongs to this thread, which pumps the hook until Drop.
        unsafe {
            let _ = ShowWindow(self.window, SW_SHOW);
            let _ = SetForegroundWindow(self.window);
            if self.hook.is_none() {
                LOCKED.store(true, Ordering::Relaxed);
                self.hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(keys), None, 0)
                    .inspect_err(|e| log::warn!("edit mode: keyboard lock unavailable: {e}")).ok();
            }
        }
        crate::panel::round_window(self.window);
    }

    /// Puts Studio's window back where it was and brings the other windows back.
    pub fn exit(mut self, closing: bool) {
        // SAFETY: our own window; the placement was read from it when the session began.
        unsafe {
            let _ = SetWindowPos(self.window, Some(HWND_NOTOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            let _ = SetWindowPlacement(self.window, &self.placement);
        }
        crate::panel::round_window(self.window);
        if let Some(restore) = self.restore.take() { let _ = restore.send(()); }
        if closing {
            let _ = self.restored.recv_timeout(Duration::from_millis(350));
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        LOCKED.store(false, Ordering::Relaxed);
        // SAFETY: the hook and subclass this session installed on this thread.
        unsafe {
            if let Some(hook) = self.hook.take() {
                let _ = UnhookWindowsHookEx(hook);
            }
            let _ = RemoveWindowSubclass(self.window, Some(min_size), SUBCLASS);
        }
        if let Some(restore) = self.restore.take() { let _ = restore.send(()); }
        // SAFETY: our own window back in front.
        let _ = unsafe { SetForegroundWindow(self.window) };
    }
}

/// Windows' Minimize All (`true`) or Undo Minimize All (`false`), through the Shell object.
fn minimize_all(minimize: bool) -> bool {
    // SAFETY: a fresh STA per call. Drop the shell object before leaving COM.
    unsafe {
        if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() { return false; }
        let shell: windows::core::Result<IShellDispatch> =
            CoCreateInstance(&windows::Win32::UI::Shell::Shell, None, CLSCTX_INPROC_SERVER);
        let result = shell.and_then(|shell| if minimize { shell.MinimizeAll() } else { shell.UndoMinimizeALL() });
        windows::Win32::System::Com::CoUninitialize();
        result.inspect_err(|e| log::warn!("edit mode: minimize all ({minimize}): {e}")).is_ok()
    }
}

/// Swallows Alt+Tab, Alt+Esc, Ctrl+Esc and the Windows keys while edit mode is locked.
unsafe extern "system" fn keys(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 && LOCKED.load(Ordering::Relaxed) {
        // SAFETY: for HC_ACTION, lparam points at this event's KBDLLHOOKSTRUCT.
        let key = unsafe { &*(lparam.0 as *const KBDLLHOOKSTRUCT) };
        let vk = key.vkCode as u16;
        let alt = key.flags.contains(LLKHF_ALTDOWN);
        // SAFETY: a plain key-state query.
        let ctrl = unsafe { GetAsyncKeyState(i32::from(VK_CONTROL.0)) } < 0;
        if vk == VK_LWIN.0 || vk == VK_RWIN.0 || (alt && (vk == VK_TAB.0 || vk == VK_ESCAPE.0)) || (ctrl && !alt && vk == VK_ESCAPE.0) {
            return LRESULT(1);
        }
    }
    // SAFETY: passing the event on, as every hook must.
    unsafe { CallNextHookEx(None, code, wparam, lparam) }
}

/// The window's own minimum stays for the full window; the panel may be narrower.
unsafe extern "system" fn min_size(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM, _: usize, _: usize) -> LRESULT {
    // SAFETY: forwarding to the original procedure, then adjusting its MINMAXINFO answer.
    unsafe {
        let result = DefSubclassProc(hwnd, msg, wparam, lparam);
        if msg == WM_GETMINMAXINFO {
            let info = &mut *(lparam.0 as *mut MINMAXINFO);
            info.ptMinTrackSize.x = MIN_WIDTH.load(Ordering::Relaxed);
            info.ptMinTrackSize.y = 160;
        }
        result
    }
}
