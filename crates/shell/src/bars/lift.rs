//! Small floating bars of other programs (a dictation bar, a recorder's controls) keep clear of
//! the space the dock holds. A dock that hides holds none, so they sit where it comes back: they
//! move beside it while it shows, and return once it hides or Glaze ends.

use glaze_bars::appbar::Edge;
use glaze_desktop::Rect;
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::BOOL;

/// The windows moved for a dock that shows. Dropping it puts back those still where it left them.
pub(super) struct Lifted(Vec<Moved>);

struct Moved {
    window: HWND,
    from: Rect,
    to: Rect,
}

impl Lifted {
    /// Moves the small floating bars out of `dock`, which holds `edge` of `monitor`.
    pub fn clear(dock: Rect, edge: Edge, monitor: Rect) -> Self {
        let mut found: Vec<(HWND, Rect)> = Vec::new();
        // SAFETY: the callback runs inside this call and gets `found` alone.
        let _ = unsafe { EnumWindows(Some(collect), LPARAM((&raw mut found) as isize)) };
        Self(
            found
                .into_iter()
                .filter_map(|(window, from)| {
                    let to = beside(from, dock, edge, monitor)?;
                    place(window, to);
                    Some(Moved { window, from, to })
                })
                .collect(),
        )
    }
}

impl Drop for Lifted {
    fn drop(&mut self) {
        for moved in &self.0 {
            // Moved again by its program or the person: that is its place now. One still at `from`
            // may be a busy program that hasn't got to the move yet; this one comes after it.
            if rect(moved.window).is_some_and(|now| now == moved.to || now == moved.from) {
                place(moved.window, moved.from);
            }
        }
    }
}

/// Where `window` goes to be clear of `dock`. None for one that already is, for one of another
/// display, and for anything larger than a bar or a small card.
fn beside(window: Rect, dock: Rect, edge: Edge, monitor: Rect) -> Option<Rect> {
    let overlaps = window.x < dock.x + dock.width
        && dock.x < window.x + window.width
        && window.y < dock.y + dock.height
        && dock.y < window.y + window.height;
    let small = window.width * 2 <= monitor.width && window.height * 4 <= monitor.height;
    let center = (window.x + window.width / 2, window.y + window.height / 2);
    let here = (monitor.x..monitor.x + monitor.width).contains(&center.0)
        && (monitor.y..monitor.y + monitor.height).contains(&center.1);
    (overlaps && small && here).then(|| match edge {
        Edge::Top => Rect { y: dock.y + dock.height, ..window },
        Edge::Bottom => Rect { y: dock.y - window.height, ..window },
        Edge::Left => Rect { x: dock.x + dock.width, ..window },
        Edge::Right => Rect { x: dock.x - window.width, ..window },
    })
}

fn rect(window: HWND) -> Option<Rect> {
    let mut rect = RECT::default();
    // SAFETY: a read-only query; a window that is gone fails it.
    unsafe { GetWindowRect(window, &mut rect) }.ok()?;
    Some(rect.into())
}

fn place(window: HWND, to: Rect) {
    // SAFETY: only its position changes, asynchronously: a program that hangs isn't waited for.
    // One that runs as administrator refuses, and stays where it is.
    let _ = unsafe {
        SetWindowPos(window, None, to.x, to.y, 0, 0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS)
    };
}

unsafe extern "system" fn collect(window: HWND, found: LPARAM) -> BOOL {
    // SAFETY: read-only queries, and `found` is the vector `clear` waits with.
    unsafe {
        let ex = GetWindowLongPtrW(window, GWL_EXSTYLE) as u32;
        let floats = IsWindowVisible(window).as_bool()
            && super::maximized::topmost_overlay(ex, GetWindowLongPtrW(window, GWL_STYLE) as u32)
            // One with an owner on the screen is a menu or a tip of a window that stays. .NET gives
            // a bar without a taskbar button an owner of its own that nobody sees.
            && !GetWindow(window, GW_OWNER).is_ok_and(|owner| IsWindowVisible(owner).as_bool());
        if !floats {
            return true.into();
        }
        let mut pid = 0;
        GetWindowThreadProcessId(window, Some(&mut pid));
        let class = glaze_bars::apps::class_name(window);
        let menu = matches!(class.as_str(), "#32768" | "tooltips_class32");
        if pid == std::process::id() || class.starts_with("glaze.") || menu || super::maximized::system_ui(&class) {
            return true.into();
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(window, DWMWA_CLOAKED, (&raw mut cloaked).cast(), size_of_val(&cloaked) as u32);
        if cloaked == 0
            && let Some(rect) = rect(window)
        {
            (*(found.0 as *mut Vec<(HWND, Rect)>)).push((window, rect));
        }
        true.into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn at(x: i32, y: i32, width: i32, height: i32) -> Rect {
        Rect { x, y, width, height }
    }

    #[test]
    fn a_dictation_bar_moves_over_the_dock_and_a_big_overlay_stays() {
        let monitor = at(0, 0, 2560, 1440);
        let dock = at(900, 1370, 760, 70);
        let clear = |window| beside(window, dock, Edge::Bottom, monitor);
        assert_eq!(clear(at(1180, 1378, 200, 60)), Some(at(1180, 1310, 200, 60)));
        assert_eq!(clear(at(1180, 1300, 200, 60)), None, "above it already");
        assert_eq!(clear(at(40, 1378, 200, 60)), None, "beside it");
        assert_eq!(clear(monitor), None, "a game's overlay");
        assert_eq!(beside(at(0, 700, 60, 60), at(0, 500, 70, 400), Edge::Left, monitor), Some(at(70, 700, 60, 60)));
    }
}
