use crate::{
    state::{self, Clock, Item, Kind},
    time::{self, City},
    view,
};
use anyhow::Result;
use glaze_app::{
    Handle, Model, Window,
    glaze_ui::{
        FileWatch,
        el::{self, Clipboard, El},
    },
};
use std::time::Duration;
use windows::{Win32::Media::Audio::*, core::HSTRING};

#[derive(Clone, Copy, PartialEq)]
pub enum Page {
    Alarms,
    Timers,
    Stopwatch,
    World,
}
use Page::*;
pub const PAGES: [Page; 4] = [Alarms, Timers, Stopwatch, World];

pub enum Message {
    Watching(Result<FileWatch>),
    Changed,
    Data(Result<Clock>),
    Cities(Vec<City>),
    Ring(Result<Option<Item>>),
    Timeout,
}

type Change = Box<dyn FnOnce(&mut Clock) -> Result<()> + Send>;

pub struct App {
    pub window: Window,
    handle: Handle<Message>,
    pub page: Page,
    pub clock: Clock,
    pub cities: Vec<City>,
    pub input: String,
    pub edit: Option<Item>,
    pub shift: i32,
    pub now: i64,
    pub error: String,
    pub busy: bool,
    pub ring: Option<Item>,
    pub card: bool,
    pub pinned: Option<u64>,
    restore: Option<(i32, i32, i32, i32)>,
    fixture: bool,
    visible: bool,
    watcher: Option<FileWatch>,
    closing: bool,
    reload: bool,
}

impl App {
    pub fn new(args: &[String], handle: Handle<Message>, fixture: bool) -> Result<Self> {
        let now = time::now();
        let cmd = args.join(" ").replace("--fixture", "").trim().to_owned();
        let card = cmd.starts_with("--ring");
        let mut app = Self {
            window: Window::default(),
            handle,
            page: Alarms,
            clock: Clock::default(),
            cities: vec![],
            input: String::new(),
            edit: None,
            shift: 0,
            now,
            error: String::new(),
            busy: false,
            ring: None,
            card,
            pinned: None,
            restore: None,
            fixture,
            visible: true,
            watcher: None,
            closing: false,
            reload: false,
        };
        if card {
            app.window.set_topmost(true);
            if fixture {
                app.ring = Some(Item {
                    name: "Morning walk".into(),
                    ..Item::alarm(450)
                });
            } else {
                let id = cmd.strip_prefix("--ring ").unwrap_or_default().parse()?;
                app.busy = true;
                app.handle.spawn("clock-ring", move |h| {
                    let mut item = None;
                    let r = state::change(|c| {
                        item = c.fire(id, time::now())?;
                        Ok(())
                    });
                    h.send(Message::Ring(r.map(|_| item)))
                });
            }
            return Ok(app);
        }
        if fixture {
            if args.iter().any(|s| s == "--fixture") {
                app.sample()?
            }
        } else {
            app.handle.spawn("clock-watch", |h| {
                let notify = h.clone();
                h.send(Message::Watching(state::path().and_then(|path| {
                    FileWatch::new(&path, move || notify.send(Message::Changed))
                })));
            });
        }
        if !app.told(&cmd) && !fixture {
            app.refresh()
        }
        if fixture && cmd == "edit" {
            app.editor(Item::alarm(450))
        }
        Ok(app)
    }
    /// What it was started with: a page's name, or a timer or an alarm to set. Whether it set one.
    fn told(&mut self, cmd: &str) -> bool {
        self.switch(match cmd.split_whitespace().next() {
            Some("timers" | "timer") => Timers,
            Some("stopwatch") => Stopwatch,
            Some("world") => World,
            Some(_) => Alarms,
            None => return false,
        });
        if !cmd.starts_with("timer ") && !cmd.starts_with("alarm ") {
            return false;
        }
        match Item::parse(cmd) {
            Ok(item) => self.add(item),
            Err(e) => {
                if self.page == Alarms {
                    self.editor(Item::alarm(420))
                }
                self.input = cmd.split_once(' ').map_or("", |(_, s)| s).to_owned();
                self.error = e.to_string();
            }
        }
        true
    }
    fn sample(&mut self) -> Result<()> {
        for (name, m, days, on) in [
            ("Wind down", 1350, 127, false),
            ("Lunch", 750, 31, true),
            ("Morning walk", 450, 31, true),
        ] {
            self.clock.save(
                Item {
                    name: name.into(),
                    kind: Kind::Alarm { minute: m, days },
                    ..Item::alarm(m)
                },
                self.now,
            )?;
            if !on {
                self.clock.items[0].due = None
            }
        }
        self.clock.save(Item::focus(4), self.now - 450000)?;
        self.clock
            .save(Item::parse("timer Bread 45 min")?, self.now - 1600000)?;
        self.clock.items[0].toggle(self.now)?;
        self.clock
            .save(Item::parse("timer Tea 4 min")?, self.now - 48000)?;
        self.clock.watch.started = Some(self.now - 108321);
        self.clock.watch.laps = vec![23400, 50880, 71200, 94120];
        self.clock.cities = [
            ("London", "GMT Standard Time"),
            ("Tokyo", "Tokyo Standard Time"),
            ("New York", "Eastern Standard Time"),
        ]
        .map(|(n, z)| (n.into(), z.into()))
        .into();
        Ok(())
    }
    pub fn load_cities(&self) {
        self.handle
            .spawn("clock-cities", |h| h.send(Message::Cities(time::cities())))
    }
    pub fn switch(&mut self, page: Page) {
        self.page = page;
        self.edit = None;
        self.input.clear();
        self.error.clear();
        self.shift = 0;
        if page == World && self.cities.is_empty() {
            self.load_cities()
        }
        if matches!(page, Timers | World) {
            self.window.focus("input")
        }
        self.now = time::now();
    }
    fn interval(&self) -> u64 {
        match self.page {
            _ if !self.visible || self.edit.is_some() => 0,
            Stopwatch if self.clock.watch.started.is_some() => 32,
            Timers
                if self.clock.items.iter().any(|i| {
                    self.pinned.is_none_or(|id| i.id == id)
                        && matches!(i.kind, Kind::Timer { .. })
                        && i.due.is_some_and(|at| at > self.now)
                }) =>
            {
                1000
            }
            World if !self.input.is_empty() => 0,
            Alarms | World => 1000,
            _ => 0,
        }
    }
    pub fn update(&mut self, edit: impl FnOnce(&mut Clock) -> Result<()> + Send + 'static) {
        self.apply(Box::new(edit))
    }
    fn apply(&mut self, edit: Change) {
        if self.busy {
            return;
        }
        self.error.clear();
        self.busy = true;
        if self.fixture {
            let mut c = self.clock.clone();
            self.message(Message::Data(edit(&mut c).map(|_| c)));
        } else {
            self.handle.spawn("clock-save", move |h| {
                h.send(Message::Data(state::change(edit)))
            });
        }
    }
    pub fn refresh(&mut self) {
        self.update(|c| c.recover(time::now()));
    }
    pub fn editor(&mut self, item: Item) {
        if let Kind::Alarm { minute, .. } = item.kind {
            self.input = view::hm(minute);
            self.edit = Some(item);
            self.window.focus("input");
            self.now = time::now()
        }
    }
    pub fn add(&mut self, item: Item) {
        self.update(move |c| c.save(item, time::now()));
    }
    pub fn submit(&mut self) {
        if self.busy {
            return;
        }
        if let Some(mut i) = self.edit.clone() {
            let Kind::Alarm { days, .. } = i.kind else {
                return;
            };
            match time::alarm(&self.input) {
                Ok(minute) => {
                    i.kind = Kind::Alarm { minute, days };
                    if i.name.trim().is_empty() {
                        i.name = "Alarm".into()
                    }
                    self.add(i)
                }
                Err(e) => {
                    self.error = e.to_string();
                    return;
                }
            }
        } else if self.page == Timers {
            match time::timer(&self.input) {
                Ok((n, d)) => self.add(Item::timer(n, d)),
                Err(e) => {
                    self.error = e.to_string();
                    return;
                }
            }
        } else if self.page == World && !self.input.trim().is_empty() {
            let city = self
                .matches()
                .next()
                .map(|c| (c.name.clone(), c.id.clone()));
            let Some(city) = city else { return };
            self.city(city)
        } else {
            return;
        }
        self.edit = None;
        self.input.clear();
    }
    pub fn matches(&self) -> impl Iterator<Item = &City> {
        let q = self.input.trim().to_lowercase();
        let mut found: Vec<_> = self
            .cities
            .iter()
            .filter_map(|c| {
                let name = c.name.to_lowercase();
                let rank = if name == q {
                    0
                } else if name.starts_with(&q) {
                    1
                } else if name.contains(&q) {
                    2
                } else if c.id.to_lowercase().contains(&q) {
                    3
                } else {
                    return None;
                };
                Some((rank, c))
            })
            .collect();
        found.sort_by_key(|p| p.0);
        found.into_iter().map(|(_, city)| city)
    }
    pub fn city(&mut self, city: (String, String)) {
        self.input.clear();
        self.update(move |c| {
            if !c.cities.contains(&city) {
                c.cities.push(city)
            }
            Ok(())
        });
    }
    pub fn toggle(&mut self, id: u64) {
        self.update(move |c| c.item(id)?.toggle(time::now()))
    }
    pub fn remove(&mut self, id: u64) {
        self.update(move |c| {
            c.items.retain(|i| i.id != id);
            Ok(())
        });
    }
    pub fn pin(&mut self, id: u64) {
        if self.pinned.take().is_some() {
            if let Some(rect) = self.restore.take() {
                self.window.place(rect)
            }
            self.window.set_topmost(false);
        } else {
            self.restore = self.window.placed();
            if let Some((x, y, _, _)) = self.restore {
                let s = self.window.scale();
                self.window.place((x, y, (400. * s) as _, (255. * s) as _));
            }
            self.pinned = Some(id);
            self.window.set_topmost(true);
        }
        self.now = time::now();
    }
    pub fn start(&mut self) {
        let now = time::now();
        self.update(move |c| {
            c.watch.toggle(now);
            Ok(())
        })
    }
    pub fn lap(&mut self) {
        let now = time::now();
        self.update(move |c| {
            if c.watch.started.is_some() {
                c.watch.laps.push(c.watch.at(now))
            }
            Ok(())
        })
    }
    pub fn copy(&self) {
        if self.fixture {
            return;
        }
        let watch = &self.clock.watch;
        let mut out = format!(
            "Total\t{}\r\nLap\tSplit\tTotal\r\n",
            view::watch(watch.at(time::now()))
        );
        for (i, split) in watch.splits().into_iter().enumerate() {
            out.push_str(&format!(
                "{}\t{}\t{}\r\n",
                i + 1,
                view::watch(split),
                view::watch(watch.laps[i])
            ))
        }
        el::SystemClipboard.set(&out)
    }
    pub fn finish(&mut self, snooze: bool, missed: bool) {
        let Some(item) = self.ring.clone() else {
            self.window.close();
            return;
        };
        if self.busy {
            return;
        }
        if !self.fixture {
            // SAFETY: a null name stops this process's asynchronous sound.
            unsafe {
                let _ = PlaySoundW(None, None, SND_ASYNC);
            }
        }
        if !snooze && !missed {
            self.window.close();
            return;
        }
        self.closing = true;
        self.update(move |c| {
            if snooze {
                c.snooze(&item, time::now())?
            } else {
                c.miss(item.name)
            }
            Ok(())
        })
    }
}

impl Model for App {
    type Message = Message;
    fn window(&mut self) -> &mut Window {
        &mut self.window
    }
    fn view(&self) -> El<Self> {
        let page = view::page(self);
        let ms = self.interval();
        if self.fixture || self.card || ms == 0 {
            return page;
        }
        // A fresh key re-arms stillkit's one-shot wake without a polling thread.
        page.child(
            el::el()
                .size(0.)
                .key(format!("tick/{}", self.now))
                .on_timeout(Duration::from_millis(ms), |m: &mut App| m.now = time::now()),
        )
    }
    fn opened(&mut self, args: &[String]) {
        self.told(&args.join(" "));
    }
    fn shown(&mut self, visible: bool) {
        self.visible = visible;
        self.now = time::now()
    }
    fn may_close(&mut self) -> bool {
        self.closing = self.busy;
        !self.busy
    }
    fn message(&mut self, msg: Message) {
        match msg {
            Message::Watching(Ok(watcher)) => self.watcher = Some(watcher),
            Message::Watching(Err(_)) => {
                self.error = "Press F5 to see changes from other windows.".into()
            }
            Message::Changed => {
                if self.busy {
                    self.reload = true
                } else {
                    self.refresh()
                }
            }
            Message::Cities(c) => {
                self.cities = c;
                if self.cities.is_empty() {
                    self.error = "Windows could not list cities. Press F5 to try again.".into()
                }
            }
            Message::Data(result) => {
                self.busy = false;
                match result {
                    Ok(c) => {
                        self.clock = c;
                        if self.closing {
                            self.window.close();
                            return;
                        }
                    }
                    Err(e) => {
                        self.error = glaze_app::explain(&e);
                        self.closing = false;
                    }
                }
                self.now = time::now();
                if std::mem::take(&mut self.reload) {
                    self.refresh()
                }
            }
            Message::Ring(r) => {
                self.busy = false;
                match r {
                    Ok(Some(item)) => {
                        let sound = item.sound;
                        self.ring = Some(item);
                        self.handle.spawn("clock-sound", move |h| {
                            let file = std::env::var_os("WINDIR")
                                .map(std::path::PathBuf::from)
                                .unwrap_or_default()
                                .join(format!(r"Media\Alarm{sound:02}.wav"));
                            // SAFETY: Windows copies the file name, and this worker belongs to the ring card.
                            unsafe {
                                let _ = PlaySoundW(
                                    &HSTRING::from(file.as_os_str()),
                                    None,
                                    SND_ASYNC | SND_LOOP | SND_FILENAME,
                                );
                            }
                            std::thread::sleep(Duration::from_secs(60));
                            h.send(Message::Timeout)
                        });
                    }
                    Ok(None) => self.window.close(),
                    Err(e) => self.error = glaze_app::explain(&e),
                }
            }
            Message::Timeout => self.finish(false, true),
        }
    }
}
