//! One capture from start to finish: freeze, pick, keep, and the card that says so.
use crate::{
    card::{self, Act, Card, Countdown},
    picker::{Choice, Picker, Session},
    screen::{self, Display},
};
use anyhow::{Context, Result};
use glaze_app::{
    Handle, Overlay, Place, files,
    glaze_ui::{Event, Image, instance::Instance, next_event, platform::windows::host as system, screen_at},
    picture::{self, Format},
    when,
};
use glaze_config::{CaptureConfig, Config};
use std::{
    cell::RefCell,
    ffi::OsString,
    io::Write,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
    rc::Rc,
    sync::{Arc, mpsc::Receiver},
    time::{Duration, Instant, SystemTime},
};
use windows::Win32::{
    Foundation::HWND,
    Graphics::Dwm::DwmFlush,
    UI::Shell::{FOLDERID_Pictures, FOLDERID_Screenshots},
};

/// What a worker made of a capture.
pub struct Kept {
    /// Which capture, counted from the start: a slow one must not speak on the next one's card.
    taken: usize,
    copied: Option<Result<()>>,
    saved: Option<Result<PathBuf>>,
}

enum Stage {
    Waiting(Overlay<Countdown>, Instant),
    Picking(Vec<Overlay<Picker>>, Rc<RefCell<Session>>, Vec<Rc<Display>>),
    /// The card, and the capture while something may still be done with it.
    Showing(Overlay<Card>, Arc<Image>),
    Over,
}

struct Capture {
    handle: Handle<Kept>,
    config: CaptureConfig,
    with_pointer: bool,
    stage: Stage,
    /// Captures taken, and those a worker is still keeping: the process outlives its card by them.
    taken: usize,
    keeping: usize,
}

pub fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    glaze_app::overlays(glaze_app::Process::Capture, |handle, inbox| {
        // A second Print Screen while one is under way goes to the first.
        let Some(instance) = Instance::claim("glaze-capture", args.clone())? else { return Ok(()) };
        run(handle, &inbox, instance, &args)
    })
}

fn run(handle: Handle<Kept>, inbox: &Receiver<Kept>, mut instance: Instance, args: &[OsString]) -> Result<()> {
    let config = Config::load().map(|c| c.capture).unwrap_or_default();
    let mut capture = Capture { handle, with_pointer: config.cursor, config, stage: Stage::Over, taken: 0, keeping: 0 };
    capture.start(args)?;
    glaze_telemetry::report(glaze_telemetry::Event::FeatureUsed { feature: glaze_telemetry::Feature::Capture });
    while !capture.done() {
        while let Some((id, event)) = next_event() {
            capture.input(id, &event);
        }
        while let Ok(kept) = inbox.try_recv() {
            capture.kept(kept);
        }
        while let Some(args) = instance.next_args() {
            // Pressed again over the frozen screen: it is frozen already.
            if !matches!(capture.stage, Stage::Picking(..)) {
                capture.start(&args)?;
            }
        }
        let wake = capture.step()?;
        if !capture.done() {
            system::wake_at(wake);
            system::wait();
        }
    }
    Ok(())
}

impl Capture {
    fn done(&self) -> bool {
        matches!(self.stage, Stage::Over) && self.keeping == 0
    }

    fn start(&mut self, args: &[OsString]) -> Result<()> {
        // A card still showing isn't part of the next picture.
        self.clear();
        let after = |flag: &str| args.iter().position(|a| a == flag).map(|i| args.get(i + 1));
        if let Some(seconds) = after("--delay") {
            let seconds = seconds.and_then(|s| s.to_str()?.parse().ok()).context("--delay takes seconds")?;
            return self.wait(seconds);
        }
        if after("--display").is_some() {
            let displays = screen::freeze(self.with_pointer)?;
            let at = screen::pointer();
            let display = displays.iter().find(|d| d.holds(at)).unwrap_or(&displays[0]);
            return self.keep(display.image.clone(), display.at);
        }
        self.pick()
    }

    /// Takes our own windows off the screen, and waits until the screen shows that.
    fn clear(&mut self) {
        if !matches!(std::mem::replace(&mut self.stage, Stage::Over), Stage::Over) {
            // SAFETY: waits for the compositor, twice: the frame under way may still have us.
            unsafe {
                let _ = DwmFlush();
                let _ = DwmFlush();
            }
        }
    }

    fn wait(&mut self, seconds: u8) -> Result<()> {
        self.clear();
        let at = screen::pointer();
        let screen = screen_at(at.0, at.1);
        let ((left, top, right, _), scale) = (screen.work, screen.dpi as f32 / 96.0);
        let size = Countdown::SIZE.0 * scale;
        let place = Place {
            at: ((left + right - size as i32) / 2, top + (48.0 * scale) as i32),
            size: (size as u32, size as u32),
            scale,
        };
        let count = Overlay::new("Capture countdown", false, Countdown::new(seconds), place)?;
        self.stage = Stage::Waiting(count, Instant::now() + Duration::from_secs(seconds.into()));
        Ok(())
    }

    fn pick(&mut self) -> Result<()> {
        let displays: Vec<_> = screen::freeze(self.with_pointer)?.into_iter().map(Rc::new).collect();
        let at = screen::pointer();
        let here = displays.iter().position(|d| d.holds(at)).unwrap_or(0);
        let session = Session { here, with_pointer: self.with_pointer, displays: displays.len(), choice: None };
        let session = Rc::new(RefCell::new(session));
        let panes = displays
            .iter()
            .enumerate()
            .map(|(i, display)| {
                let picker = Picker::new(session.clone(), i, display.clone(), (i == here).then_some(at));
                let place =
                    Place { at: display.at, size: (display.image.width, display.image.height), scale: display.scale };
                Overlay::new("Capture", i == here, picker, place)
            })
            .collect::<Result<Vec<_>>>()?;
        self.stage = Stage::Picking(panes, session, displays);
        Ok(())
    }

    fn input(&mut self, id: glaze_app::glaze_ui::SurfaceId, event: &Event) {
        match &mut self.stage {
            Stage::Waiting(count, _) if count.id() == id => count.handle(event),
            Stage::Picking(panes, session, _) => {
                let before = session.borrow().here;
                if let Some(pane) = panes.iter_mut().find(|p| p.id() == id) {
                    pane.handle(event);
                }
                let here = session.borrow().here;
                if here != before {
                    // The bar and the lit window move to the display the pointer is on now.
                    panes[before].update(Picker::left);
                    panes[here].update(|_| {});
                }
            }
            Stage::Showing(card, _) if card.id() == id => {
                match event {
                    Event::Move(_) if card.touch(|c| c.hover(true)) => card.update(|_| {}),
                    Event::Leave if card.touch(|c| c.hover(false)) => card.update(|_| {}),
                    _ => {}
                }
                card.handle(event);
            }
            _ => {}
        }
    }

    /// Draws, and moves on once something has been decided. Returns when to look again.
    fn step(&mut self) -> Result<Option<Instant>> {
        match &mut self.stage {
            Stage::Waiting(count, until) => {
                if count.touch(|c| c.cancelled) {
                    self.stage = Stage::Over;
                    return Ok(None);
                }
                let left = until.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    self.clear();
                    self.pick()?;
                    return self.step();
                }
                let shown = left.as_secs_f32().ceil() as u8;
                if count.touch(|c| c.left) != shown {
                    count.update(|c| c.left = shown);
                }
                let next = *until - Duration::from_secs(u64::from(shown) - 1);
                Ok(count.frame()?.into_iter().chain([next]).min())
            }
            Stage::Picking(panes, session, displays) => {
                let Some(choice) = session.borrow_mut().choice.take() else {
                    let wakes = panes.iter_mut().map(Overlay::frame).collect::<Result<Vec<_>>>()?;
                    return Ok(wakes.into_iter().flatten().min());
                };
                let displays = std::mem::take(displays);
                match choice {
                    Choice::Cancel => self.stage = Stage::Over,
                    Choice::Later(seconds) => self.wait(seconds)?,
                    Choice::Pointer(on) => {
                        self.with_pointer = on;
                        self.clear();
                        self.pick()?;
                    }
                    Choice::Everything => {
                        let all = displays.iter().map(Rc::as_ref);
                        let image = Arc::new(screen::together(all));
                        self.keep(image, screen::pointer())?;
                    }
                    Choice::Area(display, area) => {
                        let display = &displays[display];
                        let image = if area == display.whole() {
                            display.image.clone()
                        } else {
                            let (x, y) = (area.left as u32, area.top as u32);
                            Arc::new(picture::crop(&display.image, x, y, area.width() as u32, area.height() as u32))
                        };
                        self.keep(image, display.at)?;
                    }
                }
                self.step()
            }
            Stage::Showing(card, image) => {
                if let Some(act) = card.touch(|c| c.act.take()) {
                    let saved = card.touch(|c| c.saved.clone());
                    let done = perform(act, card.hwnd(), image, saved.as_deref());
                    card.update(|c| match done {
                        Ok(Some(line)) => c.say(line),
                        Ok(None) => c.leave(),
                        Err(why) => c.say(format!("{why:#}")),
                    });
                }
                let wake = card.frame()?;
                // The clipboard is opened in the card's name, so its window stays for that long.
                if card.touch(|c| c.left()) && !card.animating() && self.keeping == 0 {
                    self.stage = Stage::Over;
                }
                Ok(wake)
            }
            Stage::Over => Ok(None),
        }
    }

    /// Copies and saves what was picked, as the person has set, and shows the card for it on
    /// the display `at` is on.
    fn keep(&mut self, image: Arc<Image>, at: (i32, i32)) -> Result<()> {
        self.stage = Stage::Over;
        let screen = screen_at(at.0, at.1);
        let ((_, _, right, bottom), scale) = (screen.work, screen.dpi as f32 / 96.0);
        let size = (card::SIZE.0 * scale, card::SIZE.1 * scale);
        let place = Place {
            at: (right - size.0 as i32, bottom - size.1 as i32),
            size: (size.0 as u32, size.1 as u32),
            scale,
        };
        let mut card = Overlay::new("Capture taken", false, Card::new(Some(small(&image, scale))), place)?;
        card.update(Card::show);
        let (config, owner, shot) = (self.config.clone(), card.hwnd().0 as isize, image.clone());
        self.taken += 1;
        self.keeping += 1;
        let taken = self.taken;
        self.handle.spawn("glaze-keep", move |handle| {
            handle.send(Kept { taken, ..keep(&shot, &config, HWND(owner as _)) });
        });
        self.stage = Stage::Showing(card, image);
        Ok(())
    }

    fn kept(&mut self, kept: Kept) {
        self.keeping -= 1;
        let Stage::Showing(card, _) = &mut self.stage else { return };
        if kept.taken != self.taken {
            return;
        }
        let line = match (&kept.copied, &kept.saved) {
            (Some(Err(why)), _) | (_, Some(Err(why))) => {
                log::warn!("keeping a capture: {why:#}");
                format!("{why:#}")
            }
            (Some(Ok(())), Some(Ok(_))) => "Copied and saved".into(),
            (Some(Ok(())), None) => "Copied".into(),
            (None, Some(Ok(_))) => "Saved".into(),
            (None, None) => "Edit it or copy it".into(),
        };
        card.update(|c| {
            c.say(line);
            c.saved = kept.saved.and_then(Result::ok);
        });
    }
}

fn keep(image: &Image, config: &CaptureConfig, owner: HWND) -> Kept {
    if !config.copy && !config.save {
        return Kept { taken: 0, copied: None, saved: None };
    }
    let png = match picture::encode(image, Format::Png) {
        Ok(png) => png,
        Err(why) => return Kept { taken: 0, copied: Some(Err(why)), saved: None },
    };
    Kept {
        taken: 0,
        copied: config.copy.then(|| picture::copy_with(owner, image, &png)),
        saved: config.save.then(|| {
            let folder = folder(config)?;
            let path = files::free_name(&folder, &name(SystemTime::now()), "png")?;
            picture::write(&png, &path)?;
            Ok(path)
        }),
    }
}

fn folder(config: &CaptureConfig) -> Result<PathBuf> {
    if let Some(folder) = &config.folder {
        return Ok(folder.into());
    }
    files::known(&FOLDERID_Screenshots)
        .or_else(|| files::known(&FOLDERID_Pictures).map(|p| p.join("Screenshots")))
        .context("Windows doesn't say where screenshots go. Choose a folder in Studio's settings.")
}

/// "Screenshot 2026-12-22 014532": sorts by time in any language.
fn name(at: SystemTime) -> String {
    let t = when::local(at);
    format!("Screenshot {}-{:02}-{:02} {:02}{:02}{:02}", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

/// The capture as the card shows it, in device pixels.
pub fn small(image: &Image, scale: f32) -> Image {
    let (w, h) = card::look_size(image.width as f32, image.height as f32, scale);
    picture::cover(image, w, h)
}

/// Does what a button of the card says. What comes back is the card's new line, or nothing when
/// it is done with.
fn perform(act: Act, owner: HWND, image: &Image, saved: Option<&Path>) -> Result<Option<String>> {
    match (act, saved) {
        (Act::Copy, _) => picture::copy(owner, image).map(|()| Some("Copied".into())),
        (Act::Reveal, Some(path)) => files::reveal(path).map(|()| None),
        (Act::Delete, Some(path)) => files::recycle(owner, &[path.to_owned()]).map(|_| None),
        (Act::Edit, saved) => edit(image, saved).map(|()| None),
        (Act::Reveal | Act::Delete, None) => Ok(None),
    }
}

/// Opens the capture in Photos' editor: by its file, or through a pipe when it was never saved.
fn edit(image: &Image, saved: Option<&Path>) -> Result<()> {
    const NO_WINDOW: u32 = 0x0800_0000;
    let mut photos = Command::new(std::env::current_exe()?.with_file_name("glaze-photos.exe"));
    photos.creation_flags(NO_WINDOW);
    if let Some(path) = saved {
        photos.arg("--edit").arg(path).spawn().context("Photos didn't open")?;
        return Ok(());
    }
    let mut photos = photos.arg("--capture").stdin(Stdio::piped()).spawn().context("Photos didn't open")?;
    let mut pipe = photos.stdin.take().context("Photos didn't take the capture")?;
    pipe.write_all(&picture::encode(image, Format::Png)?).context("Photos didn't take the capture")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_capture_is_saved_under_a_name_that_sorts_by_time_and_never_replaces_another() {
        let folder = std::env::temp_dir().join(format!("glaze-capture-test-{}", std::process::id()));
        let config = CaptureConfig { copy: false, folder: Some(folder.display().to_string()), ..Default::default() };
        let image = Image { width: 2, height: 1, pixels: vec![10, 20, 30, 255, 40, 50, 60, 255] };
        let paths = [(); 2].map(|()| keep(&image, &config, HWND::default()).saved.unwrap().unwrap());
        assert_ne!(paths[0], paths[1]);
        assert!(paths[0].file_name().unwrap().to_string_lossy().starts_with("Screenshot 20"));
        assert_eq!(picture::open(&paths[1]).unwrap().image.pixels, image.pixels);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn the_card_shows_a_whole_capture_of_any_shape() {
        for (w, h, shown) in [(2560, 1440, (276, 155)), (40, 30, (40, 30)), (300, 3000, (17, 172)), (3000, 2, (276, 1))] {
            let image = Image { width: w, height: h, pixels: vec![255; (w * h * 4) as usize] };
            let small = small(&image, 1.0);
            assert_eq!((small.width, small.height), shown);
        }
    }
}
