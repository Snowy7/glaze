use crate::{
    action::{self, Action},
    fixture,
    glaze::{Edit, Measurement, Reading},
    indexing::{self, Plan},
    performance::History,
    rows::{Column, Page, Table},
    sample::{Id, Sample, Sampler, Task},
    services::{self, Service, Verb},
    startup::{self, Startup},
    view,
};
use anyhow::Result;
use glaze_app::{
    Handle, Model, Pool, Window,
    glaze_ui::{
        Image, dialog,
        el::{El, VirtualRows},
    },
    picture,
};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

pub enum Message {
    Journal(Result<bool>),
    Sample(u64, Result<Arc<Sample>>),
    Services(u64, Result<Vec<Service>>),
    Startup(u64, Result<Vec<Startup>>),
    Icon(String, Option<Arc<Image>>),
    Done(Result<Effect>),
    Dump(Task, std::path::PathBuf),
    Program(String),
    Folder(std::path::PathBuf),
}
pub enum Effect {
    Matches(String, HashSet<Id>),
    Note(String),
    Refresh,
    Review(Prompt),
    Saved(Option<String>),
    Index(bool, Result<()>),
    Roster(Vec<Service>),
    Closed(Vec<Task>),
}
pub enum Prompt {
    Mode(Verb, String),
    About(crate::about::About),
    Restart(Task),
    Freeze(Task),
    Close(Vec<Task>),
    Affinity(Task, usize, usize),
    Columns,
    Ended(String, String),
    Priority,
    Run,
    End(Vec<Task>),
    Index(Plan),
    Efficiency(Edit),
}
#[derive(Default)]
pub struct Run {
    pub exe: String,
    pub args: String,
    pub admin: bool,
}
pub struct App {
    pub window: Window,
    handle: Handle<Message>,
    pub fixture: bool,
    pub page: Page,
    pub columns: [Option<Vec<Column>>; 2],
    pub table: Table,
    pub rows: VirtualRows,
    pub sample: Arc<Sample>,
    pub history: History,
    pub device: String,
    pub small: bool,
    previous_size: Option<(i32, i32, i32, i32)>,
    pub cores: bool,
    pub services: Vec<Service>,
    pub startup: Vec<Startup>,
    pub menu: Option<(f32, f32)>,
    pub prompt: Option<Prompt>,
    pub run: Run,
    pub paused: bool,
    pub visible: bool,
    pub busy: bool,
    pub loading: bool,
    pub notice: String,
    pub reports: Vec<Reading>,
    pub measurement: Option<Measurement>,
    pub history_id: Option<String>,
    pub restore: bool,
    pub tick: u64,
    pub due: Instant,
    version: u64,
    pending: bool,
    sampler: Pool<Option<(u64, Option<usize>)>>,
    icons: RefCell<HashMap<String, Option<Arc<Image>>>>,
    images: Pool<String>,
    pub requested: HashSet<Id>,
    host: Option<Service>,
}
impl App {
    pub fn new(args: &[String], handle: Handle<Message>) -> Result<Self> {
        let fixture = args.iter().any(|a| a == "--fixture");
        let sampler = Pool::new(&handle, "tasks-sample", 1, |version, h| {
            // PDH handles and the reusable system buffer stay on their single worker.
            thread_local! {static SAMPLER:RefCell<Option<Sampler>>=const{RefCell::new(None)};}
            SAMPLER.with_borrow_mut(|slot| match version {
                Some((v, gpu)) => h.send(Message::Sample(
                    v,
                    slot.get_or_insert_with(Sampler::default).read(gpu),
                )),
                None => *slot = None,
            });
        });
        let images = Pool::new(&handle, "tasks-icons", 1, |path: String, h| {
            let image = picture::icon(path.as_ref(), 32).map(Arc::new);
            h.send(Message::Icon(path, image));
        });
        let mut app = Self {
            window: Window::default(),
            handle,
            fixture,
            page: Page::Processes,
            columns: Default::default(),
            table: Table::default(),
            rows: VirtualRows::new(40.),
            sample: Arc::default(),
            history: History::default(),
            device: "CPU".into(),
            small: false,
            previous_size: None,
            cores: false,
            services: vec![],
            startup: vec![],
            menu: None,
            prompt: None,
            run: Run::default(),
            paused: false,
            visible: true,
            busy: false,
            loading: true,
            notice: String::new(),
            reports: vec![],
            measurement: None,
            history_id: None,
            restore: false,
            tick: 0,
            due: Instant::now(),
            version: 0,
            pending: false,
            sampler,
            images,
            icons: Default::default(),
            requested: Default::default(),
            host: None,
        };
        if fixture {
            for i in 0..60 {
                let mut s = fixture::sample(i);
                if args.iter().any(|a| a == "--empty") {
                    s.tasks.clear()
                }
                if args.iter().any(|a| a == "--one") {
                    s.tasks.truncate(1)
                }

                app.history.record(&s, 1740000000 + i as u64);
                app.sample = Arc::new(s);
            }
        }
        app.opened(args);
        Ok(app)
    }
    pub fn icon(&self, path: &str) -> Option<Arc<Image>> {
        if self.fixture || !self.visible || path.as_bytes().get(1) != Some(&b':') {
            return None;
        }
        let mut icons = self.icons.borrow_mut();
        if let Some(image) = icons.get(path) {
            return image.clone();
        }
        icons.insert(path.into(), None);
        self.images.push(path.to_string());
        None
    }

    pub fn storage(&mut self, path: String) {
        self.work(move || {
            std::process::Command::new(std::env::current_exe()?.with_file_name("glaze-files.exe"))
                .args(["--storage", &path])
                .spawn()?;
            Ok(Effect::Refresh)
        });
    }
    pub fn inspect_history(&mut self, p: &crate::performance::Program) {
        if self.sample.tasks.iter().any(|t| t.id == p.id) {
            self.go(Page::Details);
            self.filter(&p.id.0.to_string());
            self.table.matches = Some(HashSet::from([p.id]));
            self.arrange(false);
            self.table.selected = Some(format!("pid-{}-{}", p.id.0, p.id.1));
        } else {
            self.prompt = Some(Prompt::Ended(
                p.name.clone(),
                format!("PID {} · {}", p.id.0, p.status(self.history.last())),
            ));
        }
    }
    pub fn toggle_small(&mut self) {
        if !self.small {
            self.go(Page::Processes);
            self.small = true;
            self.table.filter = crate::rows::Filter::Apps;
            self.arrange(false);
            if !self.window.is_maximized()
                && let Some((x, y, w, h)) = self.window.placed()
            {
                self.previous_size = Some((x, y, w, h));
                let scale = self.window.scale();
                self.window
                    .place((x, y, (560. * scale) as i32, (510. * scale) as i32));
            }
        } else {
            self.go(Page::Processes);
        }
    }
    pub fn go(&mut self, page: Page) {
        self.history.reset();
        if self.small {
            self.small = false;
            if let Some(bounds) = self.previous_size.take() {
                self.window.place(bounds);
            } else if let Some((x, y, _, _)) = self.window.placed() {
                let scale = self.window.scale();
                self.window
                    .place((x, y, (1120. * scale) as i32, (740. * scale) as i32));
            }
        }
        self.version += 1;
        self.pending = false;
        self.sampler.keep(0);
        self.page = page;
        self.menu = None;
        self.measurement = None;
        self.notice.clear();
        self.host = None;
        self.prompt = None;
        self.table = Table::default();
        self.rows = VirtualRows::new(40.);
        if page.process() || page == Page::Users {
            self.table.sort(Column::Memory);
        }
        self.services = vec![];
        self.startup = vec![];
        if !page.process() {
            self.icons.borrow_mut().clear();
            self.images.keep(0);
        }
        if page == Page::Glaze && !self.fixture {
            self.handle.spawn("tasks-journal", |h| {
                h.send(Message::Journal(
                    indexing::journal().map(|path| path.exists()),
                ))
            });
        }
        self.loading =
            self.sample.tasks.is_empty() || matches!(page, Page::Startup | Page::Services);
        self.arrange(false);
        self.refresh();
    }
    pub fn arrange(&mut self, freeze: bool) {
        self.table.arrange(
            self.page,
            &self.sample,
            &self.services,
            &self.startup,
            freeze,
        );
        self.rows
            .set_keys(self.table.rows.iter().map(|r| r.key.clone()));
        if self.table.selected.is_none() {
            self.menu = None
        }
    }

    pub fn lookup(&mut self, query: &str) {
        let q = query.trim().trim_matches('"');
        if !matches!(self.page, Page::Processes | Page::Details)
            || !(q.starts_with(':') || q.starts_with("port:") || q.as_bytes().get(1) == Some(&b':'))
        {
            return;
        }
        let snapshot = self.sample.clone();
        let key = self.table.query.clone();
        let q = q.to_string();
        self.work(move || Ok(Effect::Matches(key, crate::lookup::lookup(&q, &snapshot)?)));
    }
    pub fn filter(&mut self, q: &str) {
        self.host = None;
        if self.table.matches.take().is_some() {
            self.notice.clear()
        }
        self.table.query = q.into();
        self.table.selected = None;
        self.arrange(false);
        if let Some(first) = self.table.rows.first() {
            self.rows.reveal(first.key.clone());
        }
    }
    pub fn toggle(&mut self, id: Id) {
        if !self.table.expanded.remove(&id) {
            self.table.expanded.insert(id);
        }
        self.arrange(true);
    }
    pub fn pause(&mut self) {
        self.paused = !self.paused;
        self.suspend();
        if !self.paused {
            self.refresh();
        }
    }
    fn suspend(&mut self) {
        self.version += 1;
        self.pending = false;
        self.measurement = None;
        self.sampler.keep(0);
    }
    pub fn interval(&self) -> Option<Duration> {
        if !self.visible || self.fixture || self.paused {
            return None;
        }
        Some(Duration::from_secs(1))
    }
    pub fn refresh(&mut self) {
        if self.fixture {
            if self.page == Page::Services {
                self.services = fixture::services();
            }
            if self.page == Page::Startup {
                self.startup = fixture::startup();
            }
            self.loading = false;
            self.arrange(false);
            return;
        }
        if !self.visible || self.pending {
            return;
        }
        self.pending = true;
        let v = self.version;
        self.tick += 1;
        self.due = Instant::now() + self.interval().unwrap_or_default();
        let gpu = if self.page == Page::Performance {
            self.device
                .strip_prefix("GPU ")
                .and_then(|n| n.parse().ok())
        } else {
            None
        };
        self.sampler.push(Some((v, gpu)));
        match self.page {
            Page::Startup => self.handle.spawn("tasks-startup", move |h| {
                h.send(Message::Startup(v, startup::list()))
            }),
            Page::Services => self.handle.spawn("tasks-services", move |h| {
                h.send(Message::Services(v, services::list(true)))
            }),
            _ => {}
        }
    }
    pub fn timer(&mut self) {
        if self.pending {
            self.tick += 1;
            self.due = Instant::now() + Duration::from_secs(1);
        } else if matches!(self.page, Page::Services | Page::Startup)
            && !(self.page == Page::Services && self.tick.is_multiple_of(10))
        {
            self.pending = true;
            self.tick += 1;
            self.due = Instant::now() + Duration::from_secs(1);
            self.sampler.push(Some((self.version, None)));
        } else {
            self.refresh();
        }
    }
    fn work(&mut self, f: impl FnOnce() -> Result<Effect> + Send + 'static) {
        self.menu = None;
        if self.fixture {
            self.notice = "Preview only".into();
            return;
        }
        if self.busy {
            return;
        }
        self.busy = true;
        self.notice.clear();
        self.handle.spawn("tasks-action", move |h| {
            use windows::Win32::System::Com::{
                COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize,
            };
            // SAFETY: shell operations such as Properties require an STA on this fresh worker.
            let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();
            h.send(Message::Done(f()));
            if com {
                // SAFETY: balance only a successful initialization.
                unsafe {
                    CoUninitialize();
                }
            }
        });
    }

    pub fn about(&mut self) {
        let Some(row) = self.table.selected() else {
            return;
        };
        let task = row.task(&self.sample);
        if self.fixture {
            self.prompt = Some(Prompt::About(crate::about::About {
                name: task.info.name.clone(),
                folder: r"C:\Apps".into(),
                publisher: "Canvas Software".into(),
                signature: "Verified locally",
                provider: None,
                answer: String::new(),
            }));
        } else {
            self.work(move || {
                Ok(Effect::Review(Prompt::About(crate::about::About::read(
                    &task,
                ))))
            });
        }
    }
    pub fn ask(&mut self) {
        if let Some(Prompt::About(mut info)) = self.prompt.take() {
            self.work(move || {
                info.ask()?;
                Ok(Effect::Review(Prompt::About(info)))
            });
        }
    }
    pub fn affinity(&mut self) {
        let Some(row) = self.table.selected() else {
            return;
        };
        let task = row.task(&self.sample);
        self.work(move || {
            let (current, all) = action::affinity(&task)?;
            Ok(Effect::Review(Prompt::Affinity(task, current, all)))
        });
    }
    pub fn dump(&mut self) {
        if self.fixture {
            return;
        }
        let Some(row) = self.table.selected() else {
            return;
        };
        let task = row.task(&self.sample);
        let h = self.handle.clone();
        self.window.modal(move |_| {
            if let Some(path) = dialog::save_file(
                "Save diagnostic dump",
                None,
                &format!("process-{}.dmp", task.id.0),
            ) {
                h.send(Message::Dump(task, path));
            }
        })
    }
    pub fn act(&mut self, action: Action) {
        let Some(r) = self.table.selected() else {
            return;
        };
        let t = r.task(&self.sample);
        self.work(move || Ok(Effect::Note(action::perform(&t, action)?)));
    }
    pub fn ending(&self) -> bool {
        self.table
            .selected()
            .is_some_and(|r| self.requested.contains(&self.sample.tasks[r.index()].id))
    }
    pub fn end(&mut self, all: bool) {
        self.menu = None;
        let Some(row) = self.table.selected() else {
            return;
        };
        let tasks: Vec<_> = row
            .members
            .iter()
            .take(if all { usize::MAX } else { 1 })
            .map(|&i| self.sample.tasks[i].clone())
            .collect();
        let t = &tasks[0];
        if t.info.protected {
            self.notice = "Windows, another account or the Glaze desktop needs this one.".into();
            return;
        }
        // Without a window there is nobody to ask, so only the question here is left.
        if self.ending() || t.window.is_none() {
            self.prompt = Some(Prompt::End(tasks));
        } else if tasks.iter().any(action::unsaved) {
            self.prompt = Some(Prompt::Close(tasks))
        } else {
            self.close_tasks(tasks);
        }
    }
    fn close_tasks(&mut self, tasks: Vec<Task>) {
        self.work(move || {
            for p in tasks.iter().filter(|p| p.window.is_some()) {
                action::perform(p, Action::Close)?;
            }
            Ok(Effect::Closed(tasks))
        });
    }
    pub fn change_service(&mut self, verb: Verb) {
        let Some(row) = self.table.selected() else {
            return;
        };
        let name = self.services[row.index()].name.clone();
        if matches!(verb, Verb::Automatic | Verb::Manual | Verb::Disabled) {
            self.prompt = Some(Prompt::Mode(verb, name));
            return;
        }
        self.work(move || {
            services::change(verb, &name)?;
            Ok(Effect::Refresh)
        });
    }
    pub fn toggle_startup(&mut self, i: usize) {
        let item = self.startup[i].clone();
        self.work(move || {
            item.toggle()?;
            Ok(Effect::Refresh)
        });
    }
    pub fn drill(&mut self) {
        let Some(row) = self.table.selected() else {
            return;
        };
        if self.page == Page::Users {
            let owner = row.title.clone();
            self.go(Page::Details);
            self.table.owner = Some(owner);
            self.arrange(false);
        } else if self.page == Page::Services {
            let service = self.services[row.index()].clone();
            if self.fixture {
                self.go(Page::Details);
                self.filter(&service.pid.to_string());
            } else {
                self.go(Page::Details);
                self.table.query = service.pid.to_string();
                self.host = Some(service);
                self.table.rows.clear();
                self.rows.set_keys(Vec::<String>::new());
            }
        }
    }
    pub fn measure(&mut self) {
        self.work(|| Ok(Effect::Roster(services::list(false)?)));
    }
    pub fn efficiency(&mut self, undo: bool) {
        let id = if undo { self.history_id.clone() } else { None };
        self.work(move || Ok(Effect::Review(Prompt::Efficiency(Edit::review(id)?))));
    }
    pub fn index(&mut self) {
        if self.restore {
            self.work(|| {
                Ok(Effect::Review(Prompt::Index(Plan::read(
                    &indexing::journal()?,
                )?)))
            });
        } else if !self.fixture {
            let h = self.handle.clone();
            self.window.modal(move |_| {
                if let Some(p) = dialog::pick_folder("Choose a build or cache folder", None) {
                    h.send(Message::Folder(p));
                }
            });
        }
    }
    pub fn browse(&mut self) {
        if self.fixture {
            return;
        }
        let h = self.handle.clone();
        self.window.modal(move |_| {
            if let Some(p) = dialog::pick_files("Choose a program", None, false).first() {
                h.send(Message::Program(p.display().to_string()));
            }
        });
    }
    pub fn confirm(&mut self) {
        match self.prompt.take() {
            Some(Prompt::Close(tasks)) => self.close_tasks(tasks),
            Some(Prompt::Mode(verb, name)) => self.work(move || {
                services::change(verb, &name)?;
                Ok(Effect::Refresh)
            }),
            Some(Prompt::Freeze(task)) => {
                self.work(move || Ok(Effect::Note(action::perform(&task, Action::Freeze(true))?)))
            }
            Some(Prompt::Restart(task)) => self.work(move || {
                action::restart(&task)?;
                Ok(Effect::Refresh)
            }),
            Some(Prompt::Affinity(task, mask, _)) => self.work(move || {
                Ok(Effect::Note(action::perform(
                    &task,
                    Action::Affinity(mask),
                )?))
            }),
            Some(Prompt::About(_)) => {}
            Some(Prompt::End(tasks)) => self.work(move || {
                action::end(&tasks)?;
                Ok(Effect::Refresh)
            }),
            Some(Prompt::Index(plan)) => self.work(move || {
                let path = indexing::journal()?;
                let result = plan.apply(&path);
                // A partial rollback also leaves a journal that needs a Restore action.
                Ok(Effect::Index(path.exists(), result))
            }),
            Some(Prompt::Efficiency(edit)) => self.work(move || Ok(Effect::Saved(edit.apply()?))),
            Some(Prompt::Columns | Prompt::Priority | Prompt::Ended(..)) => {}
            Some(Prompt::Run) => {
                let r = std::mem::take(&mut self.run);
                self.work(move || {
                    action::run(&r.exe, &r.args, r.admin)?;
                    Ok(Effect::Refresh)
                });
            }
            None => {}
        }
    }
    fn receive(&mut self, message: Message) -> Result<()> {
        match message {
            Message::Sample(v, result) if v == self.version => {
                self.pending = false;
                if !matches!(self.page, Page::Services | Page::Startup) {
                    self.loading = false;
                }
                let sample = result?;
                if sample.cpu.unwrap_or_default() >= 90.
                    && self.sample.cpu.is_some_and(|v| v < 75.)
                    && self.notice.is_empty()
                {
                    self.notice =
                        "CPU just passed 90%. Select CPU to see which processes were busiest."
                            .into();
                }
                self.history.push(&sample);
                if let Some(m) = &mut self.measurement
                    && let Some(report) = m.push(&sample)
                {
                    if self.reports.len() == 2 {
                        self.reports.clear()
                    }
                    self.reports.push(report);
                    self.measurement = None;
                }
                self.requested
                    .retain(|id| sample.tasks.iter().any(|t| t.id == *id));
                self.sample = sample;
                if let Some(service) = &self.host {
                    if let Some(p) = self.sample.tasks.iter().find(|p| service.hosts(p.id)) {
                        self.table.selected = Some(format!("pid-{}-{}", p.id.0, p.id.1));
                    } else {
                        self.table.query.clear();
                        self.host = None;
                        self.notice = "The service host has exited.".into();
                    }
                }
                if self.icons.borrow().len() > 128 {
                    let live: HashSet<_> = self.sample.tasks.iter().map(|t| &t.info.path).collect();
                    self.icons.borrow_mut().retain(|k, _| live.contains(k));
                }
                self.arrange(self.table.selected.is_some() || over_window());
            }
            Message::Services(v, r) if v == self.version => {
                self.loading = false;
                self.services = r?;
                self.arrange(self.table.selected.is_some() || over_window());
            }
            Message::Startup(v, r) if v == self.version => {
                self.loading = false;
                self.startup = r?;
                self.arrange(false);
            }
            Message::Icon(path, image) => {
                if let Some(slot) = self.icons.borrow_mut().get_mut(&path) {
                    *slot = image;
                }
            }
            Message::Journal(exists) => self.restore = exists?,
            Message::Dump(task, path) => self.work(move || {
                action::dump(&task, &path)?;
                Ok(Effect::Note(format!("Saved {}", path.display())))
            }),
            Message::Program(file) => self.run.exe = file,
            Message::Folder(path) => {
                self.work(move || Ok(Effect::Review(Prompt::Index(indexing::review(path)?))))
            }
            Message::Done(r) => {
                self.busy = false;
                match r? {
                    Effect::Matches(q, ids) => {
                        if self.table.query == q && self.page.process() {
                            self.table.matches = Some(ids);
                            self.arrange(false);
                            self.notice="Snapshot of open files or TCP listeners. Press Enter to check again.".into();
                        }
                    }
                    Effect::Note(note) => self.notice = note,
                    Effect::Review(p) => self.prompt = Some(p),
                    Effect::Refresh => self.refresh(),
                    Effect::Saved(id) => {
                        self.history_id = id;
                        self.notice = "Settings saved".into();
                    }
                    Effect::Index(restore, result) => {
                        self.restore = restore;
                        result?;
                    }
                    Effect::Roster(roster)
                        if self.page == Page::Glaze && self.visible && !self.paused =>
                    {
                        self.measurement = Some(Measurement {
                            roster,
                            readings: vec![],
                            start: Instant::now(),
                        });
                    }
                    Effect::Roster(_) => {}
                    Effect::Closed(tasks) => {
                        self.requested.extend(tasks.iter().map(|p| p.id));
                        self.notice =
                            "Close requested. If the app stays open, you can force it to quit."
                                .into();
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}
fn over_window() -> bool {
    use windows::Win32::{Foundation::POINT, UI::WindowsAndMessaging::*};
    let mut point = POINT::default();
    let mut pid = 0;
    // SAFETY: one hit test per sample. No pointer tracking or wakeups when the list is idle.
    unsafe {
        if GetCursorPos(&mut point).is_ok() {
            GetWindowThreadProcessId(WindowFromPoint(point), Some(&mut pid));
        }
    }
    pid == std::process::id()
}
impl Model for App {
    type Message = Message;
    fn window(&mut self) -> &mut Window {
        &mut self.window
    }
    fn view(&self) -> El<Self> {
        view::page(self)
    }
    fn message(&mut self, message: Message) {
        if let Err(e) = self.receive(message) {
            self.notice = glaze_app::explain(&e);
        }
    }
    fn resized(&mut self) {
        self.rows.invalidate();
    }
    fn shown(&mut self, visible: bool) {
        self.visible = visible;
        self.suspend();
        if !visible {
            self.sampler.push(None);
            self.images.keep(0);
            self.icons.borrow_mut().clear();
        }
        if visible && !self.paused {
            self.refresh();
        }
    }
    fn opened(&mut self, args: &[String]) {
        if args.iter().any(|a| a == "--small") {
            if !self.small {
                self.toggle_small()
            }
            return;
        }
        self.go(if args.iter().any(|a| a == "--performance") {
            Page::Performance
        } else {
            Page::Processes
        });
    }
}
