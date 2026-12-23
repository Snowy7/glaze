//! The full-screen first run's windows. Every display fades to black behind plain "curtain"
//! windows, Studio covers the main display above everything while onboarding runs, and at the
//! end the main display fades to black again, Studio goes back to a normal window and the
//! curtains fade away to show it on the desktop.
//!
//! Curtains are layered GDI windows with a black class brush: no drawing of our own, and DWM
//! does the fading. They never take focus and are gone when onboarding ends.

use std::time::{Duration, Instant};

use glaze_desktop::Monitor;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{BLACK_BRUSH, ClientToScreen, GetStockObject, HBRUSH};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GW_HWNDPREV, GWL_EXSTYLE,
    GetClientRect, GetWindow, GetWindowLongW, GetWindowRect, HWND_NOTOPMOST, HWND_TOPMOST, LWA_ALPHA, MSG, PM_REMOVE, PeekMessageW, RegisterClassW, SW_SHOWNOACTIVATE,
    SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetLayeredWindowAttributes, SetWindowPos, ShowWindow,
    TranslateMessage, WNDCLASSW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_POPUP,
};
use windows::core::w;

const FADE_IN: Duration = Duration::from_millis(450);
const COVER: Duration = Duration::from_millis(280);
const FADE_OUT: Duration = Duration::from_millis(500);

/// An onboarding in progress: one curtain per display, `main` the one under Studio.
pub struct Session {
    curtains: Vec<HWND>,
    main: usize,
}

impl Session {
    /// Fades every display to black, then places `studio` over the main display, topmost and
    /// square-cornered. Studio's first frame is near-black too, so nothing flashes.
    pub fn begin(studio: HWND, monitors: &[Monitor]) -> Self {
        let curtains: Vec<HWND> = monitors.iter().filter_map(curtain).collect();
        let main = monitors.iter().position(|m| m.primary).unwrap_or(0).min(curtains.len().saturating_sub(1));
        fade(&curtains, 0.0, 1.0, FADE_IN);
        if let Some(m) = monitors.get(main) {
            let r = m.rect;
            // SAFETY: our own window; documented, correctly sized DWM attributes.
            unsafe {
                let _ = SetWindowPos(studio, Some(HWND_TOPMOST), r.x, r.y, r.width, r.height, SWP_NOACTIVATE);
                let (left, top, right, bottom) = frame(studio);
                let (width, height) = (r.width + left + right, r.height + top + bottom);
                let _ = SetWindowPos(studio, None, r.x - left, r.y - top, width, height, SWP_NOACTIVATE | SWP_NOZORDER);
                let corner = DWMWCP_DONOTROUND;
                let _ = DwmSetWindowAttribute(studio, DWMWA_WINDOW_CORNER_PREFERENCE, (&raw const corner).cast(), size_of_val(&corner) as u32);
                // DWMWA_COLOR_NONE: no 1 px border around the full-screen window.
                let none = COLORREF(0xFFFF_FFFE);
                let _ = DwmSetWindowAttribute(studio, DWMWA_BORDER_COLOR, (&raw const none).cast(), size_of::<COLORREF>() as u32);
            }
        }
        Self { curtains, main }
    }

    /// Keeps `studio` above its own curtain. Windows may size the window but refuse the
    /// "topmost" half of that same call to a program that isn't in front, and the black curtain
    /// then covers the first run for good. Asked after every frame; a few reads while all is well.
    pub fn keep_front(&self, studio: HWND) {
        let Some(&curtain) = self.curtains.get(self.main) else { return };
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        // SAFETY: a style read and z-order only, both of our own windows.
        unsafe {
            if GetWindowLongW(studio, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0 && !covers(curtain, studio) {
                return;
            }
            let _ = SetWindowPos(studio, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
            // Refused again: the curtain goes under Studio instead, wherever that is.
            if covers(curtain, studio) {
                let _ = SetWindowPos(curtain, Some(studio), 0, 0, 0, 0, flags);
            }
        }
    }

    /// Fades the main display to black over Studio and returns Studio to a normal window at
    /// `bounds`; [`Session::reveal`] then shows the desktop again.
    pub fn cover(&self, studio: HWND, bounds: (i32, i32, i32, i32)) {
        let main: Vec<HWND> = self.curtains.get(self.main).copied().into_iter().collect();
        set_alpha(&main, 0.0);
        // SAFETY: our own windows; z-order and placement only.
        unsafe {
            for &curtain in &main {
                let _ = SetWindowPos(curtain, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
        fade(&main, 0.0, 1.0, COVER);
        // SAFETY: our own window.
        unsafe {
            let _ = SetWindowPos(studio, Some(HWND_NOTOPMOST), bounds.0, bounds.1, bounds.2, bounds.3, SWP_NOACTIVATE);
        }
        crate::panel::round_window(studio);
    }

    /// Fades every curtain away, showing the desktop with Studio on it, and closes them.
    pub fn reveal(self) {
        fade(&self.curtains, 1.0, 0.0, FADE_OUT);
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        for &curtain in &self.curtains {
            // SAFETY: windows this session created on this thread.
            let _ = unsafe { DestroyWindow(curtain) };
        }
    }
}

/// How far a window reaches past what it shows, on each side: the frame it is sized by, which
/// nobody sees. Without it the black curtain would show along the edges of a full screen.
fn frame(window: HWND) -> (i32, i32, i32, i32) {
    let (mut outer, mut inner, mut at) = (RECT::default(), RECT::default(), POINT::default());
    // SAFETY: reads of our own window into locals.
    let read = unsafe {
        GetWindowRect(window, &mut outer).is_ok() && GetClientRect(window, &mut inner).is_ok() && ClientToScreen(window, &mut at).as_bool()
    };
    if !read {
        return (0, 0, 0, 0);
    }
    (at.x - outer.left, at.y - outer.top, outer.right - at.x - inner.right, outer.bottom - at.y - inner.bottom)
}

/// Whether `above` is somewhere above `window`.
fn covers(above: HWND, window: HWND) -> bool {
    // SAFETY: reads of the window order; a window that just went away ends the walk.
    let up = |window| unsafe { GetWindow(window, GW_HWNDPREV) }.ok();
    std::iter::successors(up(window), |&window| up(window)).any(|window| window == above)
}

unsafe extern "system" fn curtain_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    // SAFETY: the default handling for a window that only paints its black class brush.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// A black, click-through-free, never-activated window over `monitor`, fully transparent.
fn curtain(monitor: &Monitor) -> Option<HWND> {
    let r = monitor.rect;
    // SAFETY: registering a plain class (a second registration fails harmlessly) and creating
    // a popup owned by this thread.
    unsafe {
        let instance = GetModuleHandleW(None).ok()?;
        let class = WNDCLASSW {
            lpfnWndProc: Some(curtain_proc),
            hInstance: instance.into(),
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            lpszClassName: w!("glaze.studio.curtain"),
            ..Default::default()
        };
        RegisterClassW(&class);
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            w!("glaze.studio.curtain"),
            w!(""),
            WS_POPUP,
            r.x,
            r.y,
            r.width,
            r.height,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .ok()?;
        let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 0, LWA_ALPHA);
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        Some(hwnd)
    }
}

fn set_alpha(curtains: &[HWND], alpha: f32) {
    let alpha = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
    for &curtain in curtains {
        // SAFETY: our own layered windows.
        let _ = unsafe { SetLayeredWindowAttributes(curtain, COLORREF(0), alpha, LWA_ALPHA) };
    }
}

/// Eases the curtains from `from` to `to` opacity over `length`, keeping this thread's windows
/// answering (they paint their brush) while it runs. Short, and only at onboarding's edges.
fn fade(curtains: &[HWND], from: f32, to: f32, length: Duration) {
    let start = Instant::now();
    loop {
        let x = (start.elapsed().as_secs_f32() / length.as_secs_f32()).min(1.0);
        let eased = x * x * (3.0 - 2.0 * x);
        set_alpha(curtains, from + (to - from) * eased);
        let mut msg = MSG::default();
        // SAFETY: the standard pump on the thread that owns these windows.
        unsafe {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if x >= 1.0 {
            break;
        }
        use windows::Win32::UI::WindowsAndMessaging::{MsgWaitForMultipleObjectsEx, MWMO_INPUTAVAILABLE, QS_ALLINPUT};
        // SAFETY: wait only on this thread’s input, up to the next fade frame.
        unsafe { let _ = MsgWaitForMultipleObjectsEx(None, 12, QS_ALLINPUT, MWMO_INPUTAVAILABLE); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn studio_comes_back_above_its_curtain() {
        let rect = glaze_desktop::Rect { x: 0, y: 0, width: 1, height: 1 };
        let dot = Monitor { device: String::new(), rect, work: rect, dpi: 96, primary: true };
        // Two transparent dots: one stands in for Studio, below the other as in the failure.
        let studio = curtain(&dot).unwrap();
        let session = Session { curtains: vec![curtain(&dot).unwrap()], main: 0 };
        // SAFETY: windows this test created on this thread.
        unsafe {
            SetWindowPos(studio, Some(HWND_NOTOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE).unwrap();
            assert!(covers(session.curtains[0], studio));
            session.keep_front(studio);
            assert!(!covers(session.curtains[0], studio));
            let _ = DestroyWindow(studio);
        }
    }
}
