//! Wallpaper creation, selection, copying and removal.

use glaze_theme::Fit;
use serde_json::{Value, json};

use crate::actions::{Action, FieldId, Page, Source};
use crate::app::{App, Overlay};
use crate::docs::{DocId, Op};
use crate::library::NewWallpaper;

pub fn run(app: &mut App, action: Action) {
    match action {
        Action::UseWallpaper(i) => use_wallpaper(app, i),
        Action::WallpaperFilter(f) => {
            app.nav.filter = f;
            app.nav.scroll.clear();
        }
        Action::Favourite(i) => favourite(app, i),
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

/// Uses wallpaper `i`: the config's theme, one undoable step, and a toast with Undo.
pub fn use_wallpaper(app: &mut App, i: usize) {
    let Some(w) = app.library.items.get(i).cloned() else {
        return;
    };
    if w.error.is_some() {
        app.alert(format!("{} can't load", w.name));
        return;
    }
    if w.active && app.wallpaper_enabled() {
        app.nav.wallpaper = None;
        return;
    }
    let mut edits = vec![Op {
        doc: DocId::Config,
        path: "/theme".into(),
        value: Some(json!(w.apply_as)),
    }];
    if !app.wallpaper_enabled() {
        edits.push(Op {
            doc: DocId::Config,
            path: "/wallpaper_enabled".into(),
            value: Some(json!(true)),
        });
    }
    app.apply(&format!("Use {}", w.name), edits);
    if !app.wallpaper_enabled() || app.library.active() != Some(i) {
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
    let text = if w.brings_look {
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
            app.library =
                crate::library::Library::scan(crate::app::theme_name(&app.docs).as_deref());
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
        let source = file.display().to_string();
        let name = crate::library::suggested_name(&source);
        match crate::library::create_in(&root, &NewWallpaper { source, name, fit: Fit::Cover, args: String::new() }) {
            Ok(dir) => added.push(dir),
            Err(e) => failed = Some(format!("{e:#}")),
        }
    }
    if !added.is_empty() {
        app.library = crate::library::Library::scan(crate::app::theme_name(&app.docs).as_deref());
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
    app.apply("Favourite", vec![Op {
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
            app.library =
                crate::library::Library::scan(crate::app::theme_name(&app.docs).as_deref());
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
            app.library =
                crate::library::Library::scan(crate::app::theme_name(&app.docs).as_deref());
            app.nav.wallpaper = None;
            app.toast(
                format!("Moved {} to the Recycle Bin", w.name),
                Some(("Show".into(), Action::Open("shell:RecycleBinFolder".into()))),
            );
        }
        Err(e) => app.alert(format!("{e:#}")),
    }
}
