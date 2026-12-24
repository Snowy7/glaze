//! Which displays a window fills, and a trailing visibility debounce.
use glaze_desktop::Rect;
use std::time::{Duration, Instant};
use windows::Win32::{
    Foundation::{HWND, RECT},
    Graphics::{
        Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute},
        Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow},
    },
    UI::WindowsAndMessaging::*,
};

const DELAY: Duration = Duration::from_millis(150);

#[derive(Clone, Copy, Default)]
struct Facts {
    minimized: bool,
    visible: bool,
    tool: bool,
    owned: bool,
    cloaked: bool,
    ours: bool,
    system_ui: bool,
    overlay: bool,
}

fn normal_app(f: Facts) -> bool {
    f.visible
        && !f.minimized
        && !f.tool
        && !f.owned
        && !f.cloaked
        && !f.ours
        && !f.system_ui
        && !f.overlay
}

pub(super) fn system_ui(class: &str) -> bool {
    matches!(
        class,
        "XamlExplorerHostIslandWindow"
            | "MultitaskingViewFrame"
            | "ForegroundStaging"
            | "Windows.UI.Core.CoreWindow"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "Progman"
            | "WorkerW"
            | "IME"
            | "Default IME"
            | "MSCTFIME UI"
            | "CiceroUIWndFrame"
            | "CEF-OSC-WIDGET"
    )
}

pub(super) fn topmost_overlay(ex: u32, style: u32) -> bool {
    // A regular always-on-top app still participates; captionless utility overlays do not.
    ex & WS_EX_TOPMOST.0 != 0 && ex & WS_EX_APPWINDOW.0 == 0 && style & WS_CAPTION.0 != WS_CAPTION.0
}

/// What a window that fills a display means for the bars there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fill {
    /// It is maximized: it ends where the space the bars hold begins.
    Maximized,
    /// It covers the whole display (a video, a game), whether it has the focus or not.
    FullScreen,
}

/// The windows that fill a display, the topmost first. A smaller window in front of one changes
/// nothing: the display stays filled until that window itself is restored, minimized or closed.
#[derive(Default)]
pub struct Filled(Vec<(Rect, Fill)>);

impl Filled {
    /// `full_screen` are the windows that were seen in front in full screen; those that no longer
    /// are leave the list. No other window counts as one, however large: a program's invisible
    /// overlay must never take the bars away.
    pub fn read(full_screen: &mut Vec<isize>) -> Self {
        let mut found = Vec::new();
        let mut still = Vec::new();
        for window in glaze_bars::apps::stacking() {
            if full_screen.contains(&window) {
                if let Some(monitor) = covers_display(HWND(window as _)) {
                    still.push(window);
                    found.push((monitor, Fill::FullScreen));
                    continue;
                }
                // Out of full screen a browser is an ordinary, perhaps maximized, window again.
            }
            if let Some(window) = AppWindow::read(HWND(window as _))
                && window.fills()
            {
                found.push((window.monitor, Fill::Maximized));
            }
        }
        *full_screen = still;
        Self(found)
    }

    /// What the frontmost window that fills `monitor` is.
    pub fn on(&self, monitor: Rect) -> Option<Fill> {
        self.0.iter().find(|(m, _)| *m == monitor).map(|(_, fill)| *fill)
    }
}

/// Whether the person is moving or sizing a window right now. Until they let go nothing about the
/// bars changes: the space they hold would change with every display the window passes, and with
/// it the size of every maximized window there.
pub fn dragging() -> bool {
    let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    // SAFETY: a read-only query of the thread that owns the foreground window (0).
    unsafe { GetGUIThreadInfo(0, &mut info) }.is_ok() && info.flags.contains(GUI_INMOVESIZE)
}

/// The display a window covers completely, if it does and can be seen at all.
fn covers_display(hwnd: HWND) -> Option<Rect> {
    // SAFETY: read-only queries; a destroyed HWND simply fails them.
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() || IsIconic(hwnd).as_bool() || cloaked(hwnd) {
            return None;
        }
        // A maximized window with a title bar covers its display too when no bar holds space there.
        let caption = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_CAPTION.0 == WS_CAPTION.0;
        if caption && IsZoomed(hwnd).as_bool() {
            return None;
        }
        let mut frame = RECT::default();
        GetWindowRect(hwnd, &mut frame).ok()?;
        let monitor: Rect = monitor(hwnd)?.rcMonitor.into();
        Rect::from(frame).contains(&monitor).then_some(monitor)
    }
}

fn cloaked(hwnd: HWND) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: a read-only query into a local.
    let _ = unsafe {
        DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut cloaked).cast(), size_of_val(&cloaked) as u32)
    };
    cloaked != 0
}

fn monitor(hwnd: HWND) -> Option<MONITORINFO> {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    // SAFETY: read-only queries into a local.
    unsafe { GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info) }
        .as_bool()
        .then_some(info)
}

struct AppWindow {
    monitor: Rect,
    frame: Rect,
    work: Rect,
}

impl AppWindow {
    /// A maximized window of an ordinary program.
    fn read(hwnd: HWND) -> Option<Self> {
        // SAFETY: read-only queries; a destroyed HWND simply fails the snapshot.
        unsafe {
            // The cheap in-process checks first: a busy desktop has hundreds of hidden top-level
            // windows, and the class name and DWM's cloak state are asked only of the rest.
            if !IsZoomed(hwnd).as_bool() || !IsWindowVisible(hwnd).as_bool() {
                return None;
            }
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
            let facts = Facts {
                minimized: IsIconic(hwnd).as_bool(),
                visible: true,
                tool: ex & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0,
                owned: GetWindow(hwnd, GW_OWNER).is_ok_and(|owner| !owner.is_invalid()),
                overlay: topmost_overlay(ex, GetWindowLongPtrW(hwnd, GWL_STYLE) as u32),
                ..Facts::default()
            };
            if !normal_app(facts) {
                return None;
            }
            let mut pid = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            let class = glaze_bars::apps::class_name(hwnd);
            let facts = Facts {
                cloaked: cloaked(hwnd),
                ours: pid == std::process::id() || class.starts_with("glaze."),
                system_ui: system_ui(&class),
                ..facts
            };
            if !normal_app(facts) {
                return None;
            }
            let mut frame = RECT::default();
            // DWM's painted frame can still be animating when the foreground/maximize
            // event arrives. The native rect already has the maximized target bounds.
            if GetWindowRect(hwnd, &mut frame).is_err() {
                DwmGetWindowAttribute(
                    hwnd,
                    DWMWA_EXTENDED_FRAME_BOUNDS,
                    (&raw mut frame).cast(),
                    size_of_val(&frame) as u32,
                )
                .ok()?;
            }
            let info = monitor(hwnd)?;
            Some(Self { monitor: info.rcMonitor.into(), work: info.rcWork.into(), frame: frame.into() })
        }
    }

    fn fills(&self) -> bool {
        let f = self.frame;
        let w = self.work;
        // DWM can round an extended frame by a physical pixel at fractional DPI.
        f.x <= w.x + 2
            && f.y <= w.y + 2
            && f.x + f.width >= w.x + w.width - 2
            && f.y + f.height >= w.y + w.height - 2
    }
}

#[derive(Default)]
pub struct Debounce {
    pub active: bool,
    pending: Option<(bool, Instant)>,
}

impl Debounce {
    pub fn observe(&mut self, hidden: bool, now: Instant) {
        if hidden == self.active {
            self.pending = None;
        } else if self.pending.is_none_or(|(value, _)| value != hidden) {
            self.pending = Some((hidden, now + DELAY));
        }
    }

    /// Forgets a change that has not happened yet.
    pub fn hold(&mut self) {
        self.pending = None;
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.pending.map(|(_, at)| at)
    }

    pub fn take_due(&mut self, now: Instant) -> Option<bool> {
        let (hidden, at) = self.pending?;
        if at > now {
            return None;
        }
        self.pending = None;
        self.active = hidden;
        Some(hidden)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MONITOR: Rect = Rect {
        x: 0,
        y: 0,
        width: 2560,
        height: 1440,
    };
    const OTHER: Rect = Rect {
        x: -2560,
        ..MONITOR
    };

    #[test]
    fn each_display_follows_the_frontmost_window_that_fills_it() {
        let windows = Filled(vec![
            (OTHER, Fill::Maximized),
            (MONITOR, Fill::FullScreen),
            (MONITOR, Fill::Maximized),
        ]);
        assert_eq!(windows.on(MONITOR), Some(Fill::FullScreen));
        assert_eq!(windows.on(OTHER), Some(Fill::Maximized), "a maximized window over a video");
        assert_eq!(Filled::default().on(MONITOR), None);
    }

    #[test]
    fn maximized_frame_overshoot_and_negative_monitor_coordinates() {
        let mut app = AppWindow {
            monitor: OTHER,
            work: Rect {
                x: -2560,
                y: 24,
                width: 2560,
                height: 1342,
            },
            frame: Rect {
                x: -2568,
                y: 16,
                width: 2576,
                height: 1358,
            },
        };
        assert!(app.fills());
        app.frame.width = 900;
        assert!(!app.fills());
    }

    #[test]
    fn only_a_programs_own_visible_window_counts() {
        let app = Facts { visible: true, ..Default::default() };
        assert!(normal_app(app));
        for other in [
            Facts { minimized: true, ..app },
            Facts { tool: true, ..app },
            Facts { cloaked: true, ..app },
            Facts { ours: true, ..app },
            Facts { system_ui: true, ..app },
            Facts { owned: true, ..app },
            Facts { overlay: true, ..app },
            Facts { visible: false, ..app },
        ] {
            assert!(!normal_app(other));
        }
        for class in ["XamlExplorerHostIslandWindow", "MultitaskingViewFrame", "ForegroundStaging"] {
            assert!(system_ui(class), "{class}");
        }
    }

    /// Real windows, shown without taking the focus or a place in front of anything.
    #[test]
    fn a_window_seen_in_full_screen_counts_until_it_no_longer_covers_its_display() {
        use windows::core::w;
        let display = glaze_desktop::monitors()[0];
        // SAFETY: a window of a system class on this thread, destroyed before returning.
        unsafe {
            let hwnd = CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED, w!("STATIC"), w!("full"),
                WS_POPUP, display.x, display.y, display.width, display.height, None, None, None, None).unwrap();
            // Fully transparent: nobody sees it.
            SetLayeredWindowAttributes(hwnd, Default::default(), 0, LWA_ALPHA).unwrap();
            let _ = SetWindowPos(hwnd, Some(HWND_BOTTOM), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            assert_eq!(covers_display(hwnd), Some(display));
            let mut seen = Vec::new();
            Filled::read(&mut seen);
            assert!(seen.is_empty(), "nobody saw it in front");
            seen = vec![hwnd.0 as isize];
            Filled::read(&mut seen);
            assert_eq!(seen, [hwnd.0 as isize]);
            SetWindowPos(hwnd, None, 0, 0, 300, 200, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE).unwrap();
            Filled::read(&mut seen);
            assert!(seen.is_empty(), "it left full screen");
            DestroyWindow(hwnd).unwrap();
        }
    }

    #[test]
    fn topmost_overlays_are_skipped_but_normal_topmost_apps_participate() {
        assert!(topmost_overlay(WS_EX_TOPMOST.0, WS_POPUP.0));
        assert!(!topmost_overlay(WS_EX_TOPMOST.0, WS_CAPTION.0));
        assert!(!topmost_overlay(
            WS_EX_TOPMOST.0 | WS_EX_APPWINDOW.0,
            WS_POPUP.0
        ));
    }

    #[test]
    fn rapid_focus_changes_cancel_hide_and_show_and_repeated_events_do_not_starve() {
        let now = Instant::now();
        let mut d = Debounce::default();
        d.observe(true, now);
        assert_eq!(d.take_due(now + Duration::from_millis(149)), None);
        d.observe(false, now + Duration::from_millis(100));
        assert_eq!(d.deadline(), None);
        assert!(!d.active);
        d.observe(true, now + Duration::from_millis(200));
        d.observe(true, now + Duration::from_millis(300));
        assert_eq!(d.take_due(now + Duration::from_millis(350)), Some(true));
        d.observe(false, now + Duration::from_millis(400));
        d.observe(true, now + Duration::from_millis(450));
        assert_eq!(d.deadline(), None);
        assert!(d.active);
        d.observe(false, now + Duration::from_millis(500));
        assert_eq!(d.take_due(now + Duration::from_millis(650)), Some(false));
        d.observe(true, now + Duration::from_millis(700));
        d.hold();
        assert_eq!(d.take_due(now + Duration::from_millis(900)), None);
    }
}
