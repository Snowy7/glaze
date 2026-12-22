use crate::{
    document::{self, Document, Session},
    editor::{self, Editor},
    search::{Match, Panel, Search, Task},
    section::Section,
    view,
};
use anyhow::{Context, Result};
use glaze_app::{
    Handle, Model, Window,
    glaze_ui::{
        FileWatch, dialog,
        el::{El, Modifiers},
    },
};
use std::{fs, path::PathBuf, rc::Rc, sync::Arc, time::SystemTime};
use windows::Win32::Foundation::HWND;

#[derive(Clone, Copy)]
pub enum Action {
    New,
    Section(bool),
    Open,
    Save,
    SaveAs,
    Close,
    Next,
    Back,
    Find,
    Replace,
    Again,
    Previous,
    Line,
    Zoom(i32),
    Wrap,
    Date,
    Print,
    Escape,
    Options,
    Recent,
    Font,
    Numbers,
    Preview,
}
pub fn shortcut(key: u16, mods: Modifiers) -> Option<Action> {
    use Action::*;
    Some(if mods.ctrl && !mods.alt {
        match key {
            78 | 84 => New,
            33 | 34 => Section(key == 34),
            79 => Open,
            83 if mods.shift => SaveAs,
            83 => Save,
            87 => Close,
            9 if mods.shift => Back,
            9 => Next,
            70 => Find,
            72 => Replace,
            71 => Line,
            80 => Print,
            187 | 107 => Zoom(10),
            189 | 109 => Zoom(-10),
            48 | 96 => Zoom(0),
            _ => return None,
        }
    } else {
        match key {
            90 if mods.alt => Wrap,
            114 if mods.shift => Previous,
            114 => Again,
            116 => Date,
            27 => Escape,
            _ => return None,
        }
    })
}

pub enum Message {
    Edit(isize),
    Caret,
    Focus,
    Action(Action),
    Error(String),
    Open(Vec<PathBuf>),
    Loaded(Vec<Result<Document>>),
    Session(Result<(Session, Vec<Document>)>, Vec<PathBuf>),
    Saved(u64, u64, PathBuf, bool, Result<SystemTime>),
    SaveTo(u64, PathBuf, bool),
    Watch(u64, PathBuf, Option<FileWatch>),
    Disk(u64, PathBuf, Option<SystemTime>),
    Reload(u64, u64, Result<Document>),
    Count(u64, u64, (usize, usize)),
    Found(u64, u64, Result<Match>),
    Closed(Result<()>),
}

pub struct Tab {
    pub id: u64,
    pub doc: Document,
    pub section: Section,
    pub edit: Option<Rc<Editor>>,
    pub dirty: bool,
    pub preview: bool,
    pub conflict: bool,
    pub version: u64,
    pub pending: bool,
    pub count: (usize, usize),
    pub saving: bool,
    watch: Option<FileWatch>,
}
impl Tab {
    fn new(id: u64, doc: Document, dirty: bool) -> Self {
        Self {
            id,
            section: Section::at(&doc.text, 0),
            doc,
            edit: None,
            dirty,
            preview: false,
            conflict: false,
            version: 0,
            pending: false,
            count: (0, 0),
            saving: false,
            watch: None,
        }
    }
    pub fn changed(&mut self) {
        self.version += 1;
        self.dirty = true;
        self.pending = true;
    }
    fn edited(&self) -> bool {
        self.edit.as_ref().is_some_and(|e| e.modified())
    }
    fn sync(&mut self) -> Result<()> {
        // Native edits can precede the queued EN_CHANGE notification.
        if !self.pending && self.edited() {
            self.changed();
        }
        if self.pending {
            if let Some(edit) = &self.edit {
                let part = edit.text()?;
                if self.section.whole(&self.doc.text) {
                    self.section.bytes.end = part.len();
                    self.doc.text = Arc::new(part);
                } else {
                    self.section.write(Arc::make_mut(&mut self.doc.text), &part)
                }
                edit.saved();
            }
            self.pending = false
        }
        Ok(())
    }
    pub fn markdown(&self) -> bool {
        self.doc
            .path
            .as_ref()
            .and_then(|p| p.extension())
            .is_some_and(|e| e.eq_ignore_ascii_case("md") || e.eq_ignore_ascii_case("markdown"))
    }
}

pub struct App {
    pub window: Window,
    pub tabs: Vec<Tab>,
    pub active: usize,
    pub panel: Option<Panel>,
    pub search: Search,
    pub wrap: bool,
    pub numbers: bool,
    pub font: String,
    pub size: i32,
    pub zoom: usize,
    pub notice: String,
    pub recent: Vec<PathBuf>,
    pub loading: usize,
    pub closing: bool,
    pub parent: Option<HWND>,
    handle: Handle<Message>,
    session: Option<Session>,
    serial: u64,
    restoring: bool,
    quit: bool,
    blank_start: bool,
}

impl App {
    pub fn new(args: &[String], handle: Handle<Message>) -> Result<Self> {
        let paths = args.iter().map(PathBuf::from).collect::<Vec<_>>();
        let mut app = Self {
            window: Window::default(),
            tabs: vec![Tab::new(0, Document::default(), false)],
            active: 0,
            panel: None,
            search: Search::default(),
            wrap: true,
            numbers: false,
            font: String::new(),
            size: 16,
            zoom: 100,
            notice: String::new(),
            recent: vec![],
            loading: 0,
            closing: false,
            parent: None,
            handle,
            session: None,
            serial: 0,
            restoring: false,
            quit: false,
            blank_start: paths.is_empty(),
        };
        if !paths.is_empty() {
            app.open(paths)
        }
        Ok(app)
    }
    pub fn tab(&self) -> &Tab {
        &self.tabs[self.active]
    }
    pub fn current(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }
    fn index(&self, id: u64) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == id)
    }
    fn count(&self, i: usize) {
        let t = &self.tabs[i];
        let (id, v, s) = (t.id, t.version, t.doc.text.clone());
        if !s.is_empty() || v > 0 {
            self.handle.spawn("note-count", move |h| {
                h.send(Message::Count(
                    id,
                    v,
                    (s.chars().count(), s.split_whitespace().count()),
                ))
            });
        }
    }
    pub fn refresh(&mut self) {
        if let Err(e) = self.current().sync() {
            self.notice = e.to_string();
            return;
        }
        self.count(self.active)
    }
    fn watch(&self, i: usize) {
        if self.window.is_headless() {
            return;
        }
        let t = &self.tabs[i];
        let Some(path) = t.doc.path.clone() else {
            return;
        };
        let id = t.id;
        self.handle.spawn("note-watch", move |h| {
            let tx = h.clone();
            let p = path.clone();
            let watch = FileWatch::new(&path, move || {
                tx.send(Message::Disk(id, p.clone(), document::modified(&p)))
            })
            .ok();
            h.send(Message::Disk(id, path.clone(), document::modified(&path)));
            h.send(Message::Watch(id, path, watch));
        })
    }
    pub fn open(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() || self.closing {
            return;
        }
        self.loading += 1;
        self.handle.spawn("notes-open", move |h| {
            let docs = paths
                .into_iter()
                .map(|p| {
                    Document::open(std::path::absolute(&p)?)
                        .with_context(|| format!("Could not open {}", p.display()))
                })
                .collect();
            h.send(Message::Loaded(docs))
        })
    }
    fn remember(&mut self, path: PathBuf) {
        self.recent.retain(|p| *p != path);
        self.recent.insert(0, path);
        self.recent.truncate(12);
    }
    fn add(&mut self, doc: Document, dirty: bool) {
        self.serial += 1;
        if let Some(path) = doc.path.clone() {
            self.remember(path)
        }
        let tab = Tab::new(self.serial, doc, dirty);
        if (tab.doc.path.is_some() || dirty)
            && self.tabs.len() == 1
            && self.tab().id == 0
            && !self.tab().dirty
            && !self.tab().edited()
        {
            self.tabs[0] = tab
        } else {
            self.tabs.push(tab)
        }
        let i = self.tabs.len() - 1;
        self.count(i);
        self.watch(i);
        self.activate(i);
    }
    pub fn activate(&mut self, i: usize) {
        if i >= self.tabs.len() || self.closing {
            return;
        }
        if let Some(e) = &self.tab().edit {
            e.hide()
        }
        self.active = i;
        self.panel = if self.tab().conflict {
            Some(Panel::Disk)
        } else {
            None
        };
        self.window
            .set_title(format!("{} — Notepad", self.tab().doc.name()));
        if let Some(hwnd) = self.parent
            && self.tab().edit.is_none()
        {
            match Editor::new(hwnd, &self.tab().doc.text[self.tab().section.bytes.clone()]) {
                Ok(e) => self.current().edit = Some(e),
                Err(e) => self.notice = e.to_string(),
            }
        }
        self.focus();
    }
    fn focus(&mut self) {
        if let Some(e) = &self.tab().edit {
            e.request_focus()
        }
    }
    pub fn dismiss(&mut self) {
        self.panel = None;
        self.focus()
    }
    pub fn discard(&mut self) {
        if self.tab().saving {
            return;
        }
        self.tabs.remove(self.active);
        if self.tabs.is_empty() {
            self.add(Document::default(), false)
        } else {
            self.active = self.active.min(self.tabs.len() - 1);
            self.activate(self.active)
        }
    }
    pub fn save(&mut self, as_new: bool, close: bool) {
        if self.tab().saving || self.closing {
            return;
        }
        self.dismiss();
        let t = self.tab();
        let id = t.id;
        if !as_new && t.conflict {
            self.panel = Some(Panel::Disk);
            return;
        }
        if !as_new && let Some(path) = t.doc.path.clone() {
            self.write(id, path, close);
            return;
        }
        let name = if t.doc.path.is_some() {
            t.doc.name()
        } else {
            "Untitled.txt".into()
        };
        let h = self.handle.clone();
        self.window.modal(move |_| {
            if let Some(path) = dialog::save_file("Save as", None, &name) {
                h.send(Message::SaveTo(id, path, close))
            }
        });
    }
    fn write(&mut self, id: u64, path: PathBuf, close: bool) {
        let Some(i) = self.index(id) else { return };
        let t = &mut self.tabs[i];
        if t.saving {
            return;
        }
        if let Err(e) = t.sync() {
            self.notice = e.to_string();
            return;
        }
        t.saving = true;
        let doc = t.doc.clone();
        let v = t.version;
        let headless = self.window.is_headless();
        self.handle.spawn("note-save", move |h| {
            let result = if path.metadata().is_ok_and(|m| m.permissions().readonly()) {
                Err(anyhow::anyhow!(
                    "This file is read-only. Save a copy instead."
                ))
            } else if headless {
                Err(anyhow::anyhow!("Open a window to save this file."))
            } else {
                doc.save(&path)
            };
            h.send(Message::Saved(id, v, path, close, result))
        });
    }
    pub fn find(&mut self, task: Task) {
        self.notice.clear();
        if self.search.query.is_empty() {
            self.action(Action::Find);
            return;
        }
        if let Err(e) = self.current().sync() {
            self.notice = e.to_string();
            return;
        }
        self.current().preview = false;
        let t = self.tab();
        let (id, v, s) = (t.id, t.version, t.doc.text.clone());
        let range = t.edit.as_ref().map(|e| e.selection()).unwrap_or_default();
        let offset = t.section.offset;
        let query = self.search.clone();
        self.handle.spawn("note-find", move |h| {
            h.send(Message::Found(
                id,
                v,
                query.run(&s, (offset + range.cpMin, offset + range.cpMax), task),
            ))
        });
    }
    pub fn reload(&mut self) {
        let (id, path) = (self.tab().id, self.tab().doc.path.clone());
        let version = self.tab().version;
        if let Some(path) = path {
            self.handle.spawn("note-reload", move |h| {
                h.send(Message::Reload(id, version, Document::open(path)))
            });
        }
    }
    pub fn keep(&mut self) {
        let t = self.current();
        t.doc.modified = t.doc.path.as_deref().and_then(document::modified);
        t.conflict = false;
        t.dirty = true;
        self.dismiss();
    }
    pub fn action(&mut self, a: Action) {
        if self.closing {
            return;
        }
        use Action::*;
        self.notice.clear();
        self.panel = None;
        match a {
            Section(next) => {
                if let Err(e) = self.current().sync() {
                    self.notice = e.to_string();
                    return;
                }
                let t = self.tab();
                let at = if next {
                    t.section.bytes.end
                } else {
                    t.section.previous(&t.doc.text)
                };
                if at >= t.doc.text.len() || at == t.section.bytes.start {
                    return;
                }
                let mut section = crate::section::Section::at(&t.doc.text, at);
                if !next {
                    section.bytes.end = t.section.bytes.start
                }
                self.current().section = section;
                self.current().edit = None;
                self.activate(self.active);
            }
            New => self.add(Document::default(), false),
            Open => {
                let h = self.handle.clone();
                self.window
                    .modal(move |_| h.send(Message::Open(dialog::pick_files("Open", None, true))))
            }
            Save | SaveAs => self.save(matches!(a, SaveAs), false),
            Close if self.tab().dirty || self.tab().edited() => self.panel = Some(Panel::Close),
            Close => self.discard(),
            Next => self.activate((self.active + 1) % self.tabs.len()),
            Back => self.activate((self.active + self.tabs.len() - 1) % self.tabs.len()),
            Find | Replace | Line => {
                self.panel = Some(match a {
                    Find => Panel::Find,
                    Replace => Panel::Replace,
                    _ => Panel::Line,
                });
                if matches!(a, Line) {
                    self.search.query.clear()
                }
                self.window.focus("query");
            }
            Again => self.find(Task::Next),
            Previous => self.find(Task::Previous),
            Zoom(n) => {
                self.zoom = if n == 0 {
                    100
                } else {
                    (self.zoom as i32 + n).clamp(30, 500) as usize
                }
            }
            Wrap => self.wrap = !self.wrap,
            Numbers => self.numbers = !self.numbers,
            Date => {
                let time = glaze_app::when::local(SystemTime::now());
                let stamp = format!(
                    "{} {}",
                    glaze_app::when::time(&time),
                    glaze_app::when::date(&time)
                );
                if let Some(e) = &self.tab().edit {
                    e.replace(&stamp)
                } else {
                    Arc::make_mut(&mut self.current().doc.text).push_str(&stamp);
                    self.current().changed();
                    self.refresh()
                }
            }
            Print => {
                if let Err(e) = self.current().sync() {
                    self.notice = e.to_string();
                    return;
                }
                if let Some(e) = self.tab().edit.clone() {
                    let h = self.handle.clone();
                    let t = self.tab();
                    let full = (!t.section.whole(&t.doc.text)).then(|| t.doc.text.clone());
                    self.window.modal(move |_| {
                        let result = match full {
                            Some(s) => Editor::new(e.parent(), &s).and_then(|edit| edit.print()),
                            None => e.print(),
                        };
                        if let Err(err) = result {
                            h.send(Message::Error(err.to_string()))
                        }
                    })
                }
            }
            Escape => self.dismiss(),
            Options => self.panel = Some(Panel::Options),
            Recent => self.panel = Some(Panel::Recent),
            Font => {
                self.panel = Some(Panel::Font);
                self.window.focus("font")
            }
            Preview => {
                self.refresh();
                self.current().preview = !self.tab().preview;
            }
        }
        if self.panel.is_none() {
            self.focus()
        } else if let Some(e) = &self.tab().edit {
            e.toolbar_focus()
        }
    }
    fn receive(&mut self, message: Message) -> Result<()> {
        match message {
            Message::Error(e) => self.notice = e,
            Message::Caret => {}
            Message::Focus => {
                if self.panel.is_none() {
                    self.focus()
                }
            }
            Message::Action(a) => self.action(a),
            Message::Open(paths) => self.open(paths),
            Message::Loaded(docs) => {
                self.loading -= 1;
                for doc in docs {
                    match doc {
                        Ok(doc) => self.add(doc, false),
                        Err(e) => self.notice = glaze_app::explain(&e),
                    }
                }
                if self.tab().edit.is_none() && self.parent.is_some() {
                    self.activate(self.active)
                }
            }
            Message::Session(session, recent) => {
                self.restoring = false;
                for p in recent {
                    if !self.recent.contains(&p) {
                        self.recent.push(p)
                    }
                }
                let (session, docs) = session?;
                self.session = Some(session);
                for doc in docs {
                    self.add(doc, true)
                }
            }
            Message::Edit(hwnd) => {
                if let Some(t) = self
                    .tabs
                    .iter_mut()
                    .find(|t| t.edit.as_ref().is_some_and(|e| e.hwnd.0 as isize == hwnd))
                {
                    t.changed();
                }
            }
            Message::SaveTo(id, path, close) => self.write(id, path, close),
            Message::Saved(id, v, path, close, result) => {
                if let Some(i) = self.index(id) {
                    let t = &mut self.tabs[i];
                    t.saving = false;
                    let modified = result?;
                    t.doc.modified = Some(modified);
                    t.doc.path = Some(path.clone());
                    t.conflict = false;
                    t.dirty = t.version != v || t.edited();
                    let remove = close && !t.dirty;
                    self.remember(path);
                    if remove {
                        if i == self.active {
                            self.discard()
                        } else {
                            self.tabs.remove(i);
                            if i < self.active {
                                self.active -= 1
                            }
                        }
                    } else {
                        self.watch(i);
                        if i == self.active {
                            self.window
                                .set_title(format!("{} — Notepad", self.tab().doc.name()))
                        }
                    }
                }
            }
            Message::Watch(id, path, w) => {
                if let Some(i) = self.index(id)
                    && self.tabs[i].doc.path.as_ref() == Some(&path)
                {
                    self.tabs[i].watch = w
                }
            }
            Message::Disk(id, path, modified) => {
                if let Some(i) = self.index(id) {
                    let t = &mut self.tabs[i];
                    if !t.saving && t.doc.path.as_ref() == Some(&path) && t.doc.modified != modified
                    {
                        if t.dirty || t.edited() || modified.is_none() {
                            t.conflict = true;
                            if self.active == i {
                                self.panel = Some(Panel::Disk)
                            }
                        } else {
                            let v = t.version;
                            self.handle.spawn("note-reload", move |h| {
                                h.send(Message::Reload(id, v, Document::open(path)))
                            });
                        }
                    }
                }
            }
            Message::Reload(id, v, result) => {
                if let Some(i) = self.index(id) {
                    let doc = result?;
                    let t = &mut self.tabs[i];
                    if t.saving || t.doc.path != doc.path {
                        return Ok(());
                    }
                    if t.version != v || ((t.dirty || t.edited()) && !t.conflict) {
                        t.conflict = true;
                        if i == self.active {
                            self.panel = Some(Panel::Disk)
                        }
                    } else {
                        t.section = Section::at(&doc.text, 0);
                        t.doc = doc;
                        t.edit = None;
                        t.dirty = false;
                        t.pending = false;
                        t.conflict = false;
                        t.version += 1;
                        self.count(i);
                        if i == self.active {
                            self.activate(i)
                        }
                    }
                }
            }
            Message::Count(id, v, count) => {
                if let Some(i) = self.index(id)
                    && self.tabs[i].version == v
                {
                    self.tabs[i].count = count
                }
            }
            Message::Found(id, v, result) => {
                if self.tab().id == id && self.tab().version == v {
                    let hit = result?;
                    let t = self.tab();
                    if !t.section.whole(&t.doc.text) {
                        if hit.end == -1 {
                            if let Some(s) = hit.insert {
                                let t = self.current();
                                t.section = Section::at(&s, 0);
                                t.doc.text = Arc::new(s);
                                t.edit = None;
                                t.changed();
                                t.pending = false;
                                self.count(self.active);
                                self.activate(self.active);
                            }
                            return Ok(());
                        }
                        if hit.start < t.section.offset
                            || hit.end
                                > t.section.offset
                                    + t.doc.text[t.section.bytes.clone()].encode_utf16().count()
                                        as i32
                        {
                            let panel = self.panel;
                            self.current().section =
                                Section::containing(&self.tab().doc.text, hit.start, hit.end);
                            self.current().edit = None;
                            self.activate(self.active);
                            self.panel = panel;
                        }
                    }
                    if let Some(e) = &self.tab().edit {
                        let offset = self.tab().section.offset;
                        e.select(hit.start - offset, hit.end - offset);
                        if let Some(s) = hit.insert {
                            e.replace(&s)
                        }
                    }
                    if self.panel == Some(Panel::Line) {
                        self.dismiss()
                    }
                }
            }
            Message::Closed(result) => {
                self.closing = false;
                result?;
                self.window.close();
            }
        }
        Ok(())
    }
}
impl Model for App {
    type Message = Message;
    fn window(&mut self) -> &mut Window {
        &mut self.window
    }
    fn view(&self) -> El<Self> {
        view::page(self)
    }
    fn shortcut(&mut self, event: &glaze_app::glaze_ui::Event, mods: Modifiers) -> bool {
        if let glaze_app::glaze_ui::Event::Key(k) = event
            && let Some(action) = shortcut(*k, mods)
        {
            self.action(action);
            return true;
        }
        false
    }
    fn attached(&mut self, parent: HWND) {
        if let Err(e) = editor::attach(parent, self.handle.clone()) {
            self.notice = e.to_string();
            return;
        }
        self.parent = Some(parent);
        if self.blank_start {
            self.activate(0);
        }
        self.restoring = true;
        let restore = self.blank_start;
        self.handle.spawn("notes-restore", move |h| {
            let dir = document::folder();
            let recent = dir
                .as_ref()
                .ok()
                .and_then(|d| fs::read(d.join("recent.json")).ok())
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_default();
            let session = dir.and_then(|d| {
                if restore {
                    Session::claim(&d)
                } else {
                    Session::new(&d).map(|s| (s, vec![]))
                }
            });
            h.send(Message::Session(session, recent))
        });
    }
    fn message(&mut self, msg: Message) {
        if let Err(e) = self.receive(msg) {
            self.notice = glaze_app::explain(&e)
        }
        if self.quit && !self.restoring && !self.tabs.iter().any(|t| t.saving) {
            self.quit = false;
            self.may_close();
        }
    }
    fn may_close(&mut self) -> bool {
        if self.window.is_headless() {
            return true;
        }
        if self.closing {
            return false;
        }
        if self.restoring || self.tabs.iter().any(|t| t.saving) {
            self.quit = true;
            return false;
        }
        let mut drafts = vec![];
        for t in &mut self.tabs {
            if t.edited() {
                t.changed()
            }
            if t.dirty {
                if let Err(e) = t.sync() {
                    self.notice = e.to_string();
                    return false;
                }
                drafts.push(t.doc.clone());
            }
        }
        let path = self.session.as_ref().map(|s| s.path.clone());
        let recent = self.recent.clone();
        self.closing = true;
        self.handle.spawn("notes-close", move |h| {
            let store = || -> Result<()> {
                let dir = document::folder()?;
                if let Some(path) = path {
                    Session::store(&path, &drafts)?
                } else if !drafts.is_empty() {
                    Session::store(&Session::new(&dir)?.path, &drafts)?
                }
                let _ = document::atomic(&dir.join("recent.json"), &serde_json::to_vec(&recent)?);
                Ok(())
            };
            h.send(Message::Closed(
                store().context("Could not keep these drafts"),
            ))
        });
        false
    }
}
