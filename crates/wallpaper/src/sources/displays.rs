//! A wallpaper of its own on some displays. The engine keeps drawing one source; this one hands
//! each screen to the part that shows there. Only made when `config.display_themes` asks for it.

use std::time::Duration;

use anyhow::Result;
use glaze_theme::LoadedTheme;
use windows::Win32::Foundation::HWND;

use super::{Broken, Frame, Redraw, Source, Visibility, stack};
use crate::gpu::Gpu;

/// One wallpaper and the screens it is on.
struct Part {
    source: Box<dyn Source>,
    /// Engine screen indices. The source counts its own screens from zero.
    screens: Vec<usize>,
    /// What its screens were last told.
    shown: Vec<Visibility>,
    /// Stops while none of its screens is live, as the engine's does while no screen is.
    clock: Duration,
    /// Engine clock of the frame it last drew, to keep its own pace beside a faster one.
    drawn: Option<Duration>,
}

impl Part {
    fn live(&self) -> bool {
        self.shown.contains(&Visibility::Live)
    }
}

pub struct Displays {
    /// The main wallpaper is the first, if it shows on any.
    parts: Vec<Part>,
    main: bool,
    /// The engine's clock at the last update.
    clock: Duration,
}

impl Displays {
    /// `main` on every screen, but for those with a wallpaper in `own` (one entry per screen).
    /// `load` makes a source for the given screens' windows. A wallpaper that doesn't load on its
    /// display leaves the main one there.
    pub fn load(
        main: &LoadedTheme,
        own: &[Option<LoadedTheme>],
        windows: &[HWND],
        mut load: impl FnMut(&LoadedTheme, &[HWND]) -> Result<Box<dyn Source>>,
    ) -> Result<Self> {
        let mut parts: Vec<Part> = Vec::new();
        let mut left: Vec<usize> = Vec::new();
        let mut done = vec![false; windows.len()];
        for screen in 0..windows.len() {
            if done[screen] {
                continue;
            }
            let Some(theme) = own.get(screen).and_then(Option::as_ref) else {
                left.push(screen);
                continue;
            };
            let same: Vec<usize> = (screen..windows.len())
                .filter(|&i| own.get(i).and_then(Option::as_ref).is_some_and(|t| t.dir == theme.dir))
                .collect();
            let hwnds: Vec<HWND> = same.iter().map(|&i| windows[i]).collect();
            for &i in &same {
                done[i] = true;
            }
            match load(theme, &hwnds) {
                Ok(source) => parts.push(Part::new(source, same)),
                Err(e) => {
                    log::error!("{} on its own display: {e:#}", theme.theme.name);
                    left.extend(same);
                }
            }
        }
        let shows_main = !left.is_empty();
        if shows_main {
            left.sort_unstable();
            let hwnds: Vec<HWND> = left.iter().map(|&i| windows[i]).collect();
            parts.insert(0, Part::new(load(main, &hwnds)?, left));
        }
        Ok(Self { parts, main: shows_main, clock: Duration::ZERO })
    }

    /// The part on `screen`, and which of its own screens that is.
    fn at(&self, screen: usize) -> Option<(usize, usize)> {
        self.parts.iter().enumerate().find_map(|(part, p)| {
            p.screens.iter().position(|&s| s == screen).map(|local| (part, local))
        })
    }

    /// Runs `f` with the source on `screen` and that source's index for it.
    fn with<T>(&mut self, screen: usize, f: impl FnOnce(&mut dyn Source, usize) -> T) -> Option<T> {
        let (part, local) = self.at(screen)?;
        Some(f(self.parts[part].source.as_mut(), local))
    }
}

impl Part {
    fn new(source: Box<dyn Source>, screens: Vec<usize>) -> Self {
        Self {
            shown: vec![Visibility::Live; screens.len()],
            source,
            screens,
            clock: Duration::ZERO,
            drawn: None,
        }
    }
}

impl Source for Displays {
    fn stack(&mut self) -> Option<&mut stack::StackSource> {
        // Layers are edited in place only in the main wallpaper.
        self.parts.first_mut().filter(|_| self.main)?.source.stack()
    }

    fn render_size(&self, screen: usize, size: (u32, u32)) -> (u32, u32) {
        self.at(screen)
            .map_or(size, |(part, local)| self.parts[part].source.render_size(local, size))
    }

    fn releasable(&self) -> bool {
        self.parts.iter().all(|part| part.source.releasable())
    }

    fn update(&mut self, gpu: &Gpu, clock: Duration) {
        let step = clock.saturating_sub(self.clock);
        self.clock = clock;
        for part in &mut self.parts {
            if part.live() {
                part.clock += step;
                part.source.update(gpu, part.clock);
            }
        }
    }

    fn render(&mut self, gpu: &Gpu, frame: Frame<'_>) {
        let Some((part, local)) = self.at(frame.screen) else {
            return Broken.render(gpu, frame);
        };
        let part = &mut self.parts[part];
        part.drawn = Some(self.clock);
        part.source.render(gpu, Frame { screen: local, clock: part.clock, ..frame });
    }

    /// The soonest any wallpaper in view needs. [`due`](Source::due) says whose frame it is.
    fn redraw(&self, clock: Duration) -> Redraw {
        let mut next = Redraw::OnChange;
        for part in self.parts.iter().filter(|part| part.live()) {
            next = match (next, part.source.redraw(part.clock)) {
                (Redraw::Every(a), Redraw::Every(b)) => Redraw::Every(a.min(b)),
                (every @ Redraw::Every(_), _) | (_, every @ Redraw::Every(_)) => every,
                (Redraw::At(a), Redraw::At(b)) => {
                    Redraw::At(a.min(clock + b.saturating_sub(part.clock)))
                }
                (Redraw::OnChange, Redraw::At(b)) => {
                    Redraw::At(clock + b.saturating_sub(part.clock))
                }
                (kept, Redraw::OnChange) => kept,
            };
        }
        next
    }

    fn due(&self, screen: usize, clock: Duration) -> bool {
        let Some((part, _)) = self.at(screen) else {
            return false;
        };
        let part = &self.parts[part];
        match part.source.redraw(part.clock) {
            // The engine wakes at the fastest pace, so a slower one takes the wake nearest its own.
            Redraw::Every(interval) => part
                .drawn
                .is_none_or(|drawn| drawn == clock || clock.saturating_sub(drawn) >= interval * 9 / 10),
            Redraw::At(at) => part.clock >= at,
            Redraw::OnChange => false,
        }
    }

    fn moving(&self, screen: usize, _clock: Duration) -> bool {
        self.at(screen).is_some_and(|(part, _)| {
            let part = &self.parts[part];
            part.source.redraw(part.clock) != Redraw::OnChange
        })
    }

    fn native(&self, screen: usize) -> bool {
        self.at(screen)
            .is_some_and(|(part, local)| self.parts[part].source.native(local))
    }

    fn take_dirty(&mut self, screen: usize) -> bool {
        self.with(screen, |source, local| source.take_dirty(local)).unwrap_or(false)
    }

    fn presented(&mut self, screen: usize) {
        self.with(screen, |source, local| source.presented(local));
    }

    fn layout(&mut self, screen: usize, hwnd: HWND, size: (u32, u32)) {
        self.with(screen, |source, local| source.layout(local, hwnd, size));
    }

    fn set_visibility(&mut self, screen: usize, hwnd: HWND, visibility: Visibility) {
        if let Some((part, local)) = self.at(screen) {
            let part = &mut self.parts[part];
            part.shown[local] = visibility;
            part.source.set_visibility(local, hwnd, visibility);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;

    type Log = Rc<RefCell<Vec<String>>>;

    /// Notes what it is asked, under its name.
    struct Fake {
        name: String,
        redraw: Redraw,
        log: Log,
    }

    impl Source for Fake {
        fn render(&mut self, _: &Gpu, _: Frame<'_>) {}
        fn redraw(&self, _: Duration) -> Redraw {
            self.redraw
        }
        fn native(&self, screen: usize) -> bool {
            self.name == "web" && screen == 0
        }
        fn presented(&mut self, screen: usize) {
            self.log.borrow_mut().push(format!("{} {screen}", self.name));
        }
    }

    fn theme(name: &str) -> LoadedTheme {
        let json = format!(r##"{{"name":"{name}","wallpaper":{{"kind":"stack","base":{{"kind":"color","color":"#000000"}}}}}}"##);
        LoadedTheme::parse(name.into(), &json).unwrap()
    }

    /// `own` names each screen's wallpaper; an empty name is the main one, "bad" doesn't load.
    fn displays(own: &[&str], pace: impl Fn(&str) -> Redraw) -> (Displays, Log) {
        let log = Log::default();
        let own: Vec<_> = own.iter().map(|name| (!name.is_empty()).then(|| theme(name))).collect();
        let windows = vec![HWND::default(); own.len()];
        let displays = Displays::load(&theme("main"), &own, &windows, |theme, _| {
            let name = theme.theme.name.clone();
            anyhow::ensure!(name != "bad", "doesn't load");
            Ok(Box::new(Fake { redraw: pace(&name), name, log: log.clone() }))
        })
        .unwrap();
        (displays, log)
    }

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn each_screen_gets_its_own_wallpaper_and_the_rest_keep_the_main_one() {
        let (mut all, log) = displays(&["", "web", "bad", "web", ""], |_| Redraw::OnChange);
        assert_eq!(all.parts.len(), 2, "one source for a wallpaper on two displays");
        for screen in 0..5 {
            all.presented(screen);
        }
        assert_eq!(*log.borrow(), ["main 0", "web 0", "main 1", "web 1", "main 2"]);
        assert!(all.native(1) && !all.native(3) && !all.native(0));
        assert_eq!(all.redraw(Duration::ZERO), Redraw::OnChange);
        assert!((0..5).all(|screen| !all.moving(screen, Duration::ZERO)));
    }

    #[test]
    fn a_still_one_stays_undrawn_beside_a_moving_one_and_each_keeps_its_pace() {
        let (mut all, _) = displays(&["", "fast", "slow"], |name| match name {
            "fast" => Redraw::Every(MS * 16),
            "slow" => Redraw::Every(MS * 32),
            _ => Redraw::OnChange,
        });
        let mut drawn = [0; 3];
        for tick in 0..100u32 {
            let clock = MS * 16 * tick;
            assert_eq!(all.redraw(clock), Redraw::Every(MS * 16));
            for screen in 0..3 {
                if all.due(screen, clock) {
                    drawn[screen] += 1;
                    let (part, _) = all.at(screen).unwrap();
                    all.parts[part].drawn = Some(clock);
                }
            }
        }
        assert_eq!(drawn, [0, 100, 50]);
        // Covering the fast one leaves only what is still seen.
        all.set_visibility(1, HWND::default(), Visibility::Hidden);
        assert_eq!(all.redraw(MS * 1_600), Redraw::Every(MS * 32));
        all.set_visibility(2, HWND::default(), Visibility::Hidden);
        assert_eq!(all.redraw(MS * 1_600), Redraw::OnChange);
    }

    #[test]
    fn a_slideshow_that_was_covered_waits_as_long_as_it_had_left() {
        let (mut all, _) = displays(&["", "slides"], |name| match name {
            "slides" => Redraw::At(MS * 5_000),
            _ => Redraw::OnChange,
        });
        // Its own clock stood still for the first two seconds.
        all.clock = MS * 2_000;
        assert_eq!(all.redraw(MS * 2_000), Redraw::At(MS * 7_000));
        assert!(!all.due(1, MS * 2_000));
        all.parts[1].clock = MS * 5_000;
        assert!(all.due(1, MS * 7_000) && !all.due(0, MS * 7_000));
    }
}
