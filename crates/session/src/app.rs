use crate::{
    catalog::{self, Action, Art, Item},
    native, view,
    workspace::{self, Session, Target},
};
use anyhow::{Result, ensure};
use glaze_app::{
    Handle, Model, Pool, Window,
    glaze_ui::{
        Image,
        el::{El, VirtualRows},
    },
};
use glaze_bars::flyouts::index::{History, epoch_ms};
use std::{path::PathBuf, sync::Arc};
use windows::Win32::Foundation::HWND;

pub enum Message {
    Attached(isize),
    Started(Result<Arc<Session>>),
    Prepared(Result<()>),
    Exited(u32),
    Ended(Result<()>, bool),
    Cycle(bool),
    CycleEnd,
    Activated,
    Refresh,
    Windows(Result<Vec<Target>>),
    Programs(Vec<Item>, Option<History>),
    Files(String, Option<Vec<Item>>),
    Launched(PathBuf),
    Icon(PathBuf, Option<Arc<Image>>),
    Wallpaper(Option<Arc<Image>>),
    Displays,
    Screens(u64, Result<Option<native::Screens>>),
    Clock,
    Home,
    Return,
    Error(anyhow::Error),
    Failed(anyhow::Error),
    GuardFailed(anyhow::Error),
}

struct Shell {
    name: String,
    host: u32,
    armed: bool,
    generation: u64,
    screens: Option<native::Screens>,
}

#[derive(PartialEq)]
pub enum FileStatus {
    Idle,
    Searching,
    Offline,
}

pub struct App {
    pub window: Window,
    handle: Handle<Message>,
    pub hwnd: HWND,
    pub thumbs: native::Thumbnails,
    pub visible: bool,
    shell: Option<Shell>,
    session: Option<Arc<Session>>,
    pub fixture: bool,
    pub preview_running: bool,
    pub launcher: bool,
    side_fixture: bool,
    pub wallpaper: Option<Arc<Image>>,
    pub busy: bool,
    pub confirm: bool,
    pub note: Option<String>,
    pub query: String,
    pub windows: Vec<Target>,
    scanning: bool,
    dirty: bool,
    apps: Vec<Item>,
    pub loading: bool,
    pub items: Vec<Item>,
    pub selected: usize,
    pub group: Option<String>,
    pub cycling: bool,
    switching: bool,
    pub window_count: usize,
    pub file_status: FileStatus,
    files: Vec<Item>,
    search: Option<Pool<String>>,
    history: History,
    save: Option<Pool<History>>,
    pub rows: VirtualRows,
    pub menu: Option<(Item, f32, f32)>,
    pub art: Option<Art>,
}

impl App {
    pub fn new(args: &[String], handle: Handle<Message>) -> Result<Self> {
        // A headless input script must never create a live session.
        let fixture = args.first().is_some_and(|a| a == "--fixture")
            || std::env::args().any(|a| matches!(a.as_str(), "--snap" | "--tree" | "--script"));
        let sample = args.get(1).map(String::as_str).unwrap_or("start");
        let shell = match args {
            _ if fixture => None,
            [mode, name, pid] if mode == "--workspace" => {
                let host = pid.parse()?;
                workspace::validate(name, host)?;
                Some(Shell {
                    name: name.clone(),
                    host,
                    armed: false,
                    generation: 0,
                    screens: None,
                })
            }
            _ => {
                ensure!(args.is_empty() || fixture, "Unknown arguments");
                None
            }
        };
        let launcher = shell.is_some() || fixture && sample.starts_with("shell");
        let running = fixture && sample != "start";
        let mut window = Window::default();
        if launcher {
            window.focus("launcher");
        }
        if !fixture {
            if launcher {
                window.toggle_fullscreen();
            }
            let h = handle.clone();
            // The frame runs modal requests only after presenting and showing its first frame.
            window.modal(
                move |hwnd| match native::install(hwnd, launcher, h.clone()) {
                    Ok(()) => h.send(Message::Attached(hwnd.0 as _)),
                    Err(why) => h.send(Message::Failed(why)),
                },
            );
        }
        let mut app = Self {
            window,
            hwnd: HWND::default(),
            thumbs: Default::default(),
            visible: true,
            window_count: 0,
            group: None,
            cycling: false,
            switching: false,
            file_status: FileStatus::Idle,
            files: vec![],
            history: History::default(),
            search: None,
            save: None,
            shell,
            session: None,
            fixture,
            preview_running: running,
            launcher,
            side_fixture: fixture && sample == "side",
            wallpaper: None,
            busy: false,
            confirm: false,
            note: None,
            query: String::new(),
            windows: vec![],
            scanning: false,
            dirty: false,
            apps: vec![],
            loading: false,
            items: vec![],
            selected: 0,
            rows: VirtualRows::new(if launcher { 46. } else { 32. }),
            menu: None,
            art: (!fixture && launcher).then(|| Art::new(&handle)),
            handle,
        };
        if fixture {
            let n = if sample.ends_with("empty") || !running {
                0
            } else if sample.ends_with("one") {
                1
            } else if sample.ends_with("many") {
                70
            } else {
                2
            };
            let long_title = "Spring exhibition — A collection of photographs, sketches and field notes from the northern coast — Project archive";
            app.windows = (0..n)
                .map(|i| Target {
                    app: ["Notes", "Files", "Photos", "Terminal", "Calendar", "Media"]
                        [i as usize % 6]
                        .into(),
                    title: match i {
                        0 if n != 2 => long_title.into(),
                        0 => "Project notes".into(),
                        1 => "Documents".into(),
                        _ => format!(
                            "{} · Project {i}",
                            ["Notes", "Files", "Photos", "Terminal", "Calendar", "Media"]
                                [i as usize % 6]
                        ),
                    },
                    hwnd: i,
                    pid: 0,
                })
                .collect();
            if launcher && !sample.ends_with("empty") {
                app.apps = [
                    "Files",
                    "Photos",
                    "Terminal",
                    "Calendar",
                    "Notes",
                    "Capture",
                    "Media",
                    "Calculator",
                    "Settings",
                    "Task Manager",
                    "Music",
                    "Clock",
                ]
                .iter()
                .map(|s| Item::App((*s).into(), PathBuf::new(), None))
                .collect();
                if n > 10 {
                    for i in 1..=48 {
                        app.apps
                            .push(Item::App(format!("Design tool {i}"), PathBuf::new(), None));
                    }
                }
            }
            app.rank(true);
        }
        if launcher || app.side_fixture {
            app.handle.spawn("session-wallpaper", move |h| {
                h.send(Message::Wallpaper(catalog::wallpaper(fixture)))
            });
            app.reload();
        }
        Ok(app)
    }

    pub fn running(&self) -> bool {
        self.preview_running || self.session.is_some()
    }

    pub fn start(&mut self) {
        if self.busy {
            return;
        }
        if self.fixture {
            self.preview_running = true;
            return;
        }
        self.busy = true;
        self.note = None;
        let old = self.session.clone();
        self.handle.spawn("session-start", move |h| {
            let session = match old {
                Some(old) if old.running() => Ok(old),
                old => Session::start(old.as_deref()),
            };
            h.send(Message::Started(session));
        });
    }

    pub fn end(&mut self, closing: bool) {
        if self.busy {
            return;
        }
        if self.fixture {
            if !self.windows.is_empty() {
                self.note =
                    Some("Close the apps on the other desktop before ending the session.".into());
                return;
            }
            self.preview_running = false;
            self.windows.clear();
            return;
        }
        if let Some(session) = self.session.clone() {
            self.busy = true;
            self.handle.spawn("session-end", move |h| {
                h.send(Message::Ended(session.end(), closing))
            });
        }
    }

    pub fn reload(&mut self) {
        if self.fixture {
            return;
        }
        self.refresh();
        if self.launcher && !self.loading {
            self.loading = true;
            let initial = self.apps.is_empty();
            self.handle.spawn("session-apps", move |h| {
                let history = initial.then(|| {
                    glaze_bars::files::local("session-launches.json")
                        .map(|p| History::load(&p))
                        .unwrap_or_default()
                });
                h.send(Message::Programs(catalog::programs(), history))
            });
        }
    }

    fn refresh(&mut self) {
        if self.fixture || !self.visible || (!self.launcher && self.session.is_none()) {
            return;
        }
        if self.scanning {
            self.dirty = true;
            return;
        }
        self.scanning = true;
        let session = self.session.clone();
        self.handle.spawn("session-windows", move |h| {
            h.send(Message::Windows(
                session.map_or_else(workspace::windows, |s| s.windows()),
            ));
        });
    }

    pub fn rank(&mut self, reset: bool) {
        let mut next;
        if self.launcher && self.query.trim().is_empty() {
            if self
                .group
                .as_ref()
                .is_some_and(|g| !self.windows.iter().any(|w| &w.app == g))
            {
                self.group = None;
            }
            let capacity = if self.cycling {
                usize::MAX
            } else {
                view::layout(self).windows
            };
            next = catalog::overview(&self.windows, capacity, self.group.as_deref());
            self.window_count = next.len();
            next.extend(self.apps.iter().cloned());
        } else {
            self.window_count = 0;
            next = catalog::ranked(&self.windows, &self.apps, &self.query);
            if self.launcher {
                let q = self.query.trim().to_lowercase();
                next.extend(
                    [Action::Return, Action::Refresh, Action::Switch]
                        .into_iter()
                        .filter(|a| *a != Action::Switch || !self.windows.is_empty())
                        .map(Item::Action)
                        .filter(|item| item.title().to_lowercase().contains(&q)),
                );
                next.extend(self.files.iter().cloned());
            }
        }
        self.selected = if reset {
            0
        } else {
            self.items
                .get(self.selected)
                .and_then(|old| next.iter().position(|item| item == old))
                .unwrap_or(0)
        };
        self.items = next;
        self.rows.set_keys((0..self.items.len()).map(view::row_key));
        if reset {
            self.select(0);
        }
    }

    fn order_apps(&mut self) {
        let history = &self.history;
        self.apps.sort_by_cached_key(|item| {
            let recent = match item {
                Item::App(_, path, _) => history
                    .recent
                    .iter()
                    .find(|r| std::path::Path::new(&r.path) == path),
                _ => None,
            };
            std::cmp::Reverse(recent.map(|r| (r.count, r.last)))
        });
    }
    pub fn filter(&mut self, q: &str) {
        self.query = q.into();
        self.cycling = false;
        self.switching = false;
        self.group = None;
        self.note = None;
        self.files.clear();
        if let Some(search) = &self.search {
            search.keep(0);
        }
        self.file_status = FileStatus::Idle;
        if !q.trim().is_empty() {
            if self.fixture {
                self.files = ["Project brief.pdf", "Research notes.md", "Sketches.png"]
                    .into_iter()
                    .filter(|s| s.to_lowercase().contains(&q.to_lowercase()))
                    .map(|s| {
                        Item::File(s.into(), PathBuf::from(format!(r"C:\Examples\{s}")), false)
                    })
                    .collect();
            } else {
                self.file_status = FileStatus::Searching;
                self.search
                    .get_or_insert_with(|| {
                        Pool::new(&self.handle, "session-files", 1, |q: String, h| {
                            let files = catalog::files_matching(&q);
                            h.send(Message::Files(q, files));
                        })
                    })
                    .push(q.into());
            }
        }
        self.rank(true)
    }
    pub fn cycle(&mut self, reverse: bool) {
        let count = self.windows.len();
        if count == 0 {
            return;
        }
        let was = self.cycling;
        let selected = self.selected;
        if !was {
            self.filter("");
            self.cycling = true;
            self.rank(true);
        }
        let i = if was {
            selected % count
        } else if reverse {
            0
        } else {
            count - 1
        };
        self.select(if reverse {
            (i + count - 1) % count
        } else {
            (i + 1) % count
        });
        self.window.focus("launcher");
    }
    pub fn close_target(&mut self, t: &Target) {
        self.menu = None;
        if !self.launcher || !self.windows.contains(t) {
            return;
        }
        if self.fixture {
            self.windows.retain(|w| w != t);
            self.rank(false);
        } else if let Err(e) = t.close() {
            self.note = Some(e.to_string());
            self.refresh();
        }
    }
    pub fn select(&mut self, index: usize) {
        self.selected = index.min(self.items.len().saturating_sub(1));
        if !self.items.is_empty() {
            self.rows.reveal(view::row_key(self.selected));
        }
    }

    pub fn open(&mut self, item: &Item) {
        self.menu = None;
        self.note = None;
        match item {
            Item::Group(t, _) => {
                self.group = Some(t.app.clone());
                self.rank(true);
                self.window.focus("launcher");
            }
            Item::Action(Action::Switch) => self.cycle(false),
            Item::Action(Action::Refresh) => {
                self.filter("");
                self.reload();
            }
            Item::Action(Action::Return) => self.back(),
            _ if self.fixture => {}
            Item::File(_, path, folder) => {
                let (path, folder) = (path.clone(), *folder);
                self.handle.spawn("session-open", move |h| {
                    let open = || -> Result<()> {
                        if folder {
                            std::process::Command::new(
                                std::env::current_exe()?.with_file_name("glaze-files.exe"),
                            )
                            .arg(path)
                            .spawn()?;
                        } else {
                            catalog::open(&path, None)?;
                        }
                        Ok(())
                    };
                    if let Err(why) = open() {
                        h.send(Message::Error(why))
                    }
                });
            }
            Item::Window(target) => {
                if self.cycling {
                    self.filter("");
                }
                if let Err(why) = target.activate() {
                    self.note = Some(why.to_string());
                    self.refresh();
                }
            }
            Item::App(_, path, args) => {
                let (path, args) = (path.clone(), *args);
                self.handle.spawn("session-launch", move |h| {
                    match catalog::open(&path, args) {
                        Ok(()) => h.send(Message::Launched(path)),
                        Err(why) => h.send(Message::Error(why)),
                    }
                });
            }
        }
    }

    pub fn back(&mut self) {
        if let Some(shell) = &self.shell
            && let Err(why) = workspace::back(&shell.name)
        {
            self.note = Some(why.to_string());
        }
    }

    fn fail(&mut self, why: anyhow::Error) {
        self.note = Some(why.to_string());
        if let Some(shell) = &self.shell {
            let _ = workspace::back(&shell.name);
            if !shell.armed {
                self.window.close();
            }
        }
    }

    fn clock(&mut self, visible: bool) {
        if let Some(shell) = &self.shell {
            self.visible = visible && workspace::input().as_deref() == Some(&shell.name);
            if !self.visible {
                self.switching = false;
                self.thumbs.retain(&[]);
            }
            native::clock(self.hwnd, self.visible);
        }
    }
}

impl Model for App {
    type Message = Message;
    fn window(&mut self) -> &mut Window {
        &mut self.window
    }
    fn view(&self) -> El<Self> {
        if self.side_fixture {
            view::side(&self.window, &self.wallpaper, |_| {}, |_| {})
        } else if self.launcher {
            view::launcher(self)
        } else {
            view::preview(self)
        }
    }
    fn resized(&mut self) {
        if self.launcher {
            self.rank(false);
        }
    }
    fn shown(&mut self, visible: bool) {
        self.clock(visible);
    }
    fn may_close(&mut self) -> bool {
        if self.busy {
            return false;
        }
        if let Some(shell) = &self.shell {
            // Keep the last return control alive if Windows refuses the switch.
            if workspace::input().as_deref() == Some(&shell.name)
                && let Err(why) = workspace::back(&shell.name)
            {
                self.note = Some(why.to_string());
                return false;
            }
            // Veto on enumeration failure too. A session must never close over an app.
            return workspace::windows().is_ok_and(|windows| windows.is_empty());
        } else if self.session.is_some() {
            self.end(true);
            return false;
        }
        true
    }

    fn message(&mut self, msg: Message) {
        match msg {
            Message::Attached(address) => {
                self.hwnd = HWND(address as _);
                if self.launcher {
                    self.message(Message::Displays);
                    self.clock(true);
                }
            }
            Message::Started(Ok(session)) => {
                if !self
                    .session
                    .as_ref()
                    .is_some_and(|old| Arc::ptr_eq(old, &session))
                {
                    let watched = session.clone();
                    self.handle.spawn("session-exit", move |h| {
                        watched.watch();
                        h.send(Message::Exited(watched.id()));
                    });
                }
                self.session = Some(session.clone());
                self.handle.spawn("session-prepare", move |h| {
                    h.send(Message::Prepared(session.prepare()))
                });
            }
            Message::Started(Err(why))
            | Message::Prepared(Err(why))
            | Message::Ended(Err(why), _) => {
                self.busy = false;
                self.note = Some(why.to_string());
                self.refresh();
            }
            Message::Prepared(Ok(())) => {
                self.busy = false;
                if let Some(session) = &self.session {
                    self.note = session.enter(self.hwnd).err().map(|why| why.to_string());
                }
                self.refresh();
            }
            Message::Exited(id) => {
                if !self.busy
                    && self
                        .session
                        .as_ref()
                        .is_some_and(|s| s.id() == id && !s.running())
                {
                    self.note =
                        Some("The shell closed. Resume to reopen it, or end the session.".into());
                    self.refresh();
                }
            }
            Message::Ended(Ok(()), close) => {
                self.busy = false;
                self.session = None;
                self.windows.clear();
                self.rank(true);
                self.note = None;
                if close {
                    self.window.close();
                }
            }
            Message::Clock => self.clock(true),
            Message::Cycle(backward) => {
                if self.menu.is_none() {
                    self.cycle(backward);
                    self.switching = self.cycling;
                }
            }
            Message::CycleEnd => {
                if std::mem::take(&mut self.switching)
                    && self.menu.is_none()
                    && let Some(Item::Window(t)) = self.items.get(self.selected).cloned()
                {
                    self.open(&Item::Window(t));
                }
            }
            Message::Activated => {
                self.clock(true);
                self.refresh();
            }
            Message::Refresh => self.refresh(),
            Message::Windows(result) => {
                self.scanning = false;
                if self.launcher || self.running() {
                    match result {
                        Ok(windows) if windows != self.windows => {
                            self.windows = windows;
                            self.rank(false);
                        }
                        Err(e) => self.note = Some(e.to_string()),
                        _ => {}
                    }
                }
                if std::mem::take(&mut self.dirty) {
                    self.refresh();
                }
            }
            Message::Files(q, result) => {
                if q == self.query {
                    self.file_status = if result.is_none() {
                        FileStatus::Offline
                    } else {
                        FileStatus::Idle
                    };
                    self.files = result.unwrap_or_default();
                    self.rank(false);
                }
            }
            Message::Launched(path) => {
                let name = path.to_string_lossy();
                self.history.record(&name, &name, epoch_ms());
                let save = self.save.get_or_insert_with(|| {
                    Pool::new(&self.handle, "session-history", 1, |history: History, _| {
                        if let Ok(path) = glaze_bars::files::local("session-launches.json") {
                            history.save(&path);
                        }
                    })
                });
                save.keep(0);
                save.push(self.history.clone());
                self.order_apps();
                self.rank(false);
            }
            Message::Programs(apps, history) => {
                if let Some(history) = history {
                    self.history = history;
                }
                self.loading = false;
                self.apps = apps;
                self.order_apps();
                self.rank(false);
            }
            Message::Icon(path, icon) => {
                if let Some(art) = &self.art {
                    art.put(path, icon);
                }
            }
            Message::Wallpaper(image) => {
                self.wallpaper = image;
                if !self.hwnd.is_invalid() && self.shell.is_some() {
                    self.message(Message::Displays);
                }
            }
            Message::Displays => {
                if let Some(shell) = &mut self.shell {
                    shell.generation += 1;
                    match native::arrange(self.hwnd) {
                        Ok(places) => native::sides(
                            places,
                            self.wallpaper.clone(),
                            &self.handle,
                            shell.generation,
                        ),
                        Err(why) => self.fail(why),
                    }
                }
            }
            Message::Screens(generation, result) => {
                if let Some(shell) = &mut self.shell
                    && generation == shell.generation
                {
                    match result {
                        Ok(screens) => {
                            shell.screens = screens;
                            if !shell.armed {
                                shell.armed = true;
                                let (name, host, address) =
                                    (shell.name.clone(), shell.host, self.hwnd.0 as isize);
                                self.handle.spawn("session-arm", move |h| {
                                    if let Err(why) = workspace::arm(name, host, HWND(address as _))
                                    {
                                        h.send(Message::GuardFailed(why));
                                    }
                                });
                            }
                        }
                        Err(why) => self.fail(why),
                    }
                }
            }
            Message::Home => {
                self.menu = None;
                self.filter("");
                native::foreground(self.hwnd);
                self.window.focus("launcher");
                self.refresh();
            }
            Message::Return => self.back(),
            Message::Error(why) => self.note = Some(why.to_string()),
            Message::Failed(why) => self.fail(why),
            Message::GuardFailed(why) => {
                if let Some(shell) = &mut self.shell {
                    shell.armed = false;
                }
                self.fail(why);
            }
        }
    }
}

pub struct Side {
    window: Window,
    handle: Handle<Message>,
    wallpaper: Option<Arc<Image>>,
}

impl Side {
    pub fn new(handle: Handle<Message>, wallpaper: Option<Arc<Image>>) -> Self {
        Self {
            window: Window::default(),
            handle,
            wallpaper,
        }
    }
    pub fn home(&mut self) {
        self.handle.send(Message::Home);
    }
    pub fn back(&mut self) {
        self.handle.send(Message::Return);
    }
}
impl Model for Side {
    type Message = ();
    fn window(&mut self) -> &mut Window {
        &mut self.window
    }
    fn message(&mut self, _: ()) {}
    fn view(&self) -> El<Self> {
        view::side(&self.window, &self.wallpaper, Self::home, Self::back)
    }
}
