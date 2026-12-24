//! Wallpapers from the internet: what the Discover page looks for, shows and gets. Nothing is
//! asked of a website before that page is open.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use glaze_gallery::{Item, Page, Query, Source};
use serde_json::json;

use super::wallpapers::{Added, run_job};
use crate::actions::{Action, FieldId, Filter};
use crate::app::{App, Msg};
use crate::docs::{DocId, Op};

/// The websites, as Studio's file and the page name them.
pub const SOURCES: [(&str, Source, &str); 2] =
    [("commons", Source::Commons, "Wikimedia"), ("wallhaven", Source::Wallhaven, "Wallhaven")];
const SOURCE: &str = "/online_wallpapers";
/// Letters are still being typed for this long after the last one.
const TYPING: Duration = Duration::from_millis(600);
/// Small pictures fetched at the same time: enough to fill a page quickly, few enough to be polite.
const FETCHERS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Do {
    /// Shows this page (or the wallpapers on this PC).
    Open(bool),
    From(usize),
    More,
    Again,
    /// Gets one and puts it on the desktop.
    Use(usize),
    /// Gets one for later.
    Keep(usize),
    /// Stops getting it.
    Stop,
}

/// What the page asked for.
#[derive(Debug, Clone, PartialEq)]
struct Asked {
    source: Source,
    words: String,
}

pub struct Found {
    pub item: Arc<Item>,
    /// Its small picture, once it is here.
    pub preview: Option<PathBuf>,
}

pub struct Getting {
    /// Its folder's name, which is how it is known everywhere.
    pub folder: String,
    pub got: u64,
    pub of: Option<u64>,
    cancel: Arc<AtomicBool>,
}

#[derive(Default)]
pub struct State {
    asked: Option<Asked>,
    page: u32,
    pub found: Vec<Found>,
    pub searching: bool,
    pub more: bool,
    /// Why there is nothing, or no more, to show.
    pub problem: Option<String>,
    pub getting: Option<Getting>,
    /// Stops the search and the pictures of the question before.
    cancel: Arc<AtomicBool>,
    /// The words and when they were typed, until they are asked for.
    typed: Option<(String, Instant)>,
}

impl State {
    pub fn deadline(&self) -> Option<Instant> {
        self.typed.as_ref().map(|(_, at)| *at + TYPING)
    }
}

pub fn source(app: &App) -> usize {
    let name = app.get(DocId::Studio, SOURCE).and_then(|v| v.as_str());
    SOURCES.iter().position(|(id, ..)| Some(*id) == name).unwrap_or(0)
}

/// What a kind of wallpaper is called where it is looked for.
fn words_for(filter: &Filter) -> &str {
    match filter {
        Filter::Category(name) => match name.as_str() {
            "City & rain" => "city night",
            "Classic art" => "landscape painting",
            "Illustrated" => "illustration",
            "Cozy" => "cabin winter",
            other => other,
        },
        _ => "",
    }
}

/// What the page is about now: the words typed, or else the kind chosen.
fn wanted(app: &App) -> Asked {
    let typed = app.text(&FieldId::WallpaperSearch).trim();
    let words = if typed.is_empty() { words_for(&app.nav.filter) } else { typed };
    Asked { source: SOURCES[source(app)].1, words: words.to_lowercase() }
}

/// Whether pictures from websites belong on the page: they don't move.
pub fn has_pictures(app: &App) -> bool {
    app.nav.discover && app.nav.filter != Filter::Live
}

pub fn run(app: &mut App, what: Do) {
    match what {
        Do::Open(discover) => {
            app.nav.discover = discover;
            app.nav.filter = Filter::All;
            app.nav.scroll.clear();
        }
        Do::From(i) => app.apply("Wallpapers from", vec![Op { doc: DocId::Studio, path: SOURCE.into(), value: Some(json!(SOURCES[i].0)) }]),
        Do::More => {
            app.online.page += 1;
            search(app);
        }
        Do::Again => search(app),
        Do::Use(i) => get(app, i, true),
        Do::Keep(i) => get(app, i, false),
        Do::Stop => {
            if let Some(getting) = &app.online.getting {
                getting.cancel.store(true, Ordering::Relaxed);
            }
        }
    }
    app.dirty = true;
}

/// Asks for what the page shows once it is open and the typing has stopped.
pub fn tick(app: &mut App, now: Instant) {
    if app.fixture || !has_pictures(app) || crate::panel::current_page(app) != crate::panel::Page::Wallpapers {
        app.online.typed = None;
        return;
    }
    let wanted = wanted(app);
    if app.online.asked.as_ref() == Some(&wanted) {
        app.online.typed = None;
        return;
    }
    let first = app.online.asked.is_none() || app.text(&FieldId::WallpaperSearch).is_empty();
    match &app.online.typed {
        Some((words, at)) if *words == wanted.words && *at + TYPING > now => return,
        Some((words, _)) if *words == wanted.words => {}
        _ if !first => {
            app.online.typed = Some((wanted.words, now));
            return;
        }
        _ => {}
    }
    let state = &mut app.online;
    state.typed = None;
    state.asked = Some(wanted);
    state.page = 1;
    state.found.clear();
    search(app);
    app.dirty = true;
}

fn query(app: &App, words: String, page: u32) -> Query {
    let screen = app.monitors.iter().map(|m| (m.rect.width as u32, m.rect.height as u32)).max_by_key(|(w, h)| w * h);
    // At least Full HD, and no smaller than the largest display up to 1440p: few are 4K.
    let (w, h) = screen.unwrap_or((1920, 1080));
    Query { words, min_width: w.clamp(1920, 2560), min_height: h.clamp(1080, 1440), page, ..Query::default() }
}

/// What an agent looks for.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Look {
    #[serde(default)]
    pub words: String,
    pub site: Option<String>,
    pub page: Option<u32>,
}

/// The same question the page asks, answered before it returns.
pub fn look(app: &App, Look { words, site, page }: &Look) -> Result<Page> {
    let source = match site {
        Some(site) => SOURCES.iter().find(|(id, ..)| id == site).context("There is no such site here.")?.1,
        None => SOURCES[source(app)].1,
    };
    source.search(&query(app, words.trim().to_lowercase(), page.unwrap_or(1)), &AtomicBool::new(false))
}

fn search(app: &mut App) {
    let state = &mut app.online;
    let Some(asked) = state.asked.clone() else { return };
    state.cancel.store(true, Ordering::Relaxed);
    state.cancel = Arc::default();
    (state.searching, state.more, state.problem) = (true, false, None);
    let (cancel, page) = (state.cancel.clone(), state.page);
    let query = query(app, asked.words.clone(), page);
    let ask = move || {
        let result = asked.source.search(&query, &cancel);
        (asked, page, result)
    };
    app.work(ask, |app, (asked, page, result)| {
        if app.online.asked.as_ref() != Some(&asked) || app.online.page != page {
            return; // Another question is on its way already.
        }
        app.dirty = true;
        match result {
            Ok(found) => {
                let state = &mut app.online;
                state.searching = false;
                state.more = found.more;
                state.problem = found.note.map(str::to_owned);
                let known: Vec<_> = state.found.iter().map(|f| f.item.id.clone()).collect();
                state.found.extend(found.items.into_iter().filter(|item| !known.contains(&item.id))
                    .map(|item| Found { item: Arc::new(item), preview: None }));
                previews(app);
            }
            Err(why) => {
                app.online.searching = false;
                app.online.problem = Some(format!("{why:#}"));
            }
        }
    });
}

fn cache() -> Result<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA").context("LOCALAPPDATA is unavailable")?;
    Ok(PathBuf::from(local).join("glaze").join("online-previews"))
}

/// Fetches the small pictures that aren't here yet, a few at a time, in the page's order.
fn previews(app: &App) {
    let Some(inbox) = app.inbox.clone() else { return };
    let waiting: Vec<_> = app.online.found.iter().filter(|f| f.preview.is_none()).map(|f| f.item.clone()).rev().collect();
    let waiting = Arc::new(Mutex::new(waiting));
    for _ in 0..FETCHERS {
        let (waiting, inbox, cancel, thread) = (waiting.clone(), inbox.clone(), app.online.cancel.clone(), app.thread);
        std::thread::spawn(move || {
            let Ok(cache) = cache() else { return };
            loop {
                let Some(item) = waiting.lock().unwrap_or_else(|e| e.into_inner()).pop() else { return };
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                let Ok(path) = item.preview(&cache, &cancel) else { continue };
                let arrived = move |app: &mut App| {
                    if let Some(found) = app.online.found.iter_mut().find(|f| Arc::ptr_eq(&f.item, &item)) {
                        found.preview = Some(path);
                        app.dirty = true;
                    }
                };
                let _ = inbox.send(Msg::Finished(Box::new(arrived)));
                crate::wake(thread);
            }
        });
    }
}

/// Its place in the library when it is on this PC already.
pub fn here(app: &App, item: &Item) -> Option<usize> {
    let folder = item.folder();
    app.library.items.iter().position(|w| w.id == folder)
}

fn get(app: &mut App, i: usize, use_it: bool) {
    let Some(item) = app.online.found.get(i).map(|f| f.item.clone()) else { return };
    if let Some(at) = here(app, &item) {
        return if use_it { super::wallpapers::use_wallpaper(app, at) } else { app.toast("It is on this PC already", None) };
    }
    if app.library_busy {
        return app.toast("Another wallpaper is still being prepared", None);
    }
    let cancel = Arc::new(AtomicBool::new(false));
    app.online.getting = Some(Getting { folder: item.folder(), got: 0, of: item.bytes, cancel: cancel.clone() });
    let (inbox, thread, display) = (app.inbox.clone(), app.thread, app.nav.wallpaper_display);
    run_job(app, &format!("Getting {}…", item.title), move || {
        let progress = |got, of: Option<u64>| {
            let Some(inbox) = &inbox else { return };
            let _ = inbox.send(Msg::Finished(Box::new(move |app: &mut App| {
                if let Some(getting) = &mut app.online.getting {
                    (getting.got, getting.of) = (got, of.or(getting.of));
                    app.dirty = true;
                }
            })));
            crate::wake(thread);
        };
        match item.install(&glaze_config::user_themes_dir()?, &cancel, progress) {
            Ok(dir) => Ok(Added::New(dir, item.title.clone(), use_it, display)),
            Err(_) if cancel.load(Ordering::Relaxed) => Ok(Added::Stopped),
            Err(why) => Err(why),
        }
    });
}

/// "40 %", while it is on its way.
pub fn getting_label(app: &App, item: &Item) -> Option<String> {
    let getting = app.online.getting.as_ref().filter(|g| app.library_busy && g.folder == item.folder())?;
    Some(match getting.of.filter(|of| *of > 0) {
        Some(of) => format!("Getting {} %", (100 * getting.got / of).min(100)),
        None => "Getting…".into(),
    })
}

/// The Workshop's page for what is looked for, in the browser: subscribing needs Steam.
pub fn workshop(app: &App) -> Action {
    Action::Open(glaze_gallery::workshop_url(app.text(&FieldId::WallpaperSearch).trim()))
}
