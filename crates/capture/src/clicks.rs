//! Makes a video easy to follow: a ring where a button of the mouse is pressed, and a slow zoom to
//! that place. Both are drawn into the pictures of the video and never on the screen. It listens to
//! the mouse, not the keyboard, and only while a video that wants one of the two is made.
use crate::{live, record::Target};
use anyhow::{Context, Result};
use glaze_desktop::raw_input::{Kind, RawMouse};
use std::{
    sync::{Arc, Mutex, mpsc},
    thread::JoinHandle,
    time::Instant,
};
use windows::Win32::{
    Foundation::{HWND, POINT},
    System::Threading::{GetCurrentProcessId, GetCurrentThreadId},
    UI::{
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, GetLastInputInfo, LASTINPUTINFO, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON,
        },
        WindowsAndMessaging::*,
    },
};

/// Where the buttons of the mouse are pressed, on the screen.
struct Mouse {
    pressed: Arc<Mutex<Vec<(i32, i32)>>>,
    thread: Option<JoinHandle<()>>,
    id: u32,
}

impl Mouse {
    /// Presses in Glaze Capture's own windows are left out, and those beside `window` if one is given.
    fn listen(window: Option<isize>) -> Result<Self> {
        let pressed = Arc::new(Mutex::new(vec![]));
        let (to, (ready, started)) = (pressed.clone(), mpsc::channel());
        let thread = std::thread::Builder::new().name("clicks".into()).spawn(move || {
            let mouse = RawMouse::new(30, move |events| {
                let presses = events.iter().filter(|e| matches!(e.kind, Kind::Down(_)) && counts(e.at, window));
                to.lock().unwrap().extend(presses.map(|e| e.at));
            });
            let mut mouse = match mouse {
                Ok(mouse) => mouse,
                Err(error) => {
                    let _ = ready.send(Err(error));
                    return;
                }
            };
            mouse.set_active(true);
            let mut message = MSG::default();
            // SAFETY: this thread's own messages, until it is told to quit. Asking for one makes the
            // queue that the message to quit arrives in.
            unsafe {
                let _ = PeekMessageW(&mut message, None, 0, 0, PM_NOREMOVE);
                let _ = ready.send(Ok(GetCurrentThreadId()));
                while GetMessageW(&mut message, None, 0, 0).0 > 0 {
                    DispatchMessageW(&message);
                }
            }
        })?;
        let id = started.recv().context("listening to the mouse")??;
        Ok(Self { pressed, thread: Some(thread), id })
    }
}

impl Drop for Mouse {
    fn drop(&mut self) {
        // SAFETY: the thread runs until this message arrives.
        let _ = unsafe { PostThreadMessageW(self.id, WM_QUIT, Default::default(), Default::default()) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn counts((x, y): (i32, i32), window: Option<isize>) -> bool {
    // SAFETY: queries about whichever window is there.
    unsafe {
        let hit = GetAncestor(WindowFromPoint(POINT { x, y }), GA_ROOT);
        let mut process = 0;
        GetWindowThreadProcessId(hit, Some(&mut process));
        process != GetCurrentProcessId() && window.is_none_or(|window| hit == HWND(window as _))
    }
}

fn held() -> bool {
    // SAFETY: a query. The buttons as they are now, whatever program is in front.
    [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].iter().any(|key| unsafe { GetAsyncKeyState(key.0.into()) } < 0)
}

/// When Windows last had input of any kind, to compare with.
fn last_input() -> u32 {
    let mut info = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    // SAFETY: fills the struct, whose size it has.
    let _ = unsafe { GetLastInputInfo(&mut info) };
    info.dwTime
}

/// Draws the rings and the zoom into a video's pictures.
pub struct Clicks {
    mouse: Mouse,
    target: Target,
    size: (u32, u32),
    /// How many pixels of the display are one of its units.
    scale: f32,
    color: [f32; 3],
    /// Seconds of video, which don't pass while it is paused.
    now: f32,
    seen: Instant,
    /// The time of the last input Windows had, and when that was in the video.
    input: (u32, f32),
    rings: Vec<Ring>,
    camera: Option<Camera>,
    canvas: Vec<u8>,
}

impl Clicks {
    /// `None`: this video wants neither.
    pub fn new(target: Target, size: (u32, u32)) -> Result<Option<Self>> {
        if !target.clicks && !target.zoom {
            return Ok(None);
        }
        let accent = glaze_app::look::load(None).color.accent;
        Ok(Some(Self {
            mouse: Mouse::listen(target.window)?,
            target,
            size,
            scale: glaze_app::glaze_ui::screen_at(target.at.0, target.at.1).dpi as f32 / 96.,
            color: [accent.b, accent.g, accent.r].map(|part| part * 255.),
            now: 0.,
            seen: Instant::now(),
            input: (last_input(), 0.),
            rings: vec![],
            camera: target.zoom.then(|| Camera::new(size)),
            canvas: vec![],
        }))
    }

    /// After a pause: what was pressed meanwhile isn't part of the video.
    pub fn go_on(&mut self) {
        self.mouse.pressed.lock().unwrap().clear();
        self.rings.clear();
        self.seen = Instant::now();
    }

    /// The place on the screen in the picture, if it is in there.
    fn place(&self, (x, y): (i32, i32)) -> Option<(f32, f32)> {
        let corner = match self.target.window {
            Some(window) => live::frame(HWND(window as _)).map(|(seen, _)| (seen.left, seen.top))?,
            None => (self.target.at.0 + self.target.area.left as i32, self.target.at.1 + self.target.area.top as i32),
        };
        let at = (x - corner.0, y - corner.1);
        ((0..self.size.0 as i32).contains(&at.0) && (0..self.size.1 as i32).contains(&at.1))
            .then_some((at.0 as f32 + 0.5, at.1 as f32 + 0.5))
    }

    /// The picture as the video shows it: `pixels` itself while there is nothing to see.
    pub fn show<'a>(&'a mut self, pixels: &'a [u8]) -> &'a [u8] {
        let gone = self.seen.elapsed().as_secs_f32().min(0.2);
        self.seen = Instant::now();
        self.now += gone;
        let mut at = POINT::default();
        // SAFETY: fills the point.
        let pointer = unsafe { GetCursorPos(&mut at) }.is_ok().then(|| self.place((at.x, at.y))).flatten();
        let input = last_input();
        if input != self.input.0 {
            self.input = (input, self.now);
        }
        let held = held();
        let pressed = std::mem::take(&mut *self.mouse.pressed.lock().unwrap());
        for at in pressed {
            let Some(at) = self.place(at) else { continue };
            if self.target.clicks {
                self.rings.push(Ring { at, pressed: self.now, released: None });
            }
            if let Some(camera) = &mut self.camera {
                camera.click(at, self.now);
            }
        }
        for ring in self.rings.iter_mut().filter(|ring| ring.released.is_none()) {
            match pointer {
                _ if !held => ring.released = Some(self.now),
                Some(pointer) => ring.at = pointer,
                None => {}
            }
        }
        self.rings.retain(|ring| ring.look(self.now).is_some());
        let view = match &mut self.camera {
            Some(camera) => camera.step(self.now, gone, pointer, held, self.now - self.input.1),
            None => View::default(),
        };
        if self.rings.is_empty() && view.zoom < 1.001 {
            return pixels;
        }
        self.canvas.resize(pixels.len(), 0);
        if view.zoom < 1.001 {
            self.canvas.copy_from_slice(pixels);
        } else {
            magnify(pixels, &mut self.canvas, self.size, view);
        }
        for ring in &self.rings {
            let Some((radius, alpha)) = ring.look(self.now) else { continue };
            let at = ((ring.at.0 - view.left) * view.zoom, (ring.at.1 - view.top) * view.zoom);
            let unit = self.scale * view.zoom;
            circle(&mut self.canvas, self.size, at, radius * unit, unit, alpha, self.color);
        }
        &self.canvas
    }
}

struct Ring {
    at: (f32, f32),
    pressed: f32,
    released: Option<f32>,
}

impl Ring {
    /// How large it is, and how visible. `None` once it has gone.
    fn look(&self, now: f32) -> Option<(f32, f32)> {
        let come = ease((now - self.pressed) / 0.1);
        // The shortest click is seen, too.
        let gone = self.released.map_or(0., |at| (now - at.max(self.pressed + 0.15)) / 0.35);
        (gone < 1.).then(|| (10. + 6. * come + 9. * ease(gone), (0.4 + 0.6 * come) * (1. - gone.max(0.))))
    }
}

fn ease(t: f32) -> f32 {
    1. - (1. - t.clamp(0., 1.)).powi(3)
}

/// The part of the picture that is shown as large as all of it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct View {
    left: f32,
    top: f32,
    zoom: f32,
}

impl Default for View {
    fn default() -> Self {
        Self { left: 0., top: 0., zoom: 1. }
    }
}

/// A value on its way to a goal, without overshooting it.
#[derive(Clone, Copy)]
struct Spring {
    at: f32,
    speed: f32,
}

impl Spring {
    fn step(&mut self, goal: f32, gone: f32) {
        const STIFF: f32 = 6.;
        let (away, slower) = (self.at - goal, (-STIFF * gone).exp());
        let push = (self.speed + STIFF * away) * gone;
        self.at = goal + (away + push) * slower;
        self.speed = (self.speed - STIFF * push) * slower;
    }
}

/// Goes to where something is clicked, stays there while something happens, and comes back.
struct Camera {
    size: (f32, f32),
    zoom: Spring,
    middle: (Spring, Spring),
    /// The middle of what it should show close up; `None`: all of it.
    goal: Option<(f32, f32)>,
    /// The last click, and when.
    clicked: ((f32, f32), f32),
}

impl Camera {
    const ZOOM: f32 = 1.6;

    fn new(size: (u32, u32)) -> Self {
        let size = (size.0 as f32, size.1 as f32);
        let still = |at| Spring { at, speed: 0. };
        Self {
            size,
            zoom: still(1.),
            middle: (still(size.0 / 2.), still(size.1 / 2.)),
            goal: None,
            clicked: ((0., 0.), 0.),
        }
    }

    fn click(&mut self, at: (f32, f32), now: f32) {
        self.goal = Some(self.goal.map_or(at, |goal| self.follow(goal, at)));
        self.clicked = (at, now);
    }

    /// `goal` moved as little as it takes for `at` to be well inside.
    fn follow(&self, goal: (f32, f32), at: (f32, f32)) -> (f32, f32) {
        let axis = |goal: f32, at: f32, size: f32| {
            let half = size / Self::ZOOM / 2.;
            let calm = half * 0.6;
            goal.clamp(half, size - half).clamp(at - calm, at + calm).clamp(half, size - half)
        };
        (axis(goal.0, at.0, self.size.0), axis(goal.1, at.1, self.size.1))
    }

    /// `quiet`: for how long nothing was pressed or moved, on the keyboard either.
    fn step(&mut self, now: f32, gone: f32, pointer: Option<(f32, f32)>, held: bool, quiet: f32) -> View {
        if let Some(goal) = self.goal {
            let (spot, since) = self.clicked;
            // What was clicked is being typed in, or scrolled.
            let busy = quiet < 1.5
                && pointer.is_some_and(|at| (at.0 - spot.0).hypot(at.1 - spot.1) < self.size.0.min(self.size.1) / 12.);
            if held {
                self.clicked.1 = now;
            } else if busy {
                self.clicked.1 = since.max(now - 1.5);
            }
            self.goal = (now - self.clicked.1 < 2.5).then(|| pointer.map_or(goal, |at| self.follow(goal, at)));
        }
        let (w, h) = self.size;
        let (x, y) = self.goal.unwrap_or((w / 2., h / 2.));
        self.zoom.step(if self.goal.is_some() { Self::ZOOM } else { 1. }, gone);
        self.middle.0.step(x, gone);
        self.middle.1.step(y, gone);
        let zoom = self.zoom.at.max(1.);
        let edge = |middle: f32, size: f32| (middle - size / zoom / 2.).clamp(0., size - size / zoom);
        View { left: edge(self.middle.0.at, w), top: edge(self.middle.1.at, h), zoom }
    }
}

/// Draws `view` of one picture over all of another of the same size.
fn magnify(from: &[u8], to: &mut [u8], (w, h): (u32, u32), view: View) {
    let (w, h) = (w as usize, h as usize);
    let from = from.as_chunks::<4>().0;
    // The pixel before a place, and how far it is to the next one, of 256.
    let between = |edge: f32, i: usize, len: usize| {
        let at = (edge + (i as f32 + 0.5) / view.zoom - 0.5).clamp(0., (len - 1) as f32);
        let before = (at as usize).min(len - 2);
        (before, ((at - before as f32) * 256.) as u32)
    };
    let columns: Vec<_> = (0..w).map(|x| between(view.left, x, w)).collect();
    let part = h.div_ceil(4);
    std::thread::scope(|threads| {
        for (i, rows) in to.chunks_mut(part * w * 4).enumerate() {
            let columns = &columns;
            threads.spawn(move || {
                for (y, row) in rows.chunks_exact_mut(w * 4).enumerate() {
                    let (above, down) = between(view.top, i * part + y, h);
                    let (upper, lower) = (&from[above * w..][..w], &from[(above + 1) * w..][..w]);
                    for (pixel, &(x, right)) in row.as_chunks_mut::<4>().0.iter_mut().zip(columns) {
                        let across = |row: &[[u8; 4]]| {
                            mix(u32::from_le_bytes(row[x]), u32::from_le_bytes(row[x + 1]), right)
                        };
                        *pixel = mix(across(upper), across(lower), down).to_le_bytes();
                    }
                }
            });
        }
    });
}

/// Two pixels, `t` of 256 of the way from the first to the second.
fn mix(a: u32, b: u32, t: u32) -> u32 {
    let two = |a: u32, b: u32| ((a & 0xff_00ff) * (256 - t) + (b & 0xff_00ff) * t) >> 8 & 0xff_00ff;
    two(a, b) | two(a >> 8, b >> 8) << 8
}

/// A tinted disc in a white ring, with a soft dark edge so it is seen on white too.
fn circle(pixels: &mut [u8], (w, h): (u32, u32), at: (f32, f32), radius: f32, unit: f32, alpha: f32, color: [f32; 3]) {
    let far = radius + 4. * unit;
    let span = |at: f32, len: u32| (at - far).max(0.) as usize..((at + far).ceil().max(0.) as usize).min(len as usize);
    let (across, down) = (span(at.0, w), span(at.1, h));
    if across.is_empty() {
        return;
    }
    for y in down {
        let row = &mut pixels[y * w as usize * 4..][across.start * 4..across.end * 4];
        for (pixel, x) in row.as_chunks_mut::<4>().0.iter_mut().zip(across.clone()) {
            let away = (x as f32 + 0.5 - at.0).hypot(y as f32 + 0.5 - at.1) - radius;
            let edge = (unit - away.abs() + 0.5).clamp(0., 1.) * 0.95;
            let disc = (0.5 - away).clamp(0., 1.) * 0.32;
            let shade = (1. - away / (4. * unit)).clamp(0., 1.) * 0.3 * (1. - (0.5 - away).clamp(0., 1.));
            for (part, tint) in pixel.iter_mut().zip(color) {
                let mut value = f32::from(*part);
                for (over, much) in [(0., shade), (tint, disc), (255., edge)] {
                    value += (over - value) * much * alpha;
                }
                *part = value.round() as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (u32, u32) = (1600, 1000);

    #[test]
    fn a_ring_is_seen_for_the_shortest_click_and_goes() {
        let ring = Ring { at: (0., 0.), pressed: 2., released: Some(2.01) };
        assert!(ring.look(2.1).unwrap().1 > 0.9);
        let (radius, alpha) = ring.look(2.4).unwrap();
        assert!(radius > 20. && alpha < 0.4);
        assert!(ring.look(2.6).is_none());
        assert!(Ring { released: None, ..ring }.look(60.).unwrap().1 > 0.99, "held for as long as it is");
    }

    /// Runs the camera for `seconds`, and gives back what it shows then.
    fn run(camera: &mut Camera, now: &mut f32, seconds: f32, pointer: (f32, f32), quiet: f32) -> View {
        let mut view = View::default();
        for _ in 0..(seconds * 30.) as u32 {
            *now += 1. / 30.;
            view = camera.step(*now, 1. / 30., Some(pointer), false, quiet);
            let (w, h) = (SIZE.0 as f32 / view.zoom, SIZE.1 as f32 / view.zoom);
            assert!(view.left >= 0. && view.top >= 0. && view.left + w <= 1600.01 && view.top + h <= 1000.01, "{view:?}");
        }
        view
    }

    #[test]
    fn the_camera_goes_to_a_click_and_comes_back() {
        let (mut camera, mut now) = (Camera::new(SIZE), 0.);
        assert_eq!(run(&mut camera, &mut now, 1., (300., 300.), 0.), View::default());
        camera.click((1500., 900.), now);
        let there = run(&mut camera, &mut now, 1.5, (1500., 900.), 9.);
        assert!((there.zoom - Camera::ZOOM).abs() < 0.02);
        assert!((there.left - 600.).abs() < 12. && (there.top - 375.).abs() < 9., "in the corner: {there:?}");
        assert!((run(&mut camera, &mut now, 2.5, (1500., 900.), 9.).zoom - 1.).abs() < 0.1);
        run(&mut camera, &mut now, 1., (1500., 900.), 9.);
        assert!(camera.goal.is_none());
    }

    #[test]
    fn it_stays_while_something_is_typed_there_and_follows_the_pointer() {
        let (mut camera, mut now) = (Camera::new(SIZE), 0.);
        camera.click((800., 500.), now);
        assert!(run(&mut camera, &mut now, 8., (805., 505.), 0.2).zoom > 1.59, "typing");
        assert!((run(&mut camera, &mut now, 0.1, (900., 500.), 0.).left - 300.).abs() < 1., "still well inside");
        let moved = run(&mut camera, &mut now, 0.8, (1250., 500.), 0.);
        assert!(moved.left > 420., "{moved:?}");
        assert!((run(&mut camera, &mut now, 4., (1250., 500.), 0.).zoom - 1.) < 0.01, "only moving about");
    }

    #[test]
    fn a_magnified_picture_shows_the_part_and_nothing_else() {
        let (w, h) = (64u32, 48u32);
        let mut from: Vec<u8> = (0..h).flat_map(|y| (0..w).flat_map(move |x| [(x * 4) as u8, (y * 4) as u8, 7, 255])).collect();
        let mut to = vec![0; from.len()];
        magnify(&from, &mut to, (w, h), View { left: 16., top: 12., zoom: 2. });
        let at = |x: usize, y: usize| <[u8; 4]>::try_from(&to[(y * w as usize + x) * 4..][..4]).unwrap();
        assert_eq!(at(1, 1), [65, 49, 7, 255]);
        assert_eq!(at(63, 47), [189, 141, 7, 255]);
        circle(&mut from, (w, h), (0., 47.), 10., 1., 1., [0., 0., 255.]);
        assert_eq!(from[..4], [0, 0, 7, 255], "far from it nothing changes");
        assert!(from[(47 * w as usize) * 4 + 2] > 80, "tinted in the middle");
        assert!(from[(37 * w as usize) * 4] > 230, "white on the edge");
    }

    /// `cargo test -p glaze-capture --release how_long -- --ignored --nocapture`
    #[test]
    #[ignore = "a measurement"]
    fn how_long_a_picture_takes() {
        let size = (3840, 2160);
        let from = vec![90; size.0 as usize * size.1 as usize * 4];
        let mut to = from.clone();
        let start = Instant::now();
        for _ in 0..30 {
            magnify(&from, &mut to, size, View { left: 300., top: 200., zoom: 1.6 });
            circle(&mut to, size, (900., 900.), 32., 2., 1., [200., 90., 10.]);
        }
        println!("{:?} each", start.elapsed() / 30);
    }
}
