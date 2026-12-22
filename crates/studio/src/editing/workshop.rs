//! The person's Wallpaper Engine library: looking for it, making its wallpapers themes, and their
//! settings. It reads other programs' folders and can take a moment, so a worker does it.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use anyhow::{Context, Result};
use glaze_integrations::games::steam;
use glaze_workshop::{Changes, Item, Setting};
use serde_json::{Value, json};

use crate::actions::Edit;
use crate::app::{App, Msg};
use crate::docs::{DocId, token};
use crate::library::{Origin, Wallpaper};

#[derive(Default)]
pub struct State {
    /// Steam's libraries.
    roots: Arc<[PathBuf]>,
    items: Vec<Item>,
    /// The folder of the one being made a theme.
    making: Option<PathBuf>,
    /// Settings changed and not written yet, by theme folder: scenes take a moment to make.
    waiting: BTreeMap<PathBuf, Changes>,
    /// Those being written now.
    writing: Option<(PathBuf, Changes)>,
    /// The one being looked at.
    read: RefCell<Option<Rc<About>>>,
}

/// What the details page shows of a wallpaper, as long as its theme is of this age.
pub struct About {
    dir: PathBuf,
    age: Option<std::time::SystemTime>,
    settings: Vec<Setting>,
    /// What of it isn't shown.
    pub missing: Vec<String>,
    /// Its page in the Workshop.
    pub page: Option<String>,
}

#[derive(Debug)]
pub enum Done {
    Found(Vec<PathBuf>, Vec<Item>),
    /// It is a theme now, for this display or all of them.
    Made(Option<usize>, Result<PathBuf, String>),
    Written(Result<(), String>),
}

/// Steam's libraries, and the wallpapers in them.
fn find() -> (Vec<PathBuf>, Vec<Item>) {
    let roots = steam::read_registry().0.map(|steam| steam::discover_library_roots(&steam)).unwrap_or_default();
    let items = glaze_workshop::find(&roots);
    (roots, items)
}

fn work(app: &App, job: impl FnOnce() -> Done + Send + 'static) {
    let Some(inbox) = app.inbox.clone().filter(|_| !app.fixture) else { return };
    let thread = app.thread;
    std::thread::spawn(move || {
        let _ = inbox.send(Msg::Workshop(job()));
        crate::wake(thread);
    });
}

/// Looks for the library again: when Studio opens, and when its wallpapers are looked at.
pub fn look(app: &App) {
    work(app, || {
        let (roots, items) = find();
        Done::Found(roots, items)
    });
}

/// Looks for it now, for an agent that waits for the answer.
pub fn look_now(app: &mut App) {
    if !app.fixture {
        let (roots, items) = find();
        found(app, roots, items);
    }
}

fn found(app: &mut App, roots: Vec<PathBuf>, items: Vec<Item>) {
    app.workshop.roots = roots.into();
    if app.workshop.items != items {
        app.workshop.items = items;
        app.rescan();
    }
}

pub fn done(app: &mut App, done: Done) {
    match done {
        Done::Found(roots, items) => found(app, roots, items),
        Done::Made(display, made) => {
            app.workshop.making = None;
            match made {
                Ok(dir) => {
                    app.rescan();
                    if let Some(i) = app.library.by_dir(&dir) {
                        // Where it was asked for; the page may be about another display by now.
                        let now = std::mem::replace(&mut app.nav.wallpaper_display, display);
                        super::wallpapers::use_wallpaper(app, i);
                        app.nav.wallpaper_display = now;
                    }
                }
                Err(why) => app.alert(why),
            }
        }
        Done::Written(result) => {
            app.workshop.writing = None;
            app.workshop.read.take();
            if let Err(why) = result {
                app.alert(why);
            }
            write(app);
        }
    }
    app.dirty = true;
}

fn made(item: &Item, roots: &[PathBuf]) -> Result<PathBuf> {
    let themes = glaze_config::user_themes_dir()?;
    std::fs::create_dir_all(&themes)?;
    glaze_workshop::bring_in(item, roots, &themes).with_context(|| format!("{} can\u{2019}t be shown", item.title))
}

/// Makes `item` a theme and uses it on `display`, or on all of them.
pub fn bring_in(app: &mut App, item: Item, display: Option<usize>) {
    if app.workshop.making.is_some() {
        return app.toast("One moment: another wallpaper is still being made ready", None);
    }
    glaze_telemetry::used(glaze_telemetry::Feature::Workshop);
    app.workshop.making = Some(item.dir.clone());
    let roots = app.workshop.roots.clone();
    work(app, move || Done::Made(display, made(&item, &roots).map_err(|e| format!("{e:#}"))));
}

/// The same for an agent that waits for it: its place in the library.
pub fn bring_in_now(app: &mut App, dir: &Path) -> Result<usize> {
    let item = glaze_workshop::at(dir).context("It isn't in the Wallpaper Engine library any more.")?;
    let dir = made(&item, &app.workshop.roots)?;
    app.rescan();
    app.library.by_dir(&dir).context("The wallpaper is not in the library.")
}

/// Puts what was found, and isn't a theme yet, into the library.
pub fn offer(app: &mut App) {
    app.library.offer(&app.workshop.items);
}

/// Whether `w` is being made a theme right now.
pub fn making(app: &App, w: &Wallpaper) -> bool {
    w.origin == Origin::Workshop && app.workshop.making.as_ref() == Some(&w.dir)
}

// --- Settings -------------------------------------------------------------------------------

/// What a setting's edits start with; the theme's folder and the setting's id follow.
pub const PATH: &str = "/workshop:";

pub fn edit(w: &Wallpaper, setting: &Setting) -> Edit {
    Edit::new(DocId::Studio, format!("{PATH}{}/{}", token(&w.dir.display().to_string()), token(&setting.id)), setting.label.clone())
}

fn place(path: &str) -> Option<(PathBuf, String)> {
    let plain = |part: &str| part.replace("~1", "/").replace("~0", "~");
    let (dir, id) = path.strip_prefix(PATH)?.split_once('/')?;
    Some((plain(dir).into(), plain(id)))
}

/// Reads up on the wallpaper in `dir`: a theme made of one, or one in the library.
pub fn about(app: &App, dir: &Path) -> Rc<About> {
    let age = std::fs::metadata(dir.join(glaze_theme::MANIFEST)).and_then(|file| file.modified()).ok();
    let mut read = app.workshop.read.borrow_mut();
    if let Some(about) = &*read
        && about.dir == dir
        && about.age == age
    {
        return about.clone();
    }
    let from = glaze_workshop::origin(dir);
    let about = Rc::new(About {
        dir: dir.to_owned(),
        age,
        settings: glaze_workshop::settings(dir),
        page: from.as_ref().map_or_else(|| glaze_workshop::at(dir)?.page(), |from| from.page.clone()),
        missing: from.unwrap_or_default().missing,
    });
    *read = Some(about.clone());
    about
}

/// The settings of the wallpaper in `dir`, with those that are still being written.
pub fn settings(app: &App, dir: &Path) -> Vec<Setting> {
    let mut settings = about(app, dir).settings.clone();
    let writing = app.workshop.writing.iter().filter(|(of, _)| of == dir).map(|(_, changes)| changes);
    for (id, value) in writing.chain(app.workshop.waiting.get(dir)).flatten() {
        if let (Some(setting), Some(value)) = (settings.iter_mut().find(|setting| setting.id == *id), value) {
            setting.value = value.clone();
        }
    }
    settings
}

/// What a text field shows before it is typed in.
pub fn text(app: &App, path: &str) -> Option<String> {
    let (dir, id) = place(path)?;
    let setting = settings(app, &dir).into_iter().find(|setting| setting.id == id)?;
    Some(setting.value.as_str().map_or_else(|| setting.value.to_string(), str::to_owned))
}

/// Sets what `path` names; without a value, to what its maker chose. Returns whether it is one.
pub fn intercept(app: &mut App, path: &str, value: Option<Value>) -> bool {
    let Some((dir, id)) = place(path) else { return false };
    app.workshop.waiting.entry(dir).or_default().insert(id, value);
    write(app);
    true
}

/// Everything in `dir` as its maker chose it.
pub fn reset(app: &mut App, dir: &Path) {
    let all = settings(app, dir).into_iter().map(|setting| (setting.id, None)).collect();
    app.workshop.waiting.insert(dir.to_owned(), all);
    write(app);
}

/// Writes what waits, one wallpaper at a time.
fn write(app: &mut App) {
    if app.workshop.writing.is_some() {
        return;
    }
    let Some((dir, changes)) = app.workshop.waiting.pop_first() else { return };
    app.workshop.writing = Some((dir.clone(), changes.clone()));
    let roots = app.workshop.roots.clone();
    work(app, move || Done::Written(glaze_workshop::set(&dir, &changes, &roots).map_err(|e| format!("{e:#}"))));
}

/// Sets `changes` now, for an agent that waits for it.
pub fn set_now(app: &App, dir: &Path, changes: &serde_json::Map<String, Value>) -> Result<()> {
    let changes = changes.iter().map(|(id, value)| (id.clone(), (!value.is_null()).then(|| value.clone()))).collect();
    glaze_workshop::set(dir, &changes, &app.workshop.roots)
}

/// The settings as an agent reads them.
pub fn told(dir: &Path) -> Value {
    use glaze_workshop::Control;
    glaze_workshop::settings(dir)
        .into_iter()
        .map(|setting| {
            let takes = match setting.control {
                Control::Switch => json!("true or false"),
                Control::Slider { min, max, step } => json!({ "from": min, "to": max, "step": step }),
                Control::Choice(options) => options.into_iter().map(|(value, name)| json!({ "value": value, "name": name })).collect(),
                Control::Color => json!("#rrggbb"),
                Control::Text => json!("text"),
            };
            json!({ "id": setting.id, "name": setting.label, "value": setting.value, "takes": takes })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::{Action, Filter};
    use crate::library::{Library, WORKSHOP};
    use crate::panel::{Command, Page};

    /// A Steam library with a page, a film, a scene and a program, and a folder for themes.
    fn library(name: &str) -> (PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("glaze-studio-workshop-{}", std::process::id())).join(name);
        let _ = std::fs::remove_dir_all(&root);
        let page = json!({
            "title": "Rainy window", "type": "web", "file": "index.html",
            "general": { "properties": {
                "drops": { "type": "slider", "text": "Drops", "min": 0, "max": 400, "step": 10, "value": 120, "order": 1 },
                "scheme": { "type": "color", "text": "Glow", "value": "0.2 0.4 0.8", "order": 2 },
                "clock": { "type": "bool", "text": "Show a clock", "value": true, "order": 3 },
                "speed": { "type": "combo", "text": "Speed", "value": "slow", "order": 4,
                    "options": [{ "label": "Slow", "value": "slow" }, { "label": "Fast", "value": "fast" }] },
                "words": { "type": "textinput", "text": "Words", "value": "Good evening", "order": 5 },
            } },
        });
        let items = [
            ("900000001", page, "lantern-rain"),
            ("900000002", json!({ "title": "Night train", "type": "video", "file": "train.mp4" }), "charge-city"),
            ("900000003", json!({ "title": "Koi pond", "type": "scene", "file": "scene.json" }), "first-ice"),
            ("900000004", json!({ "title": "Aquarium", "type": "application", "file": "fish.exe" }), "honeywave"),
        ];
        let themes = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../themes");
        for (id, mut project, look) in items {
            let dir = root.join("steamapps").join("workshop").join("content").join("431960").join(id);
            std::fs::create_dir_all(&dir).unwrap();
            for kind in ["jpg", "png", "webp"] {
                if std::fs::copy(themes.join(look).join(format!("preview.{kind}")), dir.join(format!("preview.{kind}"))).is_ok() {
                    project["preview"] = json!(format!("preview.{kind}"));
                }
            }
            std::fs::write(dir.join(project["file"].as_str().unwrap()), "").unwrap();
            std::fs::write(dir.join("project.json"), project.to_string()).unwrap();
        }
        let themes = root.join("themes");
        std::fs::create_dir_all(&themes).unwrap();
        (root, themes)
    }

    /// Studio on its Wallpapers page, with that library and the bundled wallpapers.
    fn app(root: &Path, themes: &Path) -> App {
        let ui = glaze_ui::Ui::new().unwrap();
        let mut app = crate::goldens::window_app(true, &ui, (1440, 960));
        app.workshop.items = glaze_workshop::find(&[root.to_owned()]);
        let bundled = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../themes");
        app.library = Library::scan_in(&[themes.to_owned(), bundled], std::fs::canonicalize(themes).ok().as_deref(), None);
        offer(&mut app);
        app.run(Action::Panel(Command::Open(Page::Wallpapers)));
        app
    }

    fn at(app: &App, name: &str) -> usize {
        app.library.items.iter().position(|w| w.name == name).unwrap()
    }

    #[test]
    fn the_library_is_listed_and_a_used_one_becomes_yours() {
        let (root, themes) = library("listed");
        let mut studio = app(&root, &themes);
        let labels = |app: &App| -> Vec<(String, &'static str)> {
            app.library.items.iter().filter(|w| w.category() == WORKSHOP).map(|w| (w.name.clone(), w.kind_label())).collect()
        };
        assert_eq!(labels(&studio), [("Koi pond", "Scene"), ("Night train", "Video"), ("Rainy window", "Web page"), ("Aquarium", "Program")].map(|(name, kind)| (name.to_owned(), kind)));
        assert_eq!(studio.library.items.last().unwrap().name, "Aquarium", "after everything of Glaze");
        let rain = at(&studio, "Rainy window");
        studio.run(Action::Favourite(rain));
        assert!(crate::builder::cannot_edit(&studio.library.items[rain]).is_some());
        studio.run(Action::UseWallpaper(at(&studio, "Aquarium")));
        assert!(studio.workshop.making.is_none(), "programs aren't run");
        studio.run(Action::UseWallpaper(rain));
        assert!(making(&studio, &studio.library.items[rain]));

        let item = glaze_workshop::at(&studio.library.items[rain].dir).unwrap();
        glaze_workshop::bring_in(&item, &[], &themes).unwrap();
        let studio = app(&root, &themes);
        assert_eq!(labels(&studio).len(), 4, "listed once");
        let mine = &studio.library.items[at(&studio, "Rainy window")];
        assert!(mine.editable() && mine.preview.is_some() && mine.error.is_none(), "{mine:?}");
        assert_eq!((mine.id.as_str(), mine.apply_as.ends_with("workshop-900000001")), ("workshop-900000001", true));
    }

    #[test]
    fn a_changed_setting_shows_at_once_and_waits_its_turn() {
        let (root, themes) = library("settings");
        glaze_workshop::bring_in(&glaze_workshop::find(&[root.clone()]).into_iter().find(|item| item.title == "Rainy window").unwrap(), &[], &themes).unwrap();
        let mut studio = app(&root, &themes);
        let rain = at(&studio, "Rainy window");
        let dir = studio.library.items[rain].dir.clone();
        let shown = |app: &App| settings(app, &dir).into_iter().map(|setting| setting.value).collect::<Vec<_>>();
        assert_eq!(shown(&studio), [json!(120.0), json!("#3366cc"), json!(true), json!("slow"), json!("Good evening")]);
        let edits: Vec<_> = settings(&studio, &dir).iter().map(|setting| edit(&studio.library.items[rain], setting)).collect();
        studio.run(Action::Set(edits[0].clone(), json!(40)));
        studio.run(Action::Set(edits[1].clone(), json!("#ff0000")));
        assert_eq!(shown(&studio)[..2], [json!(40), json!("#ff0000")]);
        let (first, second) = (studio.workshop.writing.clone().unwrap(), studio.workshop.waiting[&dir].clone());
        assert_eq!((first.1.len(), second.len()), (1, 1), "the second waits for the first");
        glaze_workshop::set(&dir, &first.1, &[]).unwrap();
        done(&mut studio, Done::Written(Ok(())));
        glaze_workshop::set(&dir, &second, &[]).unwrap();
        done(&mut studio, Done::Written(Ok(())));
        assert_eq!(shown(&studio)[..2], [json!(40.0), json!("#ff0000")]);
        assert_eq!(text(&studio, &edits[4].path).as_deref(), Some("Good evening"));
        // "As is" is what its maker chose.
        studio.run(Action::Unset(edits[1].clone()));
        assert_eq!(studio.workshop.writing.as_ref().unwrap().1.values().collect::<Vec<_>>(), [&None]);
    }

    #[test]
    #[ignore = "writes images: GLAZE_STUDIO_WINDOW_SHOTS=<dir>"]
    fn render_the_library() {
        let out = PathBuf::from(std::env::var_os("GLAZE_STUDIO_WINDOW_SHOTS").unwrap());
        let (root, themes) = library("shots");
        glaze_workshop::bring_in(&glaze_workshop::find(&[root.clone()]).into_iter().find(|item| item.title == "Rainy window").unwrap(), &[], &themes).unwrap();
        let mut ui = glaze_ui::Ui::new().unwrap();
        let mut studio = app(&root, &themes);
        studio.size = (1440, 1250);
        studio.run(Action::WallpaperFilter(Filter::Category(WORKSHOP.into())));
        for (name, wallpaper) in [("page", "Rainy window"), ("scene", "Koi pond"), ("program", "Aquarium")] {
            studio.run(Action::Panel(Command::Wallpaper(at(&studio, wallpaper))));
            let image = crate::goldens::shot(&mut studio, &mut ui);
            glaze_ui::golden::write(&image, &out.join(format!("workshop-{name}.png"))).unwrap();
        }
    }
}
