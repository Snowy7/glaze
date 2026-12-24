//! The window's state, and how it asks Windows for things.
use crate::{
    find,
    lane::{self, Lane},
    pages,
    setting::{Setting, Value},
    ui,
};
use anyhow::Result;
use glaze_app::{
    Handle, Model, Window, explain,
    glaze_ui::{Event, el::{El, Modifiers}},
};
use glaze_config::programs::Page;
use std::{collections::HashMap, rc::Rc};

/// What a worker hands back: the change to make to the state.
pub type Message = Box<dyn FnOnce(&mut App) + Send>;
type Act = Rc<dyn Fn(&mut App)>;

/// A question before something that can't be taken back.
pub struct Ask {
    pub title: String,
    pub body: String,
    pub yes: String,
    pub act: Act,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Subpage {
    WindowsApps,
    Security,
}

impl Subpage {
    pub fn title(self) -> &'static str {
        match self {
            Self::WindowsApps => pages::windows_apps::TITLE,
            Self::Security => pages::security::TITLE,
        }
    }
}

pub struct App {
    pub window: Window,
    pub handle: Handle<Message>,
    lane: Lane,
    /// Goes up with every change: what was read before the last one is out of date.
    version: u64,
    pub page: Page,
    pub subpage: Option<Subpage>,
    /// The control whose menu is open.
    pub open: Option<String>,
    /// What is typed to find something in an open list.
    pub typed: String,
    pub search: String,
    /// The row a search led to, marked for a moment.
    pub found: Option<String>,
    pub notice: Option<String>,
    pub ask: Option<Ask>,
    pub values: HashMap<&'static str, Value>,
    pub state: pages::State,
}

impl App {
    pub fn new(args: &[String], handle: Handle<Message>) -> Result<Self> {
        let mut app = Self {
            window: Window::default(),
            handle,
            lane: Lane::new(),
            version: 0,
            page: Page::Home,
            subpage: None,
            open: None,
            typed: String::new(),
            search: String::new(),
            found: None,
            notice: None,
            ask: None,
            values: HashMap::new(),
            state: pages::State::default(),
        };
        app.opened(args);
        Ok(app)
    }

    pub fn go(&mut self, page: Page) {
        self.navigate(page, None);
    }

    pub fn windows_apps(&mut self, replaced: bool) {
        self.state.windows.replaced = replaced;
        self.navigate(Page::Apps, Some(Subpage::WindowsApps));
    }

    pub fn security(&mut self) {
        self.navigate(Page::Privacy, Some(Subpage::Security));
    }

    pub fn title(&self) -> &'static str {
        self.subpage.map(Subpage::title).unwrap_or_else(|| pages::name(self.page))
    }

    fn navigate(&mut self, page: Page, subpage: Option<Subpage>) {
        pages::left(self);
        self.subpage = subpage;
        self.page = page;
        self.open = None;
        self.search.clear();
        self.found = None;
        self.notice = None;
        let title = self.title();
        self.window.set_title(format!("{title} – Settings"));
        self.load();
    }

    /// Goes to a row somewhere else, and marks it.
    pub fn show(&mut self, page: Page, row: &str) {
        if page == Page::Apps && matches!(row, pages::windows_apps::TITLE | pages::windows_apps::REPLACED) {
            return self.windows_apps(row == pages::windows_apps::REPLACED);
        }
        if page == Page::Privacy && row == pages::security::TITLE {
            return self.security();
        }
        self.go(page);
        self.found = Some(row.into());
        self.window.focus(ui::control(row));
    }

    /// Reads what this page shows.
    pub fn load(&mut self) {
        if self.subpage.is_some() {
            return pages::load(self);
        }
        let page = self.page;
        self.read(
            "values",
            move || {
                let settings = pages::groups(page).iter().flat_map(|group| group.settings);
                settings.map(|setting| (setting.id, setting.read())).collect::<Vec<_>>()
            },
            |app, values| {
                for (id, value) in values {
                    match value {
                        Some(value) => app.values.insert(id, value),
                        None => app.values.remove(id),
                    };
                }
            },
        );
        pages::load(self);
    }

    /// Reads on the worker, then puts the answer in the state, unless a change came between.
    pub fn read<T: Send + 'static>(
        &self,
        key: &str,
        read: impl FnOnce() -> T + Send + 'static,
        put: impl FnOnce(&mut Self, T) + Send + 'static,
    ) {
        let (handle, version) = (self.handle.clone(), self.version);
        self.lane.push(&self.handle, format!("read {key}"), move || {
            let value = read();
            handle.send(Box::new(move |app| {
                if app.version == version {
                    put(app, value);
                }
            }));
        });
    }

    /// Changes something on the worker, then reads the page again: what shows is what Windows
    /// has. The caller has already shown the new value.
    pub fn change(&mut self, key: impl Into<String>, work: impl FnOnce() -> Result<()> + Send + 'static) {
        self.version += 1;
        self.notice = None;
        let (handle, version) = (self.handle.clone(), self.version);
        self.lane.push(&self.handle, key.into(), move || {
            let failed = work().err();
            handle.send(Box::new(move |app| {
                if let Some(error) = failed {
                    app.fail(&error);
                }
                // While a slider moves, only its last change reads back.
                if app.version == version {
                    app.load();
                }
            }));
        });
    }

    /// Work that may take seconds, on a thread of its own.
    pub fn slow<T: Send + 'static>(
        &self,
        name: &str,
        work: impl FnOnce() -> T + Send + 'static,
        put: impl FnOnce(&mut Self, T) + Send + 'static,
    ) {
        self.handle.spawn(name, move |handle| {
            lane::com();
            let value = work();
            handle.send(Box::new(move |app| put(app, value)));
        });
    }

    pub fn set(&mut self, setting: &'static Setting, value: Value) {
        self.values.insert(setting.id, value);
        self.change(setting.id, move || setting.write(value));
    }

    pub fn fail(&mut self, error: &anyhow::Error) {
        log::warn!("{error:#}");
        self.notice = Some(explain(error));
    }

    pub fn confirm(&mut self, title: &str, body: &str, yes: &str, act: impl Fn(&mut Self) + 'static) {
        self.ask = Some(Ask { title: title.into(), body: body.into(), yes: yes.into(), act: Rc::new(act) });
    }

    /// Opens a page of Windows' own Settings, for the few things it keeps to itself.
    pub fn windows_page(&mut self, page: &str) {
        let target = format!("ms-settings:{page}");
        self.window.modal(move |owner| ui::shell_open(owner, &target, ""));
    }
}

impl Model for App {
    type Message = Message;
    fn window(&mut self) -> &mut Window {
        &mut self.window
    }
    fn view(&self) -> El<Self> {
        ui::window(self)
    }
    fn message(&mut self, message: Message) {
        message(self);
    }
    /// The first argument is a page by the name Windows has for it, or ours.
    fn opened(&mut self, args: &[String]) {
        let asked = args.iter().find(|arg| !arg.starts_with("--"));
        if matches!(asked.map(String::as_str), Some("windows-apps" | pages::windows_apps::TITLE)) {
            return self.windows_apps(args.iter().any(|arg| arg == "--replaced"));
        }
        if asked.is_some_and(|name| name.eq_ignore_ascii_case(pages::security::TITLE)) {
            return self.security();
        }
        let page = asked.and_then(|name| {
            Page::of(name).or_else(|| Page::ALL.into_iter().find(|&page| pages::name(page).eq_ignore_ascii_case(name)))
        });
        self.go(page.unwrap_or(Page::Home));
        if let Some(row) = args.iter().position(|arg| arg == "--row").and_then(|at| args.get(at + 1)) {
            self.show(self.page, &row.clone());
        }
    }
    fn shown(&mut self, visible: bool) {
        if visible {
            self.load();
        }
    }
    fn shortcut(&mut self, event: &Event, mods: Modifiers) -> bool {
        find::shortcut(self, event, mods)
    }
}
