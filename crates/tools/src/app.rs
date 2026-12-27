use crate::{
    admin::Task,
    devices::{self, Device},
    disks::{self, Disk, Volume},
    events::{self, Filter, Groups},
    fixture, regfile,
    registry::{self as reg, Change, Key, Value},
    system::{self, Action, Entry},
    view,
};
use anyhow::{Context, Result, ensure};
use glaze_app::{
    Handle, Model, Window,
    glaze_ui::{
        dialog,
        el::{Clipboard, El, SystemClipboard, VirtualRows},
    },
};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Clone, Copy, PartialEq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Page {
    #[default]
    Registry,
    Events,
    Devices,
    Disks,
    Variables,
    Hosts,
    Scheduled,
    Connections,
    Startup,
    Fonts,
}
impl Page {
    pub const ALL: [Page; 10] = [
        Self::Registry,
        Self::Events,
        Self::Devices,
        Self::Disks,
        Self::Variables,
        Self::Hosts,
        Self::Scheduled,
        Self::Connections,
        Self::Startup,
        Self::Fonts,
    ];
    pub fn title(self) -> &'static str {
        match self {
            Self::Registry => "Registry",
            Self::Events => "Events",
            Self::Devices => "Devices",
            Self::Disks => "Disks",
            Self::Variables => "Variables",
            Self::Hosts => "Hosts",
            Self::Scheduled => "Scheduled tasks",
            Self::Connections => "Connections",
            Self::Startup => "Start-up",
            Self::Fonts => "Fonts",
        }
    }
}
pub enum Message {
    Plug,
    Update(u64, Box<dyn FnOnce(&mut App) + Send>),
    Finished(u64, Result<()>),
    Action(Result<bool>, String, Task, bool),
    Import(Result<Vec<Change>>, String),
    File(PathBuf, bool),
    Saved(Result<()>),
    Channels(Result<Vec<String>>),
}
#[derive(Clone)]
pub enum Prompt {
    Edit(Entry),
    History,
    Search,
    Filters,
    Logs,
    Value(Option<Value>),
    Key(bool),
    Delete(Option<Value>),
    Device(devices::Action, Device),
    Disk(disks::Action, Disk, Volume),
    Confirm(String, String, Task, bool),
}
/// The registry menu that is open; the last two where the pointer asked for them, a key's with
/// the path of that key: the tree itself stays until something is chosen.
#[derive(Clone, PartialEq)]
pub enum Opened {
    More,
    Favourites,
    Key(String, f32, f32),
    Value(f32, f32),
}
#[derive(Default)]
pub struct State {
    pub page: Page,
    pub all: Vec<Entry>,
    pub shown: Vec<usize>,
    pub sentence: String,
    pub names: std::collections::HashMap<String, String>,
    pub updating: bool,
    pub tick: u64,
    pub path: String,
    pub address: String,
    pub key: Key,
    pub back: Vec<String>,
    pub forward: Vec<String>,
    pub favourites: Vec<String>,
    pub completion: Vec<String>,
    pub find: String,
    pub searching: bool,
    pub hits: Vec<(String, String)>,
    pub selected: usize,
    pub reveal_value: Option<String>,
    pub filter: Filter,
    pub draft: Filter,
    pub channels: Vec<String>,
    pub groups: Groups,
    pub devices: Vec<Device>,
    pub hidden: bool,
    pub disks: Vec<Disk>,
    pub query: String,
    pub loading: bool,
    pub busy: bool,
    pub error: String,
    pub notice: String,
    pub prompt: Option<Prompt>,
    pub menu: Option<Opened>,
    pub input: String,
    pub name: String,
    pub ty: u32,
    pub invalid: String,
    pub history: Vec<(String, Task)>,
    pub device_undo: Option<(String, Task)>,
    pub preview: String,
    pub plug: usize,
}
pub struct App {
    pub window: Window,
    handle: Handle<Message>,
    pub s: State,
    pub rows: VirtualRows,
    version: u64,
    cancel: Arc<AtomicBool>,
    complete: Arc<AtomicBool>,
    watch: Option<devices::Watch>,
}
impl std::ops::Deref for App {
    type Target = State;
    fn deref(&self) -> &State {
        &self.s
    }
}
impl std::ops::DerefMut for App {
    fn deref_mut(&mut self) -> &mut State {
        &mut self.s
    }
}
fn update(h: &Handle<Message>, v: u64, f: impl FnOnce(&mut App) + Send + 'static) {
    h.send(Message::Update(v, Box::new(f)))
}
fn favourites() -> Result<PathBuf> {
    Ok(glaze_config::dir()?.join("registry-favourites.json"))
}
impl App {
    pub fn new(args: &[String], handle: Handle<Message>) -> Result<Self> {
        let mut m = Self {
            window: Window::default(),
            handle,
            s: State::default(),
            rows: VirtualRows::new(46.),
            version: 0,
            cancel: Arc::default(),
            complete: Arc::default(),
            watch: None,
        };
        if args.iter().any(|s| s == "--fixture") {
            m.preview = args
                .iter()
                .find_map(|s| s.strip_prefix("--state="))
                .filter(|s| !s.is_empty())
                .unwrap_or("ready")
                .to_string();
            m.favourites = vec![
                r"HKEY_CURRENT_USER\Software\Glaze".into(),
                r"HKEY_LOCAL_MACHINE\Software".into(),
            ];
        } else {
            m.handle.spawn("registry-favourites", |h| {
                let fav = favourites()
                    .ok()
                    .and_then(|p| std::fs::read(p).ok())
                    .and_then(|b| serde_json::from_slice(&b).ok())
                    .unwrap_or_default();
                update(h, 0, move |m| m.favourites = fav)
            });
        }
        m.opened(args);
        Ok(m)
    }
    pub fn stop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.complete.store(true, Ordering::Relaxed);
        self.version += 1;
        self.loading = false;
        if self.searching || self.page == Page::Events {
            self.reset_rows()
        }
    }
    pub fn go(&mut self, page: Page) {
        self.page = page;
        self.reveal_value = None;
        self.prompt = None;
        self.query.clear();
        self.notice.clear();
        self.searching = false;
        self.selected = 0;
        self.plug = 0;
        if page == Page::Devices && self.preview.is_empty() {
            if self.watch.is_none() {
                self.watch = devices::Watch::new(self.handle.clone())
            }
        } else {
            self.watch = None
        }
        self.refresh()
    }
    pub fn refresh(&mut self) {
        self.stop();
        self.prompt = None;
        self.cancel = Arc::default();
        self.error.clear();
        self.loading = true;
        self.completion.clear();
        self.address = self.path.clone();
        self.selected = 0;
        self.key = Key::default();
        self.groups = Groups::default();
        self.devices.clear();
        self.disks.clear();
        self.all.clear();
        self.shown.clear();
        self.updating = false;
        self.names.clear();
        self.hits.clear();
        self.rows = VirtualRows::new(46.);
        if !self.preview.is_empty() {
            self.preview_data();
            return;
        }
        let version = self.version;
        let active = self.cancel.clone();
        let page = self.page;
        let path = self.path.clone();
        let filter = self.filter.clone();
        let hidden = self.hidden;
        let query = self.query.to_lowercase();
        let find = self.searching.then(|| self.find.to_lowercase());
        self.handle.spawn("system-read", move |h| {
            let running = || !active.load(Ordering::Relaxed);
            let result = (|| -> Result<()> {
                match page {
                    Page::Registry => {
                        if let Some(term) = find {
                            let mut batch = vec![];
                            let mut first = true;
                            let skipped = reg::walk(
                                &path,
                                running,
                                |p, k| {
                                    if p.rsplit('\\')
                                        .next()
                                        .is_some_and(|n| n.to_lowercase().contains(&term))
                                    {
                                        batch.push((p.to_owned(), String::new()))
                                    }
                                    for v in k.values {
                                        if v.name.to_lowercase().contains(&term)
                                            || v.display().to_lowercase().contains(&term)
                                        {
                                            batch.push((p.to_owned(), v.name))
                                        }
                                    }
                                    if !batch.is_empty() && (first || batch.len() >= 32) {
                                        first = false;
                                        let hits = std::mem::take(&mut batch);
                                        update(h, version, move |m| m.hits.extend(hits))
                                    }
                                    Ok(())
                                },
                                false,
                            )?;
                            update(h, version, move |m| {
                                m.hits.extend(batch);
                                if skipped > 0 {
                                    m.notice = format!(
                                        "Skipped {skipped} keys that Windows could not read."
                                    )
                                }
                            })
                        } else {
                            let key = reg::read(&path)?;
                            update(h, version, move |m| {
                                m.key = key;
                                m.show_values()
                            })
                        }
                    }
                    Page::Events => events::scan(&filter, running, |batch| {
                        update(h, version, move |m| {
                            for e in batch {
                                m.groups.add(e)
                            }
                        });
                        true
                    })?,
                    Page::Devices => {
                        let mut list = devices::list(hidden)?;
                        list.retain(|d| {
                            format!("{} {} {} {}", d.name, d.kind, d.maker, d.hardware)
                                .to_lowercase()
                                .contains(&query)
                        });
                        update(h, version, move |m| {
                            m.devices = list;
                            m.reset_rows()
                        })
                    }
                    Page::Variables
                    | Page::Hosts
                    | Page::Scheduled
                    | Page::Connections
                    | Page::Startup
                    | Page::Fonts => {
                        let rows = system::list(page)?;
                        update(h, version, move |m| m.replace(rows))
                    }
                    Page::Disks => {
                        let disks = disks::list()?;
                        update(h, version, move |m| m.disks = disks)
                    }
                }
                Ok(())
            })();
            h.send(Message::Finished(version, result))
        })
    }
    fn preview_data(&mut self) {
        self.loading = false;
        match self.preview.as_str() {
            "loading" => {
                self.loading = true;
                return;
            }
            "denied" => {
                self.error =
                    "Your account cannot read this. Ask an administrator for access.".into();
                return;
            }
            "failed" => {
                self.error = "Windows did not respond. Refresh to try again.".into();
                return;
            }
            "empty" => return,
            _ => {}
        }
        match self.page {
            Page::Registry => {
                self.key = fixture::key(&self.path);
                if self.preview == "large" {
                    self.key.values = (0..20000)
                        .filter_map(|i| {
                            Value::parse(format!("Item {i:05}"), 4, &i.to_string()).ok()
                        })
                        .collect()
                }
                if self.searching {
                    self.hits = self
                        .key
                        .values
                        .iter()
                        .filter(|v| v.name.to_lowercase().contains(&self.find.to_lowercase()))
                        .map(|v| (self.path.clone(), v.name.clone()))
                        .collect()
                }
                if self.preview == "edit" {
                    self.edit(Some(2))
                }
            }
            Page::Events => {
                for e in fixture::events() {
                    if e.matches(&self.filter) {
                        self.groups.add(e)
                    }
                }
                if self.preview == "filter" {
                    self.filters()
                }
            }
            Page::Devices => {
                self.devices = fixture::devices(self.hidden)
                    .into_iter()
                    .filter(|d| d.name.to_lowercase().contains(&self.query.to_lowercase()))
                    .collect();
                if self.preview == "disable" {
                    self.device(devices::Action::Disable)
                }
            }
            Page::Variables
            | Page::Hosts
            | Page::Scheduled
            | Page::Connections
            | Page::Startup
            | Page::Fonts => {
                self.replace(fixture::system(self.page));
                if self.preview == "edit" {
                    self.edit_entry(false, false)
                }
                if self.preview == "clean" {
                    self.act(Action::Clean, 0)
                }
                if self.preview == "confirm" {
                    self.act(Action::Disable, 0)
                }
            }
            Page::Disks => {
                self.disks = fixture::disks();
                if self.preview == "format" {
                    self.ask(Prompt::Disk(
                        disks::Action::Format,
                        self.disks[1].clone(),
                        self.disks[1].volumes[0].clone(),
                    ))
                }
            }
        }
        self.show_values()
    }
    fn show_values(&mut self) {
        self.reset_rows();
        if let Some(name) = self.reveal_value.take()
            && let Some(i) = self.key.values.iter().position(|v| v.name == name)
        {
            self.selected = i;
            self.rows.reveal(format!("item/{i}"))
        }
    }
    pub fn selected_entry(&self) -> Option<&Entry> {
        self.all.get(*self.shown.get(self.selected)?)
    }
    pub fn filter_entries(&mut self, s: &str) {
        self.query = s.into();
        let q = s.to_lowercase();
        self.shown = self
            .all
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                q.is_empty()
                    || [&e.name, &e.summary, &e.detail]
                        .iter()
                        .any(|s| s.to_lowercase().contains(&q))
            })
            .map(|(i, _)| i)
            .collect();
        self.selected = 0;
        self.reset_rows()
    }
    fn replace(&mut self, entries: Vec<Entry>) {
        let old = self.selected_entry().map(|e| e.id.clone());
        self.all = entries;
        self.filter_entries(&self.query.clone());
        if let Some(id) = old
            && let Some(i) = self.shown.iter().position(|i| self.all[*i].id == id)
        {
            self.selected = i
        }
    }
    pub fn poll(&mut self) {
        if self.updating
            || !self.preview.is_empty()
            || self.window.is_headless()
            || self.page != Page::Connections
        {
            return;
        }
        self.updating = true;
        let v = self.version;
        self.handle.spawn("connections", move |h| {
            let rows = system::list(Page::Connections);
            update(h, v, move |m| {
                m.updating = false;
                m.tick += 1;
                match rows {
                    Ok(rows) => m.replace(rows),
                    Err(_) => m.notice = "Couldn’t update connections. Press F5 to retry.".into(),
                }
            })
        })
    }
    pub fn lookup(&mut self) {
        let Some(ip) = self.selected_entry().map(|i| i.original.clone()) else {
            return;
        };
        if !self.preview.is_empty() {
            self.names.insert(ip, "example.org".into());
            return;
        }
        self.names.insert(ip.clone(), "Looking up name…".into());
        let v = self.version;
        self.handle.spawn("address-name", move |h| {
            let name = system::lookup(&ip).unwrap_or_else(|_| "No name found".into());
            update(h, v, move |m| {
                m.names.insert(ip, name);
            })
        })
    }
    pub fn edit_entry(&mut self, new: bool, pc: bool) {
        let item = if new {
            Entry {
                summary: if pc { "PC" } else { "You" }.into(),
                ..Default::default()
            }
        } else if let Some(i) = self.selected_entry() {
            i.clone()
        } else {
            return;
        };
        self.ask(Prompt::Edit(item.clone()));
        self.input = if new {
            String::new()
        } else if self.page == Page::Hosts {
            item.summary
        } else {
            item.detail
        };
        self.name = item.name;
        self.window.focus(
            if self.page == Page::Fonts || (!new && self.page == Page::Variables) {
                "input"
            } else {
                "name"
            },
        )
    }
    pub fn review(&mut self, change: system::Change) {
        self.ask(Prompt::Confirm(
            format!("{} · {}", change.action.label(), self.page.title()),
            change.description(),
            Task::System(change),
            false,
        ))
    }
    pub fn act(&mut self, action: Action, index: usize) {
        if let Some(i) = self.selected_entry().cloned() {
            match system::plan(self.page, i, action, String::new(), index) {
                Ok(c) => self.review(c),
                Err(e) => self.notice = e.to_string(),
            }
        }
    }
    pub fn hit(&mut self, i: usize) {
        if let Some((path, name)) = self.hits.get(i).cloned() {
            self.reveal_value = Some(name);
            self.navigate(&path)
        }
    }
    pub fn len(&self) -> usize {
        match self.page {
            Page::Registry if self.searching => self.hits.len(),
            Page::Registry => self.key.values.len(),
            Page::Events => self.groups.rows.len(),
            Page::Devices => self.devices.len(),
            Page::Disks => 0,
            _ => self.shown.len(),
        }
    }
    fn reset_rows(&self) {
        self.rows
            .set_keys((0..self.len()).map(|i| format!("item/{i}")))
    }
    pub fn navigate(&mut self, s: &str) {
        match reg::canonical(s) {
            Ok(path) => {
                if self.path != path {
                    let old = std::mem::replace(&mut self.s.path, path);
                    self.back.push(old);
                    self.forward.clear()
                }
                self.searching = false;
                self.refresh()
            }
            Err(e) => self.notice = e.to_string(),
        }
    }
    pub fn step(&mut self, forward: bool) {
        let s = &mut self.s;
        let (from, to) = if forward {
            (&mut s.forward, &mut s.back)
        } else {
            (&mut s.back, &mut s.forward)
        };
        if let Some(path) = from.pop() {
            to.push(std::mem::replace(&mut s.path, path));
            self.searching = false;
            self.refresh()
        }
    }
    pub fn suggest(&mut self, s: &str) {
        self.address = s.into();
        self.completion.clear();
        self.complete.store(true, Ordering::Relaxed);
        let s = s.replace('/', "\\");
        let Some((p, part)) = s.rsplit_once('\\') else {
            self.completion = reg::ROOTS
                .iter()
                .filter(|(a, b, _)| {
                    a.starts_with(&s.to_uppercase()) || b.starts_with(&s.to_uppercase())
                })
                .map(|r| r.1.into())
                .collect();
            return;
        };
        let Ok(p) = reg::canonical(p) else { return };
        let part = part.to_lowercase();
        let address = self.address.clone();
        let v = self.version;
        let preview = !self.preview.is_empty();
        self.complete = Arc::default();
        let stop = self.complete.clone();
        self.handle.spawn("registry-complete", move |h| {
            std::thread::sleep(std::time::Duration::from_millis(125));
            if stop.load(Ordering::Relaxed) {
                return;
            }
            let keys = if preview {
                fixture::key(&p).keys
            } else {
                reg::keys(&p).unwrap_or_default()
            };
            let matches = keys
                .into_iter()
                .filter(|n| n.to_lowercase().starts_with(&part))
                .take(4)
                .map(|n| format!("{p}\\{n}"))
                .collect();
            update(h, v, move |m| {
                if m.address == address {
                    m.completion = matches
                }
            })
        })
    }
    /// Keeps a key among the favourites, or takes it out again.
    pub fn star(&mut self, path: &str) {
        let list = &mut self.favourites;
        if list.iter().any(|p| p == path) {
            list.retain(|p| p != path)
        } else {
            list.push(path.into())
        }
        if self.preview.is_empty() {
            let list = self.favourites.clone();
            self.handle.spawn("save-favourites", move |h| {
                let r = (|| -> Result<()> {
                    std::fs::create_dir_all(glaze_config::dir()?)?;
                    std::fs::write(favourites()?, serde_json::to_vec(&list)?)?;
                    Ok(())
                })();
                if let Err(e) = r {
                    update(h, 0, move |m| m.notice = e.to_string())
                }
            })
        }
    }
    pub fn copy(&mut self, text: String) {
        if self.preview.is_empty() {
            SystemClipboard.set(&text)
        }
        self.notice = "Copied".into()
    }
    pub fn ask(&mut self, p: Prompt) {
        if self.busy {
            return;
        }
        match p {
            Prompt::Search | Prompt::Key(_) | Prompt::Disk(..) => self.window.focus("input"),
            _ => {}
        }
        self.input.clear();
        self.name.clear();
        self.invalid.clear();
        self.prompt = Some(p)
    }
    /// Asks for the open key's new name.
    pub fn rename(&mut self) {
        self.ask(Prompt::Key(true));
        self.input = self.path.rsplit('\\').next().unwrap_or_default().into()
    }
    pub fn edit(&mut self, index: Option<usize>) {
        let old = index.and_then(|i| self.key.values.get(i)).cloned();
        self.ask(Prompt::Value(old.clone()));
        self.ty = 1;
        if let Some(v) = old {
            self.input = v.display();
            self.ty = v.ty;
            self.name = v.name
        }
        self.window.focus("name")
    }
    pub fn filters(&mut self) {
        self.draft = self.filter.clone();
        self.ask(Prompt::Filters);
        if self.channels.is_empty() {
            if self.preview.is_empty() {
                self.handle.spawn("event-logs", |h| {
                    h.send(Message::Channels(events::channels()))
                })
            } else {
                self.channels = vec![
                    "System".into(),
                    "Application".into(),
                    "Security".into(),
                    "Setup".into(),
                ]
            }
        }
    }
    pub fn device(&mut self, a: devices::Action) {
        if let Some(d) = self
            .devices
            .get(self.selected)
            .cloned()
            .or_else(|| (a == devices::Action::Scan).then(Device::default))
        {
            self.ask(Prompt::Device(a, d))
        }
    }
    pub fn browse(&mut self, import: bool) {
        self.prompt = None;
        if !self.preview.is_empty() {
            self.notice = "Preview only".into();
            return;
        }
        let h = self.handle.clone();
        self.window.modal(move |_| {
            let file = if import {
                let kinds = [dialog::Kind { name: "Registry files", endings: &["reg"] }];
                dialog::pick_files_of("Import registry file", None, false, &kinds).into_iter().next()
            } else {
                dialog::save_file("Export registry branch", None, "Branch.reg")
            };
            if let Some(file) = file {
                h.send(Message::File(file, import))
            }
        })
    }
    pub fn folder(&mut self) {
        if !self.preview.is_empty() {
            self.input = r"C:\Drivers".into();
            return;
        }
        let h = self.handle.clone();
        let v = self.version;
        self.window.modal(move |_| {
            if let Some(path) = dialog::pick_folder("Choose driver folder", None) {
                update(&h, v, move |m| m.input = path.display().to_string())
            }
        })
    }
    pub fn undo(&mut self) {
        let last = if self.page == Page::Registry {
            self.history.last()
        } else {
            self.device_undo.as_ref()
        };
        if let Some((title, t)) = last.cloned() {
            self.ask(Prompt::Confirm(
                "Undo change".into(),
                title.clone(),
                t,
                true,
            ))
        }
    }
    pub fn confirm(&mut self) {
        if self.busy {
            return;
        }
        if let Err(e) = self.prepare() {
            self.invalid = glaze_app::explain(&e)
        }
    }
    fn prepare(&mut self) -> Result<()> {
        let Some(p) = self.prompt.clone() else {
            return Ok(());
        };
        let path = self.path.clone();
        let (title, task) = match p {
            Prompt::Edit(mut item) => {
                item.name = self.name.trim().into();
                if self.page == Page::Variables {
                    item.id = format!("{}/{}", item.summary, item.name)
                }
                if self.page == Page::Fonts {
                    item.name = self.input.clone()
                }
                let change = system::plan(
                    self.page,
                    item,
                    if self.page == Page::Fonts {
                        Action::Install
                    } else {
                        Action::Save
                    },
                    self.input.clone(),
                    0,
                )?;
                self.review(change);
                return Ok(());
            }
            Prompt::Search => {
                ensure!(!self.input.trim().is_empty(), "Enter a name or some data.");
                self.find = self.input.clone();
                self.searching = true;
                self.prompt = None;
                self.refresh();
                return Ok(());
            }
            Prompt::Filters => {
                self.filter = self.draft.clone();
                self.prompt = None;
                self.refresh();
                return Ok(());
            }
            Prompt::Value(old) => {
                let v = Value::parse(self.name.clone(), self.ty, &self.input)?;
                let mut plan = vec![];
                let before = if let Some(old) = old.clone()
                    && old.name != v.name
                {
                    plan.push(Change::Set(path.clone(), old.name.clone(), Some(old), None));
                    None
                } else {
                    old
                };
                plan.push(Change::Set(path.clone(), v.name.clone(), before, Some(v)));
                (
                    format!("Save value ‘{}’ in {path}", self.name),
                    Task::Registry(plan),
                )
            }
            Prompt::Key(rename) => {
                let (to, change) = if rename {
                    let to = reg::child(
                        path.rsplit_once('\\').context("Choose a child key.")?.0,
                        &self.input,
                    )?;
                    (to.clone(), Change::Rename(path.clone(), to))
                } else {
                    let to = reg::child(&path, &self.input)?;
                    (to.clone(), Change::Create(to))
                };
                (
                    if rename {
                        format!("Rename {path} to {to}")
                    } else {
                        format!("Create {to}")
                    },
                    Task::Registry(vec![change]),
                )
            }
            Prompt::Delete(Some(v)) => (
                format!("Delete ‘{}’ from {path}", v.name),
                Task::Registry(vec![Change::Set(path, v.name.clone(), Some(v), None)]),
            ),
            Prompt::Delete(None) => {
                self.prompt = None;
                if !self.preview.is_empty() {
                    self.notice = "Preview only".into();
                    return Ok(());
                }
                self.busy = true;
                self.handle.spawn("registry-review", move |h| {
                    h.send(Message::Import(
                        reg::remove(&path),
                        format!("Delete {path} and everything under it"),
                    ))
                });
                return Ok(());
            }
            Prompt::Device(a, d) => {
                if a == devices::Action::Update {
                    ensure!(!self.input.trim().is_empty(), "Select a folder first.")
                }
                let detail = if a == devices::Action::Scan {
                    "Look for hardware changes on this PC.".into()
                } else {
                    format!("{} {}\n{}\n{}", a.label(), d.name, d.id, self.input)
                };
                self.ask(Prompt::Confirm(
                    a.label().into(),
                    detail,
                    Task::Device(a, d.id, self.input.clone()),
                    false,
                ));
                return Ok(());
            }
            Prompt::Disk(a, d, v) => {
                let request = disks::Request::new(a, &d, &v, self.input.clone())?;
                self.ask(Prompt::Confirm(
                    a.label().into(),
                    format!(
                        "{} · {}\n{}\n{}",
                        d.name,
                        v.title(),
                        request.description(),
                        match a {
                            disks::Action::Format=>"This permanently erases all files and formats the volume as NTFS.",
                            disks::Action::Delete=>"This permanently erases all files and removes the partition.",
                            disks::Action::Create=>"The new partition will be unformatted and assigned a drive letter.",
                            disks::Action::Resize=>"Windows will resize this partition. Back up its files first.",
                            disks::Action::Letter=>"Links to the previous letter will stop working.",
                            disks::Action::Rename=>"Only the volume label will change.",
                            _=>a.prompt()
                        }
                    ),
                    Task::Disk(request),
                    false,
                ));
                return Ok(());
            }
            Prompt::Confirm(title, detail, task, undo) => {
                self.submit(if undo { title } else { detail }, task, undo);
                return Ok(());
            }
            _ => return Ok(()),
        };
        self.submit(title, task, false);
        Ok(())
    }
    fn submit(&mut self, title: String, task: Task, undo: bool) {
        self.prompt = None;
        if !self.preview.is_empty() {
            self.notice = "Preview only. Nothing changed.".into();
            return;
        }
        self.busy = true;
        self.notice.clear();
        self.handle.spawn("system-change", move |h| {
            h.send(Message::Action(task.run(), title, task, undo))
        })
    }
    fn receive(&mut self, msg: Message) -> Result<()> {
        match msg {
            Message::Plug if self.page == Page::Devices => self.plug += 1,
            Message::Update(v, f) if v == self.version || v == 0 => f(self),
            Message::Finished(v, r) if v == self.version => {
                self.loading = false;
                if self.page == Page::Events || self.searching {
                    self.reset_rows()
                }
                if let Err(e) = r {
                    self.error = if e.downcast_ref::<windows::core::Error>().is_some_and(|e| {
                        e.code() == windows::Win32::Foundation::ERROR_ACCESS_DENIED.to_hresult()
                    }) {
                        "Your account cannot read this. Ask an administrator for access.".into()
                    } else {
                        glaze_app::explain(&e)
                    }
                }
            }
            Message::Action(r, title, task, undo) => {
                self.busy = false;
                let reboot = r?;
                match task {
                    Task::Registry(plan) => {
                        if let Some(Change::Set(path, _, _, Some(v))) = plan.last()
                            && *path == self.path
                        {
                            self.reveal_value = Some(v.name.clone());
                        }
                        if undo {
                            self.history.pop();
                        } else {
                            self.history.push((title, Task::Registry(reg::undo(&plan))))
                        }
                        if let [Change::Rename(from, to)] = plan.as_slice()
                            && self.path == *from
                        {
                            self.path = to.clone()
                        }
                        if plan
                            .iter()
                            .any(|c| matches!(c,Change::RemoveEmpty(k)if k==&self.path))
                            && let Some((parent, _)) = self.path.rsplit_once('\\')
                        {
                            self.path = parent.into()
                        }
                    }
                    Task::Device(a, id, _) => {
                        use devices::Action::*;
                        self.device_undo = if undo {
                            None
                        } else {
                            match a {
                                Enable => Some(Disable),
                                Disable => Some(Enable),
                                Update => Some(Rollback),
                                _ => None,
                            }
                            .map(|back| (title, Task::Device(back, id, String::new())))
                        }
                    }
                    Task::Disk(_) | Task::System(_) => {}
                }
                self.notice = if reboot {
                    "Restart Windows to finish."
                } else {
                    "Change applied."
                }
                .into();
                self.refresh()
            }
            Message::File(file, import) => {
                self.busy = true;
                let path = self.path.clone();
                self.handle.spawn("registry-file", move |h| {
                    if import {
                        h.send(Message::Import(
                            regfile::import(&file),
                            format!("Import {}", file.display()),
                        ))
                    } else {
                        h.send(Message::Saved(regfile::export(&path, &file)))
                    }
                })
            }
            Message::Saved(r) => {
                self.busy = false;
                r?;
                self.notice = "Branch exported.".into()
            }
            Message::Import(r, title) => {
                self.busy = false;
                let plan = r?;
                ensure!(!plan.is_empty(), "No changes needed.");
                self.ask(Prompt::Confirm(
                    title.clone(),
                    format!("{title}\n{} changes", plan.len()),
                    Task::Registry(plan),
                    false,
                ))
            }
            Message::Channels(r) => self.channels = r?,
            _ => {}
        }
        Ok(())
    }
}
impl Model for App {
    type Message = Message;
    fn window(&mut self) -> &mut Window {
        &mut self.window
    }
    fn message(&mut self, msg: Message) {
        if let Err(e) = self.receive(msg) {
            self.notice = glaze_app::explain(&e)
        }
    }
    fn opened(&mut self, args: &[String]) {
        let page = Page::ALL
            .into_iter()
            .find(|p| {
                args.first().is_some_and(|arg| {
                    arg.eq_ignore_ascii_case(p.title())
                        || (*p == Page::Scheduled && arg.eq_ignore_ascii_case("scheduled"))
                        || (*p == Page::Startup && arg.eq_ignore_ascii_case("startup"))
                })
            })
            .unwrap_or_default();
        if page == Page::Registry {
            let fallback = if self.preview.is_empty() {
                r"HKCU\Software"
            } else {
                r"HKCU\Software\Glaze"
            };
            let path = args
                .get(1)
                .filter(|s| !s.starts_with("--"))
                .map_or(fallback, String::as_str);
            self.path = reg::canonical(path).unwrap_or_else(|_| path.to_string())
        }
        self.go(page)
    }
    fn view(&self) -> El<Self> {
        view::page(self)
    }
    fn may_close(&mut self) -> bool {
        if self.busy {
            return false;
        }
        self.stop();
        true
    }
}
