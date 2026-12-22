//! Wallpaper creation, selection, copying and removal.

use glaze_theme::Fit;
use serde_json::{Value, json};

use crate::actions::{Action, FieldId, Page, Source};
use crate::app::{App, Overlay};
use crate::docs::{DocId, Op};
use crate::library::{NewWallpaper, Origin};

pub fn run(app: &mut App, action: Action) {
    match action {
        Action::UseWallpaper(i) => use_wallpaper(app, i),
        Action::WallpaperFilter(f) => {
            app.nav.filter = f;
            app.nav.scroll.clear();
        }
        Action::Favourite(i) => favourite(app, i),
        Action::NextWallpaper => next(app),
        Action::AddWallpaper => {
            app.go(Page::Wallpapers);
            app.overlay = Some(Overlay::AddWallpaper {
                source: None,
                picked: None,
            });
        }
        Action::AddSource(source) => {
            if source == Source::Web {
                open_add(app, source, None);
                app.focus_field(FieldId::AddUrl);
                return;
            }
            let (title, folder, filters) = match source {
                Source::File => (
                    "Choose a picture, video, shader or 3D scene",
                    false,
                    crate::dialogs::WALLPAPER_FILES,
                ),
                Source::Folder => ("Choose a folder of pictures", true, &[][..]),
                Source::App => ("Choose a program", false, crate::dialogs::PROGRAMS),
                Source::Web => unreachable!(),
            };
            if let Some(path) = crate::dialogs::pick(app.window, title, folder, filters) {
                // A picture or a folder needs no more answers; an app may take arguments.
                if source != Source::App {
                    return add_files(app, vec![path]);
                }
                let picked = path.display().to_string();
                app.texts
                    .insert(FieldId::AddName, crate::library::suggested_name(&picked));
                open_add(app, source, Some(picked));
            }
        }
        Action::AddChoose(_) => {
            if let Some(path) = crate::dialogs::pick(
                app.window,
                "Choose a web page",
                false,
                crate::dialogs::PAGES,
            ) {
                let picked = path.display().to_string();
                app.texts
                    .insert(FieldId::AddName, crate::library::suggested_name(&picked));
                app.overlay = Some(Overlay::AddWallpaper {
                    source: Some(Source::Web),
                    picked: Some(picked),
                });
            }
        }
        Action::AddBack => {
            app.overlay = Some(Overlay::AddWallpaper {
                source: None,
                picked: None,
            })
        }
        Action::AddCommit(use_it) => add(app, use_it),
        Action::UseWallpaperOn(i, display) => {
            app.nav.wallpaper_display = Some(display);
            use_wallpaper(app, i);
        }
        Action::CopyWallpaper(i) => copy(app, i),
        Action::RemoveWallpaper(i) => remove(app, i),
        _ => {}
    }
}

/// The Add page for what still has a question to answer: a page's address, an app's arguments.
fn open_add(app: &mut App, source: Source, picked: Option<String>) {
    app.overlay = Some(Overlay::AddWallpaper { source: Some(source), picked });
    if let Some(state) = &mut app.panel {
        state.page = crate::panel::Page::AddWallpaper;
    }
}

/// The wallpapers some displays have of their own, by display. One that was set by a display's
/// number counts under its lasting name.
fn own_themes(app: &App) -> serde_json::Map<String, Value> {
    let own = app.get(DocId::Config, "/display_themes").and_then(Value::as_object).cloned().unwrap_or_default();
    own.into_iter().map(|(name, theme)| {
        let display = app.monitors.iter().position(|m| m.device == name);
        (display.and_then(|i| app.display_ids.get(i)).cloned().unwrap_or(name), theme)
    }).collect()
}

/// Whether wallpaper `i` is the one on `display`.
fn is_on(app: &App, i: usize, display: usize) -> bool {
    let w = &app.library.items[i];
    let own = app.display_ids.get(display).and_then(|id| own_themes(app).get(id).cloned());
    match own.as_ref().and_then(Value::as_str) {
        Some(name) => name == w.apply_as,
        None => w.active,
    }
}

/// Whether wallpaper `i` shows where a click on a card would put it.
pub fn is_shown(app: &App, i: usize) -> bool {
    match app.nav.wallpaper_display {
        Some(display) => is_on(app, i, display),
        None => app.library.items[i].active,
    }
}

/// The displays wallpaper `i` is on, or would be while the wallpaper is off.
pub fn displays_of(app: &App, i: usize) -> Vec<usize> {
    (0..app.monitors.len()).filter(|&display| is_on(app, i, display)).collect()
}

/// The wallpaper on `display`, or that would be while the wallpaper is off.
pub fn on_display(app: &App, display: usize) -> Option<usize> {
    (0..app.library.items.len()).find(|&i| is_on(app, i, display))
}

/// Whether any display is set to wallpaper `i`, also one that is not connected now.
pub fn in_use(app: &App, i: usize) -> bool {
    let w = &app.library.items[i];
    w.active || own_themes(app).values().any(|theme| *theme == json!(w.apply_as))
}

/// The displays wallpaper `i` is on, in words. `None` while every display shows the same.
pub fn shown_where(app: &App, i: usize) -> Option<String> {
    if app.monitors.len() < 2 || own_themes(app).is_empty() || !app.wallpaper_enabled() {
        return None;
    }
    let on: Vec<_> = crate::panel::controls::display_order(app).into_iter()
        .filter(|&display| is_on(app, i, display))
        .map(|display| crate::panel::controls::display_label(app, display))
        .collect();
    (!on.is_empty()).then(|| on.join(", "))
}

/// Puts `name` on the display the page is about, or on all of them.
pub fn placing(app: &App, name: &str) -> Vec<Op> {
    placing_on(app, name, app.nav.wallpaper_display)
}

/// Puts `name` on `display`, or on all of them. `theme` is the main display's, and what a display
/// without its own shows.
pub fn placing_on(app: &App, name: &str, display: Option<usize>) -> Vec<Op> {
    let op = |path: &str, value| Op { doc: DocId::Config, path: path.into(), value };
    let before = own_themes(app);
    let mut own = before.clone();
    let mut main = crate::app::theme_name(&app.docs).unwrap_or_default();
    match display.filter(|&d| d < app.display_ids.len()) {
        None => {
            own.clear();
            main = name.to_owned();
        }
        Some(display) if app.monitors[display].primary => {
            for (id, _) in app.display_ids.iter().zip(&app.monitors).filter(|(_, m)| !m.primary) {
                own.entry(id.clone()).or_insert_with(|| json!(main));
            }
            main = name.to_owned();
        }
        Some(display) => {
            own.insert(app.display_ids[display].clone(), json!(name));
        }
    }
    own.retain(|_, theme| *theme != json!(main));
    let mut edits = vec![op("/theme", Some(json!(main)))];
    if own != before {
        edits.push(op("/display_themes", (!own.is_empty()).then_some(Value::Object(own))));
    }
    edits
}

/// Uses wallpaper `i` where the page says: one undoable step, and a toast with Undo.
pub fn use_wallpaper(app: &mut App, i: usize) {
    let Some(w) = app.library.items.get(i).cloned() else {
        return;
    };
    if w.error.is_some() {
        app.alert(format!("{} can't load", w.name));
        return;
    }
    if w.origin == Origin::Workshop {
        return match glaze_workshop::at(&w.dir) {
            Some(item) => super::workshop::bring_in(app, item, app.nav.wallpaper_display),
            None => app.alert(format!("{} isn\u{2019}t in the Wallpaper Engine library any more", w.name)),
        };
    }
    if app.wallpaper_enabled() && is_shown(app, i) && (app.nav.wallpaper_display.is_some() || own_themes(app).is_empty()) {
        app.nav.wallpaper = None;
        return;
    }
    let mut edits = placing(app, &w.apply_as);
    if !app.wallpaper_enabled() {
        edits.push(Op {
            doc: DocId::Config,
            path: "/wallpaper_enabled".into(),
            value: Some(json!(true)),
        });
    }
    app.apply(&format!("Use {}", w.name), edits);
    glaze_telemetry::used(glaze_telemetry::Feature::WallpaperChosen);
    if !app.wallpaper_enabled() || !is_shown(app, i) {
        return;
    }
    // The details beside the grid follow the desktop, also when this is undone.
    app.nav.wallpaper = None;
    let mut recent: Vec<Value> = app
        .get(DocId::Studio, "/recent_wallpapers")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    recent.retain(|v| v.as_str() != Some(&w.apply_as));
    recent.insert(0, json!(w.apply_as));
    recent.truncate(8);
    app.apply(
        "Recent",
        vec![Op {
            doc: DocId::Studio,
            path: "/recent_wallpapers".into(),
            value: Some(Value::Array(recent)),
        }],
    );
    let missing = if w.workshop { glaze_workshop::origin(&w.dir).unwrap_or_default().missing } else { Vec::new() };
    let text = if !missing.is_empty() {
        format!("Using {}, without {}", w.name, missing.join(", "))
    } else if w.brings_look {
        format!("Using {} and its look", w.name)
    } else {
        format!("Using {}", w.name)
    };
    app.toast_undo(text);
}

fn add(app: &mut App, use_it: bool) {
    let Some(Overlay::AddWallpaper { source, picked }) = app.overlay.clone() else {
        return;
    };
    let input = match source {
        Some(Source::Web) => picked
            .clone()
            .unwrap_or_else(|| app.text(&FieldId::AddUrl).trim().to_owned()),
        _ => picked.clone().unwrap_or_default(),
    };
    if input.is_empty() {
        app.alert("Type a web address first");
        return;
    }
    if source == Some(Source::Web) && picked.is_none() && app.text(&FieldId::AddName).is_empty() {
        // The address was typed: go on to the details.
        app.texts
            .insert(FieldId::AddName, crate::library::suggested_name(&input));
        app.overlay = Some(Overlay::AddWallpaper {
            source,
            picked: Some(input),
        });
        app.blur_field();
        return;
    }
    let fit = match app.text(&FieldId::Text(DocId::Studio, "/add_fit".into())) {
        "contain" => Fit::Contain,
        "stretch" => Fit::Stretch,
        "center" => Fit::Center,
        _ => Fit::Cover,
    };
    let new = NewWallpaper {
        source: input,
        name: app.text(&FieldId::AddName).to_owned(),
        fit,
        args: app.text(&FieldId::AddArgs).to_owned(),
    };
    let root = match glaze_config::user_themes_dir() {
        Ok(root) => root,
        Err(e) => return app.alert(format!("{e:#}")),
    };
    match crate::library::create_in(&root, &new) {
        Ok(dir) => {
            app.rescan();
            app.overlay = None;
            app.blur_field();
            for id in [FieldId::AddUrl, FieldId::AddName, FieldId::AddArgs] {
                app.texts.remove(&id);
            }
            if let Some(i) = app.library.by_dir(&dir) {
                app.nav.wallpaper = Some(i);
                app.nav.filter = Default::default();
                if use_it {
                    use_wallpaper(app, i);
                } else {
                    app.toast(format!("Added {}", new.name.trim()), None);
                }
            }
        }
        Err(e) => app.alert(format!("{e:#}")),
    }
}

/// Files dropped on Studio or picked with Add: each becomes a wallpaper and the first one goes
/// on the desktop at once.
pub fn add_files(app: &mut App, files: Vec<std::path::PathBuf>) {
    let root = match glaze_config::user_themes_dir() {
        Ok(root) => root,
        Err(e) => return app.alert(format!("{e:#}")),
    };
    let mut added = Vec::new();
    let mut failed = None;
    for file in files {
        if let Some(item) = glaze_workshop::at(&file) {
            super::workshop::bring_in(app, item, app.nav.wallpaper_display);
            continue;
        }
        let source = file.display().to_string();
        let name = crate::library::suggested_name(&source);
        match crate::library::create_in(&root, &NewWallpaper { source, name, fit: Fit::Cover, args: String::new() }) {
            Ok(dir) => added.push(dir),
            Err(e) => failed = Some(format!("{e:#}")),
        }
    }
    if !added.is_empty() {
        glaze_telemetry::used(glaze_telemetry::Feature::WallpaperAdded);
        app.rescan();
        app.nav.filter = Default::default();
        app.overlay = None;
        if let Some(i) = app.library.by_dir(&added[0]) {
            use_wallpaper(app, i);
        }
        if added.len() > 1 {
            app.toast(format!("Added {} wallpapers", added.len()), None);
        }
    }
    if let Some(why) = failed {
        app.alert(why);
    }
}

/// The same choice core makes on its schedule, as a step that can be undone.
fn next(app: &mut App) {
    let picked = glaze_config::Config::load().ok().and_then(|config| glaze_theme::rotation::pick(&config));
    match picked.and_then(|name| app.library.items.iter().position(|w| w.apply_as == name)) {
        Some(i) => {
            // Displays with a wallpaper of their own keep it, as they do on the schedule.
            let theme = json!(app.library.items[i].apply_as);
            app.apply("Next wallpaper", vec![Op { doc: DocId::Config, path: "/theme".into(), value: Some(theme) }]);
            app.nav.wallpaper = None;
        }
        None => app.toast("There is no other wallpaper to show", None),
    }
}

const FAVOURITES: &str = "/favourite_wallpapers";

/// Whether the wallpaper is a favourite (kept in Studio's settings by what applies it).
pub fn is_favourite(app: &App, w: &crate::library::Wallpaper) -> bool {
    app.get(DocId::Studio, FAVOURITES)
        .and_then(Value::as_array)
        .is_some_and(|all| all.iter().any(|v| v.as_str() == Some(&w.apply_as)))
}

fn favourite(app: &mut App, i: usize) {
    let Some(w) = app.library.items.get(i) else { return };
    let name = w.apply_as.clone();
    let on = is_favourite(app, w);
    let mut all: Vec<Value> = app.get(DocId::Studio, FAVOURITES)
        .and_then(Value::as_array).cloned().unwrap_or_default();
    all.retain(|v| v.as_str() != Some(&name));
    if !on {
        all.push(json!(name));
    }
    app.apply("Favorite", vec![Op {
        doc: DocId::Studio,
        path: FAVOURITES.into(),
        value: (!all.is_empty()).then_some(Value::Array(all)),
    }]);
}

fn copy(app: &mut App, i: usize) {
    let Some(w) = app.library.items.get(i).cloned() else {
        return;
    };
    let root = match glaze_config::user_themes_dir() {
        Ok(root) => root,
        Err(e) => return app.alert(format!("{e:#}")),
    };
    match crate::library::duplicate_into(&root, &w.dir) {
        Ok(dir) => {
            app.rescan();
            app.nav.wallpaper = app.library.by_dir(&dir);
            app.toast(format!("Made {} (copy): yours to change", w.name), None);
        }
        Err(e) => app.alert(format!("{e:#}")),
    }
}

fn remove(app: &mut App, i: usize) {
    let Some(w) = app.library.items.get(i).cloned() else {
        return;
    };
    if !w.editable() || w.active {
        return;
    }
    match crate::library::recycle(&w.dir) {
        Ok(()) => {
            app.rescan();
            app.nav.wallpaper = None;
            app.toast(
                format!("Moved {} to the Recycle Bin", w.name),
                Some(("Show".into(), Action::Open("shell:RecycleBinFolder".into()))),
            );
        }
        Err(e) => app.alert(format!("{e:#}")),
    }
}
