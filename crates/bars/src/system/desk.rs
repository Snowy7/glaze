//! Showing the desktop and bringing the windows back, where Explorer isn't there to do it.

use std::sync::{Mutex, PoisonError};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    GetShellWindow, IsIconic, SC_RESTORE, SMTO_ABORTIFHUNG, SW_SHOWMINNOACTIVE, SendMessageTimeoutW,
    SetForegroundWindow, ShowWindowAsync, WM_SYSCOMMAND,
};

use super::{activate, hwnd};
use crate::apps;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Desk {
    /// Win+D: every window away, or all of them back.
    Toggle,
    /// Win+M.
    Clear,
    /// Win+Shift+M.
    Back,
    /// Win+Home: every window but the one in front away, or back.
    Others,
}

/// The windows that were put away, the topmost first.
static AWAY: Mutex<Vec<isize>> = Mutex::new(Vec::new());

pub fn desk(what: Desk) {
    let mut open = apps::open_windows();
    let mut away = AWAY.lock().unwrap_or_else(PoisonError::into_inner);
    let front = if what == Desk::Others && !open.is_empty() { Some(open.remove(0)) } else { None };
    if what == Desk::Back || (open.is_empty() && what != Desk::Clear) {
        bring_back(std::mem::take(&mut *away), front);
        return;
    }
    for &window in &open {
        // SAFETY: asks another window's thread; a stale handle just fails.
        let _ = unsafe { ShowWindowAsync(window, SW_SHOWMINNOACTIVE) };
    }
    away.retain(|old| !open.iter().any(|w| w.0 as isize == *old));
    away.splice(0..0, open.iter().map(|w| w.0 as isize));
    if front.is_none() {
        // SAFETY: no preconditions; without a desktop it does nothing.
        let _ = unsafe { SetForegroundWindow(GetShellWindow()) };
    }
}

/// From the lowest up, as each comes back in front of the others; `front` stays there.
fn bring_back(windows: Vec<isize>, front: Option<HWND>) {
    let Some(top) = front.map(|w| w.0 as isize).or(windows.first().copied()) else { return };
    let bring = move || {
        for &window in windows.iter().rev().filter(|w| **w != top) {
            // One after the other, or the last to answer is in front.
            // SAFETY: what `activate` sends; a window that hangs is given up on, a stale one fails.
            unsafe {
                if IsIconic(hwnd(window)).as_bool() {
                    let restore = WPARAM(SC_RESTORE as usize);
                    SendMessageTimeoutW(hwnd(window), WM_SYSCOMMAND, restore, LPARAM(0), SMTO_ABORTIFHUNG, 500, None);
                }
            }
        }
        activate(hwnd(top));
    };
    if let Err(e) = std::thread::Builder::new().name("windows-back".into()).spawn(bring) {
        log::warn!("bringing the windows back: {e}");
    }
}
