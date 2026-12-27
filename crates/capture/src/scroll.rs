use crate::{encode::Media, join::Page, record::{Source, Target}};
use anyhow::{Context, Result, ensure};
use glaze_app::{
    Model, Place, Window,
    glaze_ui::{Image, ShadowLevel, TextRole, el::{self, Align, El, col, row, text, token}, icons::Icon, screen_at},
    kit::Button, parts, picture,
};
use std::{
    sync::{Arc, atomic::{AtomicBool, Ordering}},
    time::{Duration, Instant},
};
use windows::Win32::{
    Foundation::{CloseHandle, HANDLE, HWND, LPARAM, POINT, RECT, WPARAM},
    Graphics::Gdi::ScreenToClient,
    Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
    System::Threading::{OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION},
    UI::WindowsAndMessaging::*,
};

pub struct Finished {
    pub image: Image,
    pub preview: Image,
    pub full: bool,
}

pub struct Progress {
    pub thumb: Arc<Image>,
    pub height: u32,
    pub manual: bool,
}

impl Progress {
    pub fn new(image: &Image, height: u32, manual: bool) -> Self {
        Self { thumb: Arc::new(picture::cover(image, 112, 80)), height, manual }
    }
}

#[derive(Default)]
pub struct Strip {
    window: Window,
    pub progress: Option<Progress>,
    pub stop: Arc<AtomicBool>,
    pub error: Option<String>,
    pub result: Option<Finished>,
    pub closed: bool,
}

impl Strip {
    pub const SIZE: (f32, f32) = (368., 88.);

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.closed = self.error.is_some();
    }

    pub fn place(target: Target) -> Place {
        let screen = screen_at(target.at.0, target.at.1);
        let scale = screen.dpi as f32 / 96.;
        let (l, t, r, b) = screen.work;
        let (w, h) = ((Self::SIZE.0 * scale) as i32, (Self::SIZE.1 * scale) as i32);
        let (x, y) = (target.at.0 + target.area.left as i32, target.at.1 + target.area.top as i32);
        let (right, bottom) = (target.at.0 + target.area.right as i32, target.at.1 + target.area.bottom as i32);
        let middle = ((x + right - w) / 2).clamp(l, (r - w).max(l));
        let at = if y - h >= t {
            (middle, y - h)
        } else if bottom + h <= b {
            (middle, bottom)
        } else if right + w <= r {
            (right, t)
        } else if x - w >= l {
            (x - w, t)
        } else {
            // Maximized windows may leave no room. The strip is excluded from capture.
            (r - w, t)
        };
        Place { at, size: (w as u32, h as u32), scale }
    }
}

impl Model for Strip {
    type Message = ();
    fn window(&mut self) -> &mut Window {
        &mut self.window
    }
    fn message(&mut self, _: ()) {}
    fn view(&self) -> El<Self> {
        let mut bar = row().absolute(16., 16.).w(336.).h(56.).pad_x(10.).gap(10.)
            .radius(16.).align(Align::Center)
            .fill(el::Paint::Theme(|t| t.color.elevated.with_alpha(1.)))
            .shadow_level(ShadowLevel::Popover);
        if let Some(why) = &self.error {
            bar = bar.child(text(why.clone()).grow(1.).min_w(0.).wrap(2).tooltip(why.clone()))
                .child(parts::tool(Icon::Close, "Close", Self::stop))
                .child(el::el().absolute(0., 0.).on_timeout(Duration::from_secs(9), Self::stop));
        } else {
            if let Some(p) = &self.progress {
                bar = bar.child(el::image(p.thumb.clone()).w(56.).h(40.).radius(6.))
                    .child(col().grow(1.).min_w(0.)
                        .child(text(if p.manual { "Scroll down yourself" } else { "Scrolling…" }).color(token::LABEL))
                        .child(text(format!("{} px tall", p.height)).font(TextRole::Callout).color(token::SECONDARY)));
            } else {
                bar = bar.child(text("Preparing…").grow(1.));
            }
            bar = bar.child(Button::new("Stop").key("stop").disabled(self.stop.load(Ordering::Relaxed))
                .on_press(Self::stop).build());
        }
        el::el().child(bar)
    }
}

fn ordinary(window: HWND) -> Result<u32> {
    // SAFETY: query handles stay on the worker and are closed even on denied access.
    unsafe {
        let mut id = 0;
        GetWindowThreadProcessId(window, Some(&mut id));
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id)?;
        let mut token = HANDLE::default();
        let opened = OpenProcessToken(process, TOKEN_QUERY, &mut token);
        let _ = CloseHandle(process);
        opened?;
        let mut elevation = TOKEN_ELEVATION::default();
        let mut size = 0;
        let result = GetTokenInformation(token, TokenElevation, Some((&raw mut elevation).cast()),
            size_of::<TOKEN_ELEVATION>() as u32, &mut size);
        let _ = CloseHandle(token);
        result?;
        ensure!(elevation.TokenIsElevated == 0, "Administrator window.");
        Ok(id)
    }
}

fn check(root: HWND, at: POINT, whole: bool) -> Result<HWND> {
    // SAFETY: read-only queries. Never redirect wheel messages to a replacement window.
    unsafe {
        ensure!(IsWindowVisible(root).as_bool() && !IsIconic(root).as_bool(), "Keep the chosen window visible.");
        // Window capture is bound to its HWND, even behind another app. Hit-test
        // within that window only. An area follows the visible display instead.
        let mut child = if whole { root } else { WindowFromPoint(at) };
        if whole {
            loop {
                let mut point = at;
                ensure!(ScreenToClient(child, &mut point).as_bool(), "The window closed.");
                let next = ChildWindowFromPointEx(child, point, CWP_SKIPINVISIBLE | CWP_SKIPDISABLED | CWP_SKIPTRANSPARENT);
                if next.is_invalid() || next == child {
                    break;
                }
                child = next;
            }
        }
        ensure!(GetAncestor(child, GA_ROOT) == root, "Keep the chosen window visible.");
        let mut rect = RECT::default();
        GetWindowRect(root, &mut rect).context("The window closed.")?;
        let frame = glaze_desktop::Rect::from(rect);
        ensure!(frame.contains_point(at.x, at.y), "Keep the window in place.");
        let covers = glaze_desktop::monitors().iter().any(|m| frame.contains(m));
        let maximized = IsZoomed(root).as_bool() && GetWindowLongPtrW(root, GWL_STYLE) as u32 & WS_CAPTION.0 == WS_CAPTION.0;
        ensure!(!(covers && !maximized) && !glaze_desktop::fullscreen_app_in_front(),
            "Leave full screen before scrolling.");
        let denied = "Can’t scroll an administrator or protected window.";
        ordinary(root).context(denied)?;
        if root != child {
            ordinary(child).context(denied)?;
        }
        Ok(child)
    }
}

fn wheel(child: HWND, at: POINT, ticks: i16) -> Result<()> {
    let pos = (at.x as u16 as u32) | ((at.y as u32) << 16);
    // SAFETY: no pointers or injected input. Only the checked window gets this wheel step.
    unsafe {
        PostMessageW(Some(child), WM_MOUSEWHEEL, WPARAM(((-120 * ticks) as u16 as usize) << 16), LPARAM(pos as isize))?;
    }
    Ok(())
}

fn settled(source: &mut Source, stop: &AtomicBool, manual: bool) -> Result<()> {
    let start = Instant::now();
    let mut changed = start;
    let mut previous = source.sample();
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(24));
        if source.read()? {
            let sample = source.sample();
            if sample != previous {
                previous = sample;
                changed = Instant::now();
            }
        }
        // The compositor can hand back the old picture several times before the
        // first movement. A continuously playing film mustn't keep us here forever.
        if manual || start.elapsed() > Duration::from_millis(850)
            || (changed != start && changed.elapsed() >= Duration::from_millis(88))
        {
            break;
        }
    }
    Ok(())
}

/// How far to scroll next. A busy PC can show a glide late: a step sent meanwhile would add to
/// it and jump past everything two pictures have in common.
#[derive(Default)]
struct Pace {
    /// Pixels one wheel step moves, once seen.
    unit: u32,
    ticks: i16,
    /// Pixels asked for but not seen yet.
    owed: u32,
    /// Look again without scrolling.
    hold: bool,
    /// Pictures in a row that showed no movement, and steps taken back.
    still: u8,
    back: u8,
}

impl Pace {
    /// Wheel steps to send before the next look: down, up, or none.
    fn next(&mut self) -> i16 {
        if self.unit == 0 {
            return 1;
        }
        if self.back > 0 {
            return -self.ticks;
        }
        if std::mem::take(&mut self.hold) {
            return 0;
        }
        self.owed += self.unit * self.ticks as u32;
        self.ticks
    }

    /// The page moved `by` pixels in a window `height` tall.
    fn moved(&mut self, by: u32, height: u32) {
        if self.unit == 0 {
            // One step was measured. Take as many as leave half of the window in common.
            self.unit = by;
            self.ticks = (height / (2 * by)).clamp(1, 8) as i16;
        } else {
            self.owed = self.owed.saturating_sub(by);
            self.hold = self.owed * 4 > self.unit * self.ticks as u32;
        }
        (self.still, self.back) = (0, 0);
    }

    /// The picture is the last one again (`same`) or shares nothing with it. Whether to go on.
    fn lost(&mut self, same: bool) -> bool {
        self.owed = 0;
        if same {
            self.still += 1;
            if std::mem::take(&mut self.back) > 0 {
                self.ticks = (self.ticks / 2).max(1);
            }
            self.still < 3
        } else {
            self.back += 1;
            self.back < 6
        }
    }
}

pub fn run(target: Target, window: isize, stop: &AtomicBool, mut progress: impl FnMut(Progress)) -> Result<(Image, bool)> {
    let center = target.area.center();
    let at = POINT { x: target.at.0 + center.x as i32, y: target.at.1 + center.y as i32 };
    let root = HWND(window as _);
    let whole = target.window.is_some();
    let child = check(root, at, whole)?;
    let _media = Media::start()?;
    let mut source = Source::open(target, false).context("Can’t capture this area. Try a larger one.")?;
    let start = Instant::now();
    while !source.read()? {
        ensure!(!stop.load(Ordering::Relaxed) && start.elapsed() < Duration::from_secs(4), "No picture arrived.");
        std::thread::sleep(Duration::from_millis(16));
    }
    let mut page = Page::new(source.picture())?;
    let mut manual = false;
    let mut pace = Pace::default();
    let mut idle = Instant::now();
    progress(Progress::new(page.latest(), page.height(), manual));
    while !page.full() && !stop.load(Ordering::Relaxed) {
        ensure!(check(root, at, whole)? == child, "Keep the chosen window visible.");
        if !manual {
            let ticks = pace.next();
            if ticks != 0 {
                wheel(child, at, ticks).context("Windows won’t let Capture scroll this window.")?;
            }
        }
        settled(&mut source, stop, manual)?;
        let before = page.height();
        if page.add(source.picture()) {
            pace.moved(page.height() - before, page.latest().height);
            idle = Instant::now();
            progress(Progress::new(page.latest(), page.height(), manual));
        } else if !manual && pace.unit > 0 {
            if !pace.lost(page.shows(&source.picture())) {
                break;
            }
        } else if !manual {
            manual = true;
            progress(Progress::new(page.latest(), page.height(), true));
        } else if idle.elapsed() > Duration::from_secs(if pace.unit > 0 { 5 } else { 20 }) {
            break;
        } else {
            std::thread::sleep(Duration::from_millis(60));
        }
    }
    let full = page.full();
    Ok((page.finish(), full))
}

/// A page whose glides are sometimes seen halfway, and once jump twice as far as asked.
#[test]
fn a_stutter_never_skips_part_of_a_page() {
    let (window, end) = (600, 9000);
    let (mut target, mut at, mut seen, mut pace) = (0i32, 0i32, 0i32, Pace::default());
    let mut looks = 0;
    loop {
        looks += 1;
        assert!(looks < 200, "never ends");
        let double = if looks == 9 { 2 } else { 1 };
        target = (target + i32::from(pace.next()) * 48 * double).clamp(0, end);
        // Every fourth look comes early: a third of the glide shows.
        at = if looks % 4 == 3 { at + (target - at) / 3 } else { target };
        match at - seen {
            d if d > 0 && d <= window * 3 / 4 => {
                pace.moved(d as u32, window as u32);
                seen = at;
            }
            d => {
                if !pace.lost(d == 0) {
                    break;
                }
            }
        }
    }
    assert_eq!(seen, end, "after {looks} looks");
}

#[test]
#[ignore = "live desktop: the caller supplies an inactive Notes test window"]
fn scroll_notes() -> Result<()> {
    use glaze_app::glaze_ui::Rect;
    let hwnd: isize = std::env::var("TEST_NOTES_HWND")?.parse()?;
    let pid: u32 = std::env::var("TEST_NOTES_PID")?.parse()?;
    ensure!(ordinary(HWND(hwnd as _))? == pid, "Wrong process");
    let mut r = RECT::default();
    // SAFETY: only the test process's window, checked above.
    unsafe { GetWindowRect(HWND(hwnd as _), &mut r)? };
    let target = Target {
        at: (r.left, r.top),
        area: Rect::new(0., 0., (r.right - r.left) as f32, (r.bottom - r.top) as f32),
        window: Some(hwnd),
        pointer: false,
        gif: false,
        clicks: false,
        zoom: false,
    };
    let start = Instant::now();
    let stop = AtomicBool::new(false);
    let (image, _) = run(target, hwnd, &stop, |p| {
        println!("{:?}: {} manual={}", start.elapsed(), p.height, p.manual);
        if start.elapsed() > Duration::from_secs(55) {
            stop.store(true, Ordering::Relaxed);
        }
    })?;
    let path = std::path::PathBuf::from(std::env::var("TEST_NOTES_RESULT")?);
    std::fs::write(path, picture::encode(&image, picture::Format::Png)?)?;
    assert!(image.height > 1500);
    Ok(())
}
