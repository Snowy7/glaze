//! One native underlay window directly beneath an app's layered surface, for hardware-accelerated
//! video or GPU content shown through [`glaze_ui::el::native`].
use anyhow::{Context, Result};
use glaze_ui::Rect;
use windows::{
    Win32::{
        Foundation::{ERROR_CLASS_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, WPARAM},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, GWL_EXSTYLE, GetWindowLongPtrW,
            HTTRANSPARENT, HWND_NOTOPMOST, HWND_TOPMOST, MA_NOACTIVATE, RegisterClassExW, SW_HIDE,
            SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowPos, ShowWindow,
            WINDOW_EX_STYLE, WM_MOUSEACTIVATE, WM_NCHITTEST, WNDCLASSEXW, WS_EX_NOACTIVATE,
            WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
            WS_POPUP,
        },
    },
    core::w,
};

/// A native GPU/video layer placed directly under an [`el::native`](glaze_ui::el::native)
/// rectangle in an app window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Underlay {
    /// Window handle to attach a DirectComposition target or swap chain to.
    pub hwnd: HWND,
    /// Visible client rectangle in device pixels.
    pub rect: Rect,
    /// Whole client area in device pixels.
    pub window: (u32, u32),
    /// Window corner radius in device pixels (0 when maximized or fullscreen).
    pub radius: f32,
}

#[derive(Default)]
pub(crate) struct Layer {
    hwnd: Option<HWND>,
    rect: Option<Rect>,
    origin: (i32, i32),
    visible: bool,
    reported: Option<Underlay>,
}

impl Layer {
    /// The live underlay handle while visible.
    pub(crate) fn hwnd(&self) -> Option<HWND> {
        self.hwnd.filter(|_| self.visible)
    }

    /// Places, resizes or hides the underlay for `rect` (client device px). Returns
    /// `Some(next)` only when the app's view of the underlay changed (handle, size, clip, or
    /// visibility) — never on a pure window move.
    pub(crate) fn sync(
        &mut self,
        client: HWND,
        origin: (i32, i32),
        window: (u32, u32),
        radius: f32,
        shown: bool,
        rect: Option<Rect>,
    ) -> Result<Option<Option<Underlay>>> {
        let clamped = rect.filter(|_| shown).and_then(|r| clamp(r, window));
        let Some(clamped) = clamped else {
            self.hide();
            self.rect = None;
            return Ok(self.report(None));
        };
        let hwnd = match self.hwnd {
            Some(hwnd) => hwnd,
            None => {
                let hwnd = create_window(client)?;
                self.hwnd = Some(hwnd);
                hwnd
            }
        };
        let x = origin.0 + clamped.left as i32;
        let y = origin.1 + clamped.top as i32;
        let w = clamped.width() as i32;
        let h = clamped.height() as i32;
        // SAFETY: both handles belong to this UI thread; z-order puts the underlay directly
        // beneath `client` without activating it.
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                Some(client),
                x,
                y,
                w,
                h,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
        }
        self.origin = origin;
        self.rect = Some(clamped);
        self.visible = true;
        Ok(self.report(Some(Underlay {
            hwnd,
            rect: clamped,
            window,
            radius,
        })))
    }

    /// Repositions a visible underlay during a pure window move, keeping it directly below
    /// `client` without resizing or notifying the model.
    pub(crate) fn follow_move(&mut self, client: HWND, origin: (i32, i32)) {
        if !self.visible {
            return;
        }
        let (Some(hwnd), Some(rect)) = (self.hwnd, self.rect) else {
            return;
        };
        let x = origin.0 + rect.left as i32;
        let y = origin.1 + rect.top as i32;
        // SAFETY: both handles belong to this UI thread; pure move + z-order follow.
        unsafe {
            let _ = SetWindowPos(
                hwnd,
                Some(client),
                x,
                y,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
        self.origin = origin;
    }

    /// Keeps the underlay directly below `client` (e.g. after frost restacking).
    pub(crate) fn restack(&self, client: HWND) {
        if let Some(hwnd) = self.hwnd() {
            // SAFETY: both handles belong to this UI thread; z-order only.
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    Some(client),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }

    /// Moves both `client` and its underlay into or out of the topmost band together.
    pub(crate) fn set_topmost(&self, client: HWND, topmost: bool) {
        let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
        // SAFETY: both handles belong to this UI thread.
        unsafe {
            if topmost {
                let _ = SetWindowPos(client, Some(HWND_TOPMOST), 0, 0, 0, 0, flags);
                if let Some(hwnd) = self.hwnd {
                    let _ = SetWindowPos(hwnd, Some(client), 0, 0, 0, 0, flags);
                }
            } else {
                if let Some(hwnd) = self.hwnd {
                    let _ = SetWindowPos(hwnd, Some(HWND_NOTOPMOST), 0, 0, 0, 0, flags);
                }
                let _ = SetWindowPos(client, Some(HWND_NOTOPMOST), 0, 0, 0, 0, flags);
                if let Some(hwnd) = self.hwnd() {
                    let _ = SetWindowPos(hwnd, Some(client), 0, 0, 0, 0, flags);
                }
            }
        }
    }

    fn hide(&mut self) {
        if self.visible
            && let Some(hwnd) = self.hwnd
        {
            // SAFETY: our own underlay window on this UI thread.
            let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
        }
        self.visible = false;
    }

    fn report(&mut self, next: Option<Underlay>) -> Option<Option<Underlay>> {
        if self.reported == next {
            return None;
        }
        self.reported = next;
        Some(next)
    }
}

impl Drop for Layer {
    fn drop(&mut self) {
        if let Some(hwnd) = self.hwnd.take() {
            // SAFETY: destroyed on the UI thread that created it.
            let _ = unsafe { DestroyWindow(hwnd) };
        }
    }
}

/// Clips `rect` to `window` and snaps to whole device pixels; `None` when empty.
fn clamp(rect: Rect, (w, h): (u32, u32)) -> Option<Rect> {
    let left = rect.left.round().clamp(0.0, w as f32);
    let top = rect.top.round().clamp(0.0, h as f32);
    let right = rect.right.round().clamp(left, w as f32);
    let bottom = rect.bottom.round().clamp(top, h as f32);
    if right - left < 1.0 || bottom - top < 1.0 {
        return None;
    }
    Some(Rect {
        left,
        top,
        right,
        bottom,
    })
}

fn create_window(client: HWND) -> Result<HWND> {
    let class_name = w!("glaze.app.underlay");
    // SAFETY: static window procedure and plain Win32 creation on this UI thread.
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: class_name,
            ..Default::default()
        };
        if RegisterClassExW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return Err(windows::core::Error::from_thread()).context("registering underlay class");
        }
        let topmost = WINDOW_EX_STYLE(GetWindowLongPtrW(client, GWL_EXSTYLE) as u32)
            .contains(WS_EX_TOPMOST);
        let mut ex = WS_EX_NOREDIRECTIONBITMAP
            | WS_EX_TRANSPARENT
            | WS_EX_NOACTIVATE
            | WS_EX_TOOLWINDOW;
        if topmost {
            ex |= WS_EX_TOPMOST;
        }
        CreateWindowExW(
            ex,
            class_name,
            w!(""),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(instance.into()),
            None,
        )
        .context("creating underlay window")
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        // SAFETY: forwards unhandled messages for this window.
        _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamp_snaps_and_rejects_empty_rects() {
        assert_eq!(
            clamp(Rect::new(-10.4, 2.6, 500.0, 400.0), (400, 300)),
            Some(Rect {
                left: 0.0,
                top: 3.0,
                right: 400.0,
                bottom: 300.0
            })
        );
        assert_eq!(clamp(Rect::new(10.0, 10.0, 0.2, 50.0), (400, 300)), None);
        assert_eq!(clamp(Rect::new(500.0, 10.0, 50.0, 50.0), (400, 300)), None);
    }

    #[test]
    fn report_suppresses_duplicate_geometry_updates() {
        let mut layer = Layer::default();
        let a = Underlay {
            hwnd: HWND::default(),
            rect: Rect::new(0.0, 0.0, 640.0, 360.0),
            window: (640, 360),
            radius: 12.0,
        };
        assert_eq!(layer.report(Some(a)), Some(Some(a)));
        assert_eq!(layer.report(Some(a)), None);
        assert_eq!(layer.report(None), Some(None));
        assert_eq!(layer.report(None), None);
    }
}
