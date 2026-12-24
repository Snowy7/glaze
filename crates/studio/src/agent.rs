//! What the person's own agents can ask of Studio (`glaze_agent`, `--agent`): the settings it
//! shows, the themes and the wallpapers. Settings are read as the pages show them and handed back as
//! operations; `glaze-ctl` writes them, checks them once more and keeps the undo.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result, bail, ensure};
use glaze_agent::{Answer, Call, Picture, SoFar, Then};
use glaze_app::picture::{self, Format};
use glaze_theme::Fit;
use glaze_ui::Image;
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::app::App;
use crate::builder::{self, make};
use glaze_theme::media::size_label;
use crate::describe;
use crate::docs::{DocId, Op};
use crate::editing::{online, wallpapers, workshop};
use crate::library::{self, NewWallpaper, Origin, Wallpaper};
use crate::panel::{controls, themes};
use crate::request::{self, Knob, Takes};
use crate::settings::Setting;

pub fn answer(call: &Call, so_far: SoFar) -> Result<Answer> {
    glaze_desktop::enable_dpi_awareness();
    let mut ui = glaze_ui::Ui::new()?;
    let mut app = App::new(&ui.text, 1.0, (1280, 800));
    app.rescan();
    let app = &mut app;
    match call.tool.as_str() {
        "desktop_picture" => desktop(app, &mut ui, &call.read()?),
        "settings_find" => {
            let Find { words, limit } = call.read()?;
            Ok(find(app, words.as_deref().unwrap_or_default(), limit.unwrap_or(20)).into())
        }
        "settings_change" => change(app, &call.read::<Changes>()?.changes),
        "themes" => Ok(themes(app)),
        "theme_use" => theme(app, &call.read()?),
        "wallpapers" => {
            workshop::look_now(app);
            let Find { words, limit } = call.read()?;
            Ok(list(app, words.as_deref().unwrap_or_default(), limit.unwrap_or(60)).into())
        }
        "wallpaper_show" => {
            workshop::look_now(app);
            show(app, &call.read()?)
        }
        "wallpaper_use" => {
            workshop::look_now(app);
            put(app, &call.read()?)
        }
        "wallpaper_add" => add(app, &call.read()?),
        "wallpapers_online" => {
            let page = online::look(app, &call.read()?)?;
            let found: Vec<_> = page.items.iter().map(|item| json!({
                "id": item.id, "title": item.title, "by": item.author, "license": item.licence,
                "pixels": item.pixels, "page": item.page_url, "here": online::here(app, item).is_some(),
            })).collect();
            Ok(json!({"found": found, "more": page.more, "note": page.note}).into())
        }
        "wallpaper_get" => fetch(app, &call.read()?, so_far),
        "wallpaper_guide" => Ok(describe::guide(&builder::effects(Path::new(""))).into()),
        "wallpaper_make" => make(app, call.read()?, so_far),
        "wallpaper_remove" => remove(app, call.read()?),
        other => bail!("Studio has no tool {other}."),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Find {
    words: Option<String>,
    limit: Option<usize>,
}

// --- The desktop ----------------------------------------------------------------------------

/// How wide the picture of a desktop is, or how tall where that is more.
const DESKTOP: f32 = 1600.0;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Display {
    display: Option<String>,
}

/// The desktop as Glaze draws it, not a picture of the screen: that would have the person's
/// windows in it, and nothing of Glaze behind a maximized one.
fn desktop(app: &mut App, ui: &mut glaze_ui::Ui, Display { display }: &Display) -> Result<Answer> {
    if let Some(asked) = display {
        app.nav.display = display_named(app, asked)?;
    }
    let monitor = app.display().context("Windows names no display.")?;
    let device = monitor.device.clone();
    let (w, h) = (monitor.rect.width.max(1) as f32, monitor.rect.height.max(1) as f32);
    let wide = (w * 96.0 / monitor.dpi.max(1) as f32) as u32;
    let scale = (DESKTOP / w.max(h)).min(1.0);
    let frame = glaze_ui::Rect::new(0.0, 0.0, (w * scale).round(), (h * scale).round());
    // What is drawn is the main display's wallpaper, so this one's own takes its place.
    let wallpaper = wallpapers::on_display(app, app.nav.display).filter(|_| app.wallpaper_enabled());
    for (i, item) in app.library.items.iter_mut().enumerate() {
        item.active = Some(i) == wallpaper;
    }
    let (p, ty) = (crate::panel::palette_for(app), app.theme.ty.clone());
    let mut widgets = Vec::new();
    let list = {
        let mut b = crate::ui::builder(&mut ui.text, &p, &ty, 1.0, &app.input);
        crate::panel::workbench::desktop(app, &mut b, frame, 0.0, wide, |_, instance, name, _| {
            widgets.push(json!({"id": instance.instance, "name": name}));
        });
        b.list
    };
    let image = glaze_ui::render(ui, &list, frame.width() as u32, frame.height() as u32)?;
    let jpeg = picture::encode_copy(&image, Format::Jpeg, 0.82, None)?;
    let value = json!({
        "display": glaze_agent::display_name(&device),
        "pixels": [w as u32, h as u32],
        "wallpaper": wallpaper.map(|i| &app.library.items[i].name),
        "widgets": widgets,
    });
    Ok(Answer { value, pictures: vec![Picture::jpeg(&jpeg)], then: Vec::new() })
}

/// The display an agent names, as `glaze` or as Studio does.
fn display_named(app: &App, asked: &str) -> Result<usize> {
    let found = controls::display_order(app).into_iter().find(|&d| {
        let m = &app.monitors[d];
        glaze_agent::is_display(&m.device, m.primary, asked) || controls::display_name(app, d).eq_ignore_ascii_case(asked.trim())
    });
    found.with_context(|| format!("There is no display {asked:?}. See `glaze`."))
}

// --- Settings -------------------------------------------------------------------------------

/// What agents may change here. Wallpapers have tools of their own.
fn knobs(app: &App) -> Vec<Knob> {
    let writes = |doc| matches!(doc, DocId::Config | DocId::Bars | DocId::Widgets | DocId::Integrations);
    request::knobs(app).into_iter().filter(|k| k.id != "wallpaper" && writes(k.doc)).collect()
}

/// Lowercase words, without those that say nothing and a plural's s.
fn words_of(text: &str) -> Vec<String> {
    let lower = text.to_lowercase();
    let all = lower.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty());
    let (small, told): (Vec<_>, Vec<_>) = all.partition(|w| matches!(*w, "the" | "a" | "of" | "to" | "and" | "in" | "on" | "is" | "for" | "my"));
    let told = if told.is_empty() { small } else { told };
    told.into_iter().map(|w| w.strip_suffix('s').filter(|rest| rest.len() > 2).unwrap_or(w).to_owned()).collect()
}

fn find(app: &App, words: &str, limit: usize) -> Value {
    let words = words_of(words);
    let knobs = knobs(app);
    let place = |k: &Knob| k.name.rsplit_once(" › ").map_or_else(|| k.name.clone(), |(place, _)| place.to_owned());
    let mut value = if words.is_empty() {
        let mut places = BTreeMap::<String, usize>::new();
        for knob in &knobs {
            *places.entry(place(knob)).or_default() += 1;
        }
        let places: Vec<_> = places.into_iter().map(|(place, n)| json!({"place": place, "settings": n})).collect();
        json!({"places": places, "note": "Give words to find settings, or a place's name to see all of it."})
    } else {
        // How many of the words a setting has, then how well: in its name, where it is, the rest.
        let mut hits: Vec<_> = knobs.iter().filter_map(|knob| {
            let (place, setting) = (place(knob).to_lowercase(), Setting::get(knob.id));
            let label = knob.name.rsplit(" › ").next().unwrap_or_default().to_lowercase();
            let rest = format!("{} {} {} {}", knob.id, knob.takes.describe(), setting.map_or("", |s| s.hint), setting.map_or("", |s| s.keywords)).to_lowercase();
            let score = |word: &String| if label.contains(word) { 4 } else if place.contains(word) { 2 } else { u32::from(rest.contains(word)) };
            let scores: Vec<_> = words.iter().map(score).filter(|s| *s > 0).collect();
            (!scores.is_empty()).then(|| (scores.len(), scores.iter().sum::<u32>(), knob))
        }).collect();
        hits.sort_by_key(|(matched, score, _)| std::cmp::Reverse((*matched, *score)));
        let best = hits.first().map_or(0, |h| h.0);
        hits.retain(|h| h.0 == best);
        let rows: Vec<_> = hits.iter().take(limit).map(|(_, _, knob)| row(knob)).collect();
        let mut value = json!({"settings": rows, "found": hits.len()});
        if best < words.len() {
            value["note"] = json!(if best == 0 { "Nothing is called that. Try other words, or none to see where settings are." } else { "None has all of these words; these have some." });
        }
        value
    };
    if app.docs.split_bars() {
        value["bars"] = json!("Each display has bars of its own, so their settings are not listed here. They are in config_read's bars, under /overrides.");
    }
    value
}

fn row(knob: &Knob) -> Value {
    let mut row = json!({"id": knob.id, "name": knob.name, "now": knob.takes.say(&knob.now), "values": knob.takes.describe()});
    if let Some(hint) = Setting::get(knob.id).map(|s| s.hint).filter(|hint| !hint.is_empty()) {
        row["about"] = json!(hint);
    }
    row
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Changes {
    changes: Vec<Change>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Change {
    /// `settings_find` calls it `id`.
    #[serde(alias = "id")]
    setting: String,
    value: Value,
}

fn change(app: &App, changes: &[Change]) -> Result<Answer> {
    let knobs = knobs(app);
    let (mut ops, mut tried, mut done, mut left, mut same) = (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for Change { setting, value } in changes {
        let text = value.as_str().map_or_else(|| value.to_string(), str::to_owned);
        let made = (|| -> Result<Option<(Vec<Op>, Value)>, String> {
            let knob = knobs.iter().find(|k| k.id == setting.trim()).ok_or("There is no such setting. Find its id with settings_find.")?;
            let value = read(&knob.takes, &text).ok_or_else(|| match &knob.takes {
                Takes::One(_) => format!("Takes one of {}, not {text:?}.", knob.takes.describe()),
                takes => format!("Takes {}, not {text:?}.", takes.describe().as_str().unwrap_or_default()),
            })?;
            if value == knob.now {
                return Ok(None);
            }
            let edits = request::edits(app, knob, &value);
            if !request::holds(app, &mut tried, &edits) {
                return Err("Glaze does not take this together with the other settings.".into());
            }
            Ok(Some((edits, json!({"setting": knob.id, "name": knob.name, "before": knob.takes.say(&knob.now), "after": knob.takes.say(&value)}))))
        })();
        match made {
            Ok(Some((edits, row))) => {
                ops.extend(edits);
                done.push(row);
            }
            Ok(None) => same.push(setting),
            Err(why) => left.push(json!({"setting": setting, "why": why})),
        }
    }
    ensure!(!done.is_empty() || left.is_empty(), "Nothing was changed. {}", Value::Array(left));
    let mut answer = Answer::from(json!({"changed": done}));
    for (key, list) in [("left_out", json!(left)), ("was_so_already", json!(same))] {
        if list != json!([]) {
            answer.value[key] = list;
        }
    }
    // A bar that is off takes settings and shows none of them.
    for (bar, name) in [("dock", "dock"), ("top", "top bar")] {
        let (own, on) = (format!("{bar}_"), format!("{bar}_enabled"));
        let about = |row: &Value, id: &str| text(&row["setting"]).starts_with(id);
        let off = knobs.iter().any(|k| k.id == on && k.takes.say(&k.now) == "Off");
        if off && done.iter().any(|row| about(row, &own)) && !done.iter().any(|row| about(row, &on)) {
            answer.value["note"] = json!(format!("The {name} is off, so this does not show. {on} switches it on."));
        }
    }
    let summary = match done.as_slice() {
        [one] => format!("{}: {} → {}", text(&one["name"]), text(&one["before"]), text(&one["after"])),
        more => format!("Changed {} settings", more.len()),
    };
    answer.then.extend(settings(app, summary, ops));
    Ok(answer)
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

/// The value, where a number out of range is none: an agent should hear of it.
fn read(takes: &Takes, text: &str) -> Option<Value> {
    if let Takes::Number { min, max, factor, .. } = takes {
        let number: f64 = text.trim().trim_end_matches(|c: char| !c.is_ascii_digit()).parse().ok()?;
        let near = (max - min) * 1e-6;
        if !(min - near..=max + near).contains(&(number / factor)) {
            return None;
        }
    }
    takes.read(text)
}

/// These edits, and what follows from them, for `glaze-ctl` to write. `None` for no edits.
fn settings(app: &App, summary: String, mut ops: Vec<Op>) -> Option<Then> {
    ops.extend(crate::look::projection_after(&app.docs, &ops));
    let ops: Vec<Value> = ops.into_iter().filter_map(|Op { doc, path, value }| {
        let name = doc.filename().trim_end_matches(".json");
        match value {
            Some(value) => Some(json!({"op": "set", "doc": name, "path": path, "value": value})),
            None => app.get(doc, &path).is_some().then(|| json!({"op": "remove", "doc": name, "path": path})),
        }
    }).collect();
    (!ops.is_empty()).then_some(Then::Settings { summary, ops })
}

// --- Themes ---------------------------------------------------------------------------------

fn themes(app: &App) -> Answer {
    let all: Vec<_> = themes::all(app).iter().map(|theme| themes::about(app, theme)).collect();
    json!({"themes": all, "on": themes::current(app)}).into()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct UseTheme {
    theme: String,
    #[serde(default)]
    keep_wallpaper: bool,
}

fn theme(app: &App, UseTheme { theme, keep_wallpaper }: &UseTheme) -> Result<Answer> {
    let found = themes::find(app, theme).with_context(|| format!("There is no theme {theme:?}. See `themes`."))?;
    let mut answer = Answer::from(json!({"using": themes::about(app, &found)}));
    answer.then.extend(settings(app, format!("Use {}", found.name), themes::ops(app, &found, !keep_wallpaper)));
    Ok(answer)
}

// --- Wallpapers -----------------------------------------------------------------------------

/// The wallpaper an agent names: by id, else by name.
fn named(app: &App, asked: &str) -> Result<usize> {
    let (asked, all) = (asked.trim(), &app.library.items);
    if let Some(i) = all.iter().position(|w| w.apply_as.eq_ignore_ascii_case(asked)) {
        return Ok(i);
    }
    let same: Vec<_> = (0..all.len()).filter(|&i| all[i].name.to_lowercase() == asked.to_lowercase()).collect();
    match same.as_slice() {
        [one] => Ok(*one),
        [] => bail!("There is no wallpaper {asked:?}. See `wallpapers`."),
        more => bail!("{} wallpapers are called {asked:?}: use the id. {}", more.len(), json!(more.iter().map(|&i| &all[i].apply_as).collect::<Vec<_>>())),
    }
}

/// Where a wallpaper is on now, by display.
fn shown(app: &App, i: usize) -> Vec<&str> {
    let on = if app.wallpaper_enabled() { wallpapers::displays_of(app, i) } else { Vec::new() };
    on.into_iter().map(|d| glaze_agent::display_name(&app.monitors[d].device)).collect()
}

fn about(app: &App, i: usize) -> Value {
    let w = &app.library.items[i];
    let mut about = json!({"id": w.apply_as, "name": w.name, "kind": w.detail(), "category": w.category()});
    if let Some(author) = w.credit.as_ref().and_then(|c| c.author.as_ref()) {
        about["by"] = json!(author);
    }
    if wallpapers::is_favourite(app, w) {
        about["favorite"] = json!(true);
    }
    let on = shown(app, i);
    if !on.is_empty() {
        about["on"] = json!(on);
    }
    if let Some(error) = &w.error {
        about["error"] = json!(error);
    }
    about
}

fn list(app: &App, words: &str, limit: usize) -> Value {
    let words: Vec<_> = words.split_whitespace().map(str::to_lowercase).collect();
    let found: Vec<_> = (0..app.library.items.len())
        .filter(|&i| {
            let hay = app.library.items[i].haystack();
            words.iter().all(|word| hay.contains(word))
        })
        .collect();
    let mut value = json!({"wallpapers": found.iter().take(limit).map(|&i| about(app, i)).collect::<Vec<_>>(), "found": found.len()});
    if !app.wallpaper_enabled() {
        value["note"] = json!("The live wallpaper is switched off; wallpaper_use switches it on.");
    }
    value
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Which {
    wallpaper: String,
}

/// The longest side of a picture an agent gets.
const SIDE: u32 = 1024;

fn show(app: &App, Which { wallpaper }: &Which) -> Result<Answer> {
    let i = named(app, wallpaper)?;
    let w = &app.library.items[i];
    let mut value = about(app, i);
    value["folder"] = json!(w.dir);
    if let Some(credit) = &w.credit {
        value["license"] = json!(credit.license);
        value["source"] = json!(credit.source);
    }
    if w.workshop {
        let about = workshop::about(app, &w.dir);
        value["page"] = json!(about.page);
        value["not_shown"] = json!(about.missing);
        value["settings"] = workshop::told(&w.dir);
    }
    if w.origin == Origin::Workshop {
        value["note"] = json!("It is in the person's Wallpaper Engine library. wallpaper_use makes it a wallpaper of Glaze; then it has its settings here.");
    } else {
        value["made_of"] = made_of(w)?;
    }
    Ok(Answer { value, pictures: still(w).into_iter().collect(), then: Vec::new() })
}

fn made_of(w: &Wallpaper) -> Result<Value> {
    let theme: Value = serde_json::from_str(&std::fs::read_to_string(w.dir.join("theme.json"))?)?;
    if theme["wallpaper"]["kind"] == "stack" {
        return Ok(describe::current(&theme, &w.dir));
    }
    let mut made = theme["wallpaper"].clone();
    if made["kind"] == "shader" {
        let code = made["source"].as_str().and_then(|source| std::fs::read_to_string(w.dir.join(source)).ok());
        made["shader"] = json!(code.filter(|code| code.len() < 20_000));
    }
    Ok(made)
}

/// The picture on its card. A video has Windows' own still of it.
fn still(w: &Wallpaper) -> Option<Picture> {
    let image = match (&w.preview, &w.video) {
        (Some(path), _) => picture::open(path).ok()?.image,
        (None, Some(video)) => picture::thumbnail(video, 512)?,
        (None, None) => return None,
    };
    let side = image.width.max(image.height);
    let image: Image = if side > SIDE { picture::cover(&image, image.width * SIDE / side, image.height * SIDE / side) } else { image };
    picture::encode_copy(&image, Format::Jpeg, 0.82, None).ok().map(|jpeg| Picture::jpeg(&jpeg))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Put {
    wallpaper: String,
    display: Option<String>,
    settings: Option<Map<String, Value>>,
}

fn put(app: &mut App, Put { wallpaper, display, settings }: &Put) -> Result<Answer> {
    let mut i = named(app, wallpaper)?;
    let w = &app.library.items[i];
    ensure!(settings.is_none() || w.workshop, "Only wallpapers from Wallpaper Engine have `settings` here.");
    if w.origin == Origin::Workshop && w.error.is_none() {
        let dir = w.dir.clone();
        i = workshop::bring_in_now(app, &dir)?;
    }
    if let Some(settings) = settings {
        workshop::set_now(app, &app.library.items[i].dir, settings)?;
    }
    if let Some(asked) = display {
        app.nav.wallpaper_display = Some(display_named(app, asked)?);
    }
    let mut answer = Answer::from(json!({}));
    use_it(app, i, &mut answer)?;
    Ok(answer)
}

/// Puts a wallpaper where `nav` says, and says so.
fn use_it(app: &App, i: usize, answer: &mut Answer) -> Result<()> {
    let w = &app.library.items[i];
    if let Some(error) = &w.error {
        bail!("{} can't load: {error}", w.name);
    }
    let mut ops = wallpapers::placing(app, &w.apply_as);
    if !app.wallpaper_enabled() {
        ops.push(Op { doc: DocId::Config, path: "/wallpaper_enabled".into(), value: Some(json!(true)) });
    }
    answer.value["using"] = json!(w.name);
    if w.workshop {
        answer.value["not_shown"] = json!(workshop::about(app, &w.dir).missing);
    }
    if w.missing > 0 {
        answer.value["getting"] = json!(format!("Glaze gets its files now ({}). Until they are here, the desktop shows its small picture.", size_label(w.missing)));
    }
    if w.brings_look {
        answer.value["note"] = json!("It brings a look of its own for the windows, widgets or bars.");
    }
    if app.get(DocId::Config, "/paused").is_some_and(|paused| *paused == json!(true)) {
        answer.value["paused"] = json!("The wallpaper is paused, so it stands still.");
    }
    answer.then.extend(settings(app, format!("Use {}", w.name), ops));
    Ok(())
}

/// The library again, with what was just made: its place in it.
fn rescan(app: &mut App, dir: &Path) -> Result<usize> {
    app.rescan();
    app.library.by_dir(dir).context("The new wallpaper is not in the library.")
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Add {
    source: String,
    name: Option<String>,
    r#use: Option<bool>,
}

fn add(app: &mut App, Add { source, name, r#use }: &Add) -> Result<Answer> {
    let source = source.trim();
    ensure!(!source.to_lowercase().starts_with("http://"), "Web pages need an https:// address.");
    ensure!(source.contains("://") || Path::new(source).is_absolute(), "`source` is a full path or an https:// address.");
    if glaze_workshop::at(Path::new(source)).is_some() {
        let i = workshop::bring_in_now(app, Path::new(source))?;
        let mut answer = Answer::from(json!({"added": about(app, i)}));
        if r#use.unwrap_or(true) {
            use_it(app, i, &mut answer)?;
        }
        return Ok(answer);
    }
    let (kind, _) = library::resolve(source)?;
    ensure!(kind != library::Kind::App, "Programs become wallpapers only by the person's own hand, in Studio.");
    let name = name.as_deref().map(str::trim).filter(|n| !n.is_empty()).map_or_else(|| library::suggested_name(source), str::to_owned);
    let root = glaze_config::user_themes_dir()?;
    let dir = library::create_in(&root, &NewWallpaper { source: source.into(), name, fit: Fit::Cover, args: String::new() })?;
    if matches!(kind, library::Kind::Image | library::Kind::Shader)
        && let Err(error) = library::bring_in(&dir)
    {
        // Made a moment ago: only our own files are in it.
        let _ = std::fs::remove_dir_all(&dir);
        return Err(error);
    }
    let i = rescan(app, &dir)?;
    let mut answer = Answer::from(json!({"added": about(app, i)}));
    if !matches!(kind, library::Kind::Image | library::Kind::Shader | library::Kind::Web) {
        answer.value["stays_at"] = json!(source);
    }
    if r#use.unwrap_or(true) {
        use_it(app, i, &mut answer)?;
    }
    Ok(answer)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Fetch {
    id: String,
    #[serde(default)]
    words: String,
    site: Option<String>,
    page: Option<u32>,
    r#use: Option<bool>,
}

/// Asks the site again rather than taking an address from the agent: only what a site offers
/// itself is ever downloaded.
fn fetch(app: &mut App, Fetch { id, words, site, page, r#use }: &Fetch, so_far: SoFar) -> Result<Answer> {
    let found = online::look(app, &online::Look { words: words.clone(), site: site.clone(), page: *page })?;
    let item = found.items.iter().find(|item| item.id == *id)
        .context("The site no longer shows it for these words. Look with wallpapers_online again.")?;
    let i = match online::here(app, item) {
        Some(i) => i,
        None => {
            let dir = item.install(&glaze_config::user_themes_dir()?, &Default::default(), |got, of| so_far(json!({"bytes": got, "of": of})))?;
            rescan(app, &dir)?
        }
    };
    let mut answer = Answer::from(json!({"added": about(app, i)}));
    if r#use.unwrap_or(true) {
        use_it(app, i, &mut answer)?;
    }
    Ok(answer)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Make {
    name: String,
    from: Option<String>,
    #[serde(default)]
    replace: bool,
    background: Option<Value>,
    layers: Option<Vec<Map<String, Value>>>,
    #[serde(default)]
    r#use: bool,
}

fn make(app: &mut App, input: Make, so_far: SoFar) -> Result<Answer> {
    let from = input.from.as_deref().map(|asked| named(app, asked)).transpose()?;
    ensure!(from.is_some() || (input.background.is_some() && !input.replace), "Give a `background`, or a wallpaper to start `from`.");
    let made = wallpaper(&input)?;
    if let Some(w) = from.map(|i| app.library.items[i].clone()).filter(|w| w.missing > 0) {
        so_far(json!({"note": format!("Getting the files of {} ({}).", w.name, size_label(w.missing))}));
        glaze_theme::media::get(&w.dir, || true).with_context(|| format!("Getting the files of {}", w.name))?;
        app.rescan();
    }
    so_far(json!({"note": "The engine is drawing it."}));
    let made = make::make(app, from, &made, input.layers.is_some(), input.replace)?;
    let i = rescan(app, &made.dir)?;
    let mut answer = Answer {
        value: json!({"made": about(app, i), "runs": made.cost}),
        pictures: vec![Picture::jpeg(&made.picture)],
        then: Vec::new(),
    };
    if !made.problems.is_empty() {
        answer.value["problems"] = json!(made.problems);
    }
    if let Some(copy) = made.before {
        answer.then.push(Then::Recycle { summary: format!("Changed {}", input.name.trim()), paths: vec![copy], ask: None, over: Some(made.dir) });
    }
    if input.r#use {
        use_it(app, i, &mut answer)?;
    }
    Ok(answer)
}

/// What the tool takes, in the shape the assistant answers in.
fn wallpaper(input: &Make) -> Result<describe::Wallpaper> {
    let layers = input.layers.iter().flatten().map(|layer| {
        let mut layer = layer.clone();
        if let Some(settings) = layer.remove("settings") {
            let settings = settings.as_object().context("A layer's `settings` is an object.")?;
            let text = |value: &Value| value.as_str().map_or_else(|| value.to_string(), str::to_owned);
            layer.insert("settings".into(), settings.iter().map(|(id, value)| json!({"id": id, "value": text(value)})).collect());
        }
        Ok(layer)
    });
    let layers: Vec<_> = layers.collect::<Result<_>>()?;
    let background = input.background.clone().unwrap_or_else(|| json!({"kind": "keep"}));
    ensure!(input.from.is_some() || background["kind"] != "keep", "There is no background to keep without `from`.");
    Ok(serde_json::from_value(json!({"name": input.name, "background": background, "layers": layers}))?)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Remove {
    wallpaper: String,
    why: Option<String>,
}

fn remove(app: &App, Remove { wallpaper, why }: Remove) -> Result<Answer> {
    let i = named(app, &wallpaper)?;
    let w = &app.library.items[i];
    ensure!(w.origin != Origin::Workshop, "{} is in the Wallpaper Engine library; it is removed there.", w.name);
    ensure!(w.editable(), "{} came with Glaze, so it stays.", w.name);
    ensure!(!wallpapers::in_use(app, i), "{} is on the desktop. Use another one first.", w.name);
    let mut answer = Answer::from(json!({"wallpaper": w.name}));
    answer.then.push(Then::Recycle { summary: format!("Removed {}", w.name), paths: vec![w.dir.clone()], ask: Some(why.unwrap_or_default()), over: None });
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app() -> App {
        crate::goldens::window_app(true, &glaze_ui::Ui::new().unwrap(), (1280, 800))
    }

    fn ops(answer: &Answer) -> Vec<(String, Value)> {
        let Some(Then::Settings { ops, .. }) = answer.then.first() else { return Vec::new() };
        ops.iter().map(|op| (format!("{}{}", text(&op["doc"]), text(&op["path"])), op["value"].clone())).collect()
    }

    #[test]
    fn settings_are_found_by_what_they_are_about() {
        let app = app();
        let first = |words: &str| find(&app, words, 5)["settings"][0]["id"].clone();
        assert_eq!(first("size of the dock"), json!("dock_size"));
        assert_eq!(first("clock seconds"), json!("top_clock_seconds"));
        assert_eq!(first("accents"), json!("accent"));
        assert_eq!(find(&app, "zebra", 5)["found"], json!(0));
        assert!(find(&app, "", 5)["places"].as_array().unwrap().len() > 10);
        assert_eq!(find(&app, "assistant provider key", 50)["settings"].as_array().unwrap().iter()
            .filter(|s| text(&s["name"]).contains("Assistant") || text(&s["name"]).contains("Privacy")).count(), 0);
    }

    #[test]
    fn settings_change_as_asked_or_not_at_all() {
        let app = app();
        let give = |changes: Value| change(&app, &serde_json::from_value::<Vec<Change>>(changes).unwrap());
        let answer = give(json!([
            {"setting": "dock_size", "value": 40}, {"setting": "top_clock_seconds", "value": true},
            {"setting": "text_size", "value": "125%"}, {"setting": "style", "value": "Mono"},
            {"setting": "dock_size", "value": 4000}, {"setting": "no_such", "value": "x"},
        ])).unwrap();
        assert_eq!(answer.value["changed"].as_array().unwrap().len(), 4);
        assert_eq!(answer.value["left_out"].as_array().unwrap().len(), 2);
        let ops = ops(&answer);
        assert!(ops.contains(&("bars/dock/size".into(), json!(40))) && ops.contains(&("config/look/text/size".into(), json!(1.25))));
        assert!(ops.contains(&("bars/look/style".into(), json!("solid"))) || ops.iter().any(|(path, _)| path == "bars/look/style"), "the shell's files follow the look: {ops:?}");
        // Both bars are on in this one.
        assert_eq!(answer.value["note"], Value::Null);
        let refused = give(json!([{"setting": "dock_size", "value": "huge"}])).unwrap_err().to_string();
        assert!(refused.contains("Takes"), "{refused}");
    }

    #[test]
    fn a_theme_is_used_by_name_with_or_without_its_wallpaper() {
        let app = app();
        let give = |asked: Value| theme(&app, &serde_json::from_value(asked).unwrap());
        let whole = ops(&give(json!({"theme": "Nord"})).unwrap());
        assert!(whole.iter().any(|(path, _)| path == "config/theme"));
        let kept = ops(&give(json!({"theme": "nord", "keep_wallpaper": true})).unwrap());
        assert!(kept.iter().any(|(path, look)| path == "config/look" && look["accent"] == json!("#88c0d0")));
        assert!(kept.iter().any(|(path, _)| path == "bars/look/style") && !kept.iter().any(|(path, _)| path == "config/theme"));
        assert!(give(json!({"theme": "Nordic"})).is_err());
        assert!(themes(&app).value["themes"].as_array().unwrap().len() >= 30);
    }

    #[test]
    fn a_bar_that_is_off_is_said_to_be() {
        let mut app = app();
        app.docs.edit("off", &[Op { doc: DocId::Bars, path: "/dock/enabled".into(), value: Some(json!(false)) }]).unwrap();
        let give = |changes: Value| change(&app, &serde_json::from_value::<Vec<Change>>(changes).unwrap()).unwrap().value;
        assert!(text(&give(json!([{"setting": "dock_size", "value": 40}]))["note"]).contains("dock_enabled"));
        assert_eq!(give(json!([{"setting": "dock_size", "value": 40}, {"setting": "dock_enabled", "value": "On"}]))["note"], Value::Null);
        assert_eq!(give(json!([{"setting": "top_clock_seconds", "value": true}]))["note"], Value::Null);
    }

    #[test]
    fn a_picture_of_the_desktop_has_what_is_on_that_display() {
        let mut ui = glaze_ui::Ui::new().unwrap();
        let mut app = app();
        let mut see = |display: Option<&str>| desktop(&mut app, &mut ui, &Display { display: display.map(str::to_owned) });
        let main = see(None).unwrap();
        assert_eq!((main.value["display"].clone(), main.value["widgets"].as_array().unwrap().len()), (json!("DISPLAY1"), 6));
        assert_eq!((text(&main.value["wallpaper"]), main.pictures.len()), ("Rainy Hong Kong", 1));
        let other = see(Some("2")).unwrap();
        assert_eq!((other.value["display"].clone(), other.value["widgets"].clone()), (json!("DISPLAY2"), json!([])));
        assert!(see(Some("5")).is_err());
    }

    #[test]
    fn a_wallpaper_goes_on_one_display_or_all() {
        let mut app = app();
        let give = |app: &mut App, display: Option<&str>| put(app, &Put { wallpaper: "snowfall".into(), display: display.map(str::to_owned), settings: None });
        let all = give(&mut app, None).unwrap();
        assert_eq!(ops(&all)[0].0, "config/theme");
        let one = give(&mut app, Some("2")).unwrap();
        assert_eq!(ops(&one)[1].1, json!({"\\\\.\\DISPLAY2": ops(&all)[0].1}));
        assert!(give(&mut app, Some("7")).is_err());
        assert!(remove(&app, Remove { wallpaper: "Snowfall".into(), why: None }).is_err_and(|e| e.to_string().contains("came with Glaze")));
    }

    #[test]
    fn what_an_agent_makes_is_checked_before_it_is_drawn() {
        let effects = builder::effects(Path::new(""));
        let check = |input: Value| wallpaper(&serde_json::from_value(input).unwrap()).and_then(|made| made.refuse(&effects, &[]));
        check(describe::guide(&effects)["example"].clone()).unwrap();
        let with = |background: Value, layers: Value| check(json!({"name": "x", "background": background, "layers": layers})).unwrap_err().to_string();
        let gray = json!({"kind": "color", "colors": ["#333333"]});
        assert!(with(gray.clone(), json!([{"effect": "confetti"}])).contains("no effect"));
        assert!(with(gray.clone(), json!([{"effect": "rain", "settings": {"wetness": 1}}])).contains("no setting"));
        assert!(with(gray, json!([{"layer": "Rain"}])).contains("no layer"));
        assert!(with(json!({"kind": "shader", "shader": "fn wallpaper(frag: vec2f) -> vec4f { return 1; }"}), json!([])).contains("does not compile"));
        assert!(with(json!({"kind": "keep"}), json!([])).contains("without `from`"));
    }
}
