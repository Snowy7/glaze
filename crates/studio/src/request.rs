//! A request in the search box: "make the dock smaller and hide the seconds". The assistant gets
//! the settings Studio has, each with the values it takes, and picks from them. Every pick is
//! checked against that list and by the program that reads the file. They land as one step that
//! Undo takes back, and the page shows what changed.

use anyhow::Result;
use glaze_assist::Ask;
use glaze_bars::presets::Preset;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::actions::{Action, FieldId, Section};
use crate::app::App;
use crate::describe::{self, Target};
use crate::docs::{DocId, Op};
use crate::panel::{Command, Page, controls, editors};
use crate::settings::{Kind, Place, SETTINGS, Setting};
use crate::ui::{B, Col};

/// Something a request may change.
pub struct Knob {
    pub id: &'static str,
    pub name: String,
    pub doc: DocId,
    path: &'static str,
    pub takes: Takes,
    pub now: Value,
}

/// The values a knob takes. The assistant reads and writes them as the page shows them.
pub enum Takes {
    One(Vec<(Value, String)>),
    Number { min: f64, max: f64, step: f64, unit: &'static str, factor: f64 },
    /// What to write, in words.
    Text(&'static str),
}

impl Takes {
    fn switch() -> Self {
        Self::One(vec![(json!(true), "On".into()), (json!(false), "Off".into())])
    }

    pub fn describe(&self) -> Value {
        match self {
            Self::One(options) => options.iter().map(|(_, label)| label.as_str()).collect(),
            Self::Number { min, max, unit, factor, .. } => {
                json!(format!("{} to {}", controls::unit(min * factor, unit), controls::unit(max * factor, unit)))
            }
            Self::Text(what) => json!(what),
        }
    }

    pub fn say(&self, value: &Value) -> String {
        match self {
            Self::One(options) => options.iter().find(|(v, _)| v == value).map(|(_, label)| label.clone()),
            Self::Number { unit, factor, .. } => value.as_f64().map(|v| controls::unit(v * factor, unit)),
            Self::Text(_) => None,
        }
        .unwrap_or_else(|| match value {
            Value::Null => "Default".into(),
            Value::String(text) => text.clone(),
            other => other.to_string(),
        })
    }

    fn first(&self) -> Value {
        match self {
            Self::One(options) => options.first().map_or(Value::Null, |(value, _)| value.clone()),
            _ => Value::Null,
        }
    }

    /// The value `text` names, if it is one of these.
    pub fn read(&self, text: &str) -> Option<Value> {
        let text = text.trim();
        match self {
            Self::One(options) => options
                .iter()
                .find(|(value, label)| label.eq_ignore_ascii_case(text) || value.as_str() == Some(text) || value.to_string() == text)
                .map(|(value, _)| value.clone()),
            Self::Number { min, max, step, factor, .. } => {
                let number = text.trim_end_matches(|c: char| !c.is_ascii_digit());
                let value: f64 = number.parse::<f64>().ok().filter(|v| v.is_finite())?;
                Some(crate::app::number(((value / factor).clamp(*min, *max) / step).round() * step))
            }
            Self::Text(what) if what.contains('#') => {
                let text = text.to_ascii_lowercase();
                let named = what.split(|c: char| !c.is_ascii_alphabetic()).any(|word| word == text);
                (named || glaze_config::Color::parse(&text).is_some()).then(|| json!(text))
            }
            Self::Text(_) => (!text.is_empty() && text.chars().count() <= 64).then(|| json!(text)),
        }
    }
}

/// Everything a request may change. Not here: who answers, what is reported, and what can crash
/// other programs or changes how the PC signs in. Those are for the person's own hand.
pub fn knobs(app: &App) -> Vec<Knob> {
    // With bars of their own on each display, a change here would reach only some of them.
    let split = app.docs.split_bars();
    let settings = SETTINGS.iter().filter_map(|s| {
        let private = matches!(s.place, Place::Settings(Section::Assistant | Section::Privacy));
        if private || s.doc == DocId::Studio || matches!(s.id, "capture_folder" | "experimental_app_styler" | "without_explorer") {
            return None;
        }
        if split && matches!(s.place, Place::Bars(Some(_))) {
            return None;
        }
        let takes = match s.kind {
            Kind::Custom => return None,
            Kind::Switch { .. } => Takes::switch(),
            Kind::Choice { options, .. } | Kind::Select { options, .. } => Takes::One(
                options.iter().map(|(value, label)| (serde_json::from_str(value).expect("setting value"), (*label).to_owned())).collect(),
            ),
            Kind::Slider { min, max, step, unit, factor, .. } => Takes::Number { min, max, step, unit, factor },
            Kind::Text { placeholder } => Takes::Text(match s.id {
                "font" => "a font's name",
                _ => placeholder,
            }),
        };
        let group = s.more.map_or(String::new(), |group| format!("{group} › "));
        let name = format!("{} › {group}{}", s.place.crumb(), s.label);
        Some(Knob { id: s.id, name, doc: s.doc, path: s.path, takes, now: app.value(s) })
    });
    let labels = |choices: &[(&str, &str)]| {
        Takes::One(choices.iter().map(|(value, label)| (json!(value), (*label).to_owned())).collect())
    };
    let wallpapers = app.library.items.iter().filter(|w| w.error.is_none() && !w.hidden);
    // What pages draw in their own way, as tiles or in a menu.
    let drawn = [
        ("wallpaper", "Wallpaper", DocId::Config, "/theme", Takes::One(wallpapers.map(|w| (json!(w.apply_as), w.name.clone())).collect())),
        ("paused", "Wallpaper › Paused", DocId::Config, "/paused", Takes::switch()),
        ("rotate", "Wallpapers › Change by itself", DocId::Config, "/rotation/every", Takes::One(
            editors::wallpapers::EVERY.iter().map(|(minutes, label)| (json!(minutes), (*label).to_owned())).collect(),
        )),
        ("rotate_from", "Wallpapers › Change by itself, from", DocId::Config, "/rotation/from",
            labels(&[("favorites", "Favorites"), ("all", "All wallpapers")])),
        ("style", "Look › Style", DocId::Config, "/look/style",
            labels(&[("liquid", "Liquid"), ("oneui", "One UI"), ("solid", "Solid"), ("fluent", "Fluent"), ("mono", "Mono")])),
        ("accent", "Look › Accent", DocId::Config, "/look/accent", Takes::Text("#rrggbb, or auto for the wallpaper's")),
        ("tint", "Look › Glass tint", DocId::Config, "/look/material/tint", Takes::Text("#rrggbb, or auto for the wallpaper's")),
        ("widgets_opacity", "Widgets › Opacity of all widgets, or transparency", DocId::Widgets, "/appearance/opacity",
            Takes::Number { min: 0.0, max: 1.0, step: 0.01, unit: "%", factor: 100.0 }),
        ("widgets_blur", "Widgets › Blur behind all widgets", DocId::Widgets, "/appearance/blur",
            Takes::Number { min: 0.0, max: 32.0, step: 1.0, unit: "px", factor: 1.0 }),
        ("preset", "Bars › Preset for the top bar and dock", DocId::Bars, "/preset", labels(Preset::CHOICES)),
        ("top_autohide", "Bars › Top bar › Hide until pointed at", DocId::Bars, "/top/autohide", Takes::switch()),
        ("top_hide_maximized", "Bars › Top bar › Hide when a window is maximized", DocId::Bars, "/top/hide_when_maximized", Takes::switch()),
        ("dock_autohide", "Bars › Dock › Hide until pointed at", DocId::Bars, "/dock/autohide", Takes::switch()),
        ("dock_hide_maximized", "Bars › Dock › Hide when a window is maximized", DocId::Bars, "/dock/hide_when_maximized", Takes::switch()),
    ];
    let drawn = drawn.into_iter().filter(|(id, ..)| !(split && (*id == "preset" || id.starts_with("dock_")))).map(
        |(id, name, doc, path, takes)| {
            // Settings that are off are left out of the file.
            let unset = if id.starts_with("rotate") { takes.first() } else { Value::Null };
            let now = app.get(doc, path).cloned().unwrap_or(unset);
            Knob { id, name: name.into(), doc, path, takes, now }
        },
    );
    settings.chain(drawn).collect()
}

const REQUEST: &str = "You change the settings of Glaze, a desktop for Windows with a live wallpaper, a top bar, a dock, widgets and menus. `settings` lists everything you can change: its id, its name with where it is, its value now and the values it takes. Turn the person's request into changes to those settings.

- setting: an id from the list
- value: one of its values as written there, or a number in its range
- Change only what the request calls for. One setting is often enough.
- For a request without an amount, such as smaller or calmer, move from the value now by a step a person notices, about a quarter.
- note: empty, unless part of the request can't be done with these settings. Then say what, in one plain sentence of at most 15 words.";

#[derive(Debug, Clone, Deserialize)]
pub struct Answer {
    changes: Vec<Change>,
    note: String,
}

#[derive(Debug, Clone, Deserialize)]
struct Change {
    setting: String,
    value: String,
}

/// The question as it stands now, to ask on a worker thread.
pub fn ask(app: &App, words: &str) -> impl FnOnce() -> Result<Answer> + Send + 'static {
    let settings: Vec<_> = knobs(app)
        .iter()
        .map(|k| json!({"id": k.id, "name": k.name, "now": k.takes.say(&k.now), "values": k.takes.describe()}))
        .collect();
    let prompt = json!({"settings": settings, "request": words}).to_string();
    let change = describe::object(json!({"setting": {"type": "string"}, "value": {"type": "string"}}));
    let schema = describe::object(json!({"changes": {"type": "array", "items": change}, "note": {"type": "string"}}));
    move || glaze_assist::ask_json(&Ask::new(REQUEST, prompt), schema)
}

/// What a request changed, for as long as its words are in the search box.
#[derive(Debug)]
pub struct Changed {
    words: String,
    rows: Vec<Row>,
    note: String,
}

#[derive(Debug)]
struct Row {
    id: &'static str,
    before: String,
    after: String,
}

/// Makes the changes that hold up, as one step.
pub fn apply(app: &mut App, words: String, answer: Answer) -> Result<Option<Changed>, String> {
    let (mut ops, mut rows, mut tried) = (Vec::new(), Vec::<Row>::new(), Vec::new());
    let knobs = knobs(app);
    for change in answer.changes {
        let Some(knob) = knobs.iter().find(|k| k.id == change.setting.trim()) else { continue };
        let Some(value) = knob.takes.read(&change.value) else { continue };
        if value == knob.now || rows.iter().any(|row| row.id == knob.id) {
            continue;
        }
        let edits = edits(app, knob, &value);
        if holds(app, &mut tried, &edits) {
            rows.push(Row { id: knob.id, before: knob.takes.say(&knob.now), after: knob.takes.say(&value) });
            ops.extend(edits);
        }
    }
    let note = describe::short(&answer.note, 160);
    if ops.is_empty() {
        return Err(if note.is_empty() { "Nothing to change for that. Try naming the setting.".into() } else { note });
    }
    let before = app.docs.version;
    app.apply("Your request", ops);
    if app.docs.version == before {
        return Ok(None);
    }
    app.toast_undo(match rows.len() {
        1 => "Changed 1 setting".to_owned(),
        n => format!("Changed {n} settings"),
    });
    Ok(Some(Changed { words, rows, note }))
}

pub fn edits(app: &App, knob: &Knob, value: &Value) -> Vec<Op> {
    match (knob.id, value.as_str()) {
        ("wallpaper", Some(name)) => crate::editing::wallpapers::placing(app, name),
        ("preset", Some(id)) => crate::editing::bars::preset_ops(app, id),
        _ => {
            // For Windows' own look, null is a choice ("As is"). Elsewhere it is no choice at all.
            let keep = !value.is_null() || knob.path.starts_with("/look/windows/");
            vec![Op { doc: knob.doc, path: knob.path.into(), value: keep.then(|| value.clone()) }]
        }
    }
}

/// Whether the files are still valid with `edits` on top of what was `tried` before them.
pub fn holds(app: &App, tried: &mut Vec<(DocId, Value)>, edits: &[Op]) -> bool {
    let mut next = tried.clone();
    for op in edits {
        let at = next.iter().position(|(doc, _)| *doc == op.doc).unwrap_or_else(|| {
            next.push((op.doc, app.docs.doc(op.doc).raw.clone()));
            next.len() - 1
        });
        app.docs.apply_edit(&mut next[at].1, op);
    }
    let valid = next.iter().all(|(doc, raw)| doc.parse(&raw.to_string()).is_ok());
    if valid {
        *tried = next;
    }
    valid
}

/// Under the search box: the offer to ask, or what the last request changed. Whether something
/// was `found` decides if words that could be a setting's name are offered as a request too.
pub fn view(app: &App, b: &mut B, c: &mut Col, found: bool) {
    let Some(who) = describe::who(app) else { return };
    let words = app.text(&FieldId::Palette).trim();
    if words.is_empty() {
        return;
    }
    let state = &app.panel.as_ref().unwrap().describe;
    if let Some(changed) = state.changed.as_ref().filter(|changed| changed.words == words) {
        return changed_rows(app, b, c, changed);
    }
    let asking = state.asking(Target::Request);
    let error = state.error(Target::Request).filter(|_| state.words == words);
    if !asking && error.is_none() && found && words.split_whitespace().count() < 3 {
        return;
    }
    let (label, line, command) = if asking {
        ("Stop".into(), format!("{who} is working on it…"), describe::Command::Stop)
    } else {
        let label = if who == "Claude" { "Ask Claude to do this" } else { "Do this for me" };
        let line = error.map_or_else(|| describe::sends(app, who, Target::Request), str::to_owned);
        (if error.is_some() { "Ask again".into() } else { label.to_owned() }, line, describe::Command::Ask(Target::Request))
    };
    controls::group(b, c, "", |b, c| {
        let icon = glaze_ui::icons::Icon::Sparkles.into();
        controls::row(b, c, Some(icon), &label, "", &line, None, Action::Panel(Command::Describe(command)));
    });
}

fn changed_rows(app: &App, b: &mut B, c: &mut Col, changed: &Changed) {
    let knobs = knobs(app);
    controls::group(b, c, "Changed", |b, c| {
        for row in &changed.rows {
            if let Some(s) = Setting::get(row.id).filter(|s| editors::editable_here(s)) {
                editors::found_setting(app, b, c, s);
            } else if let Some(knob) = knobs.iter().find(|k| k.id == row.id) {
                let now = knob.takes.say(&knob.now);
                let value = if now == row.after { format!("{} → {now}", row.before) } else { now };
                controls::row(b, c, None, &knob.name, &value, "", None, Action::Panel(open(row.id)));
            }
        }
    });
    if !changed.note.is_empty() {
        controls::notice(b, c, &changed.note);
    }
}

/// Where a changed setting is.
fn open(id: &'static str) -> Command {
    if Setting::get(id).is_some() {
        return Command::OpenSetting(id);
    }
    Command::Open(match id {
        "wallpaper" | "rotate" | "rotate_from" => Page::Wallpapers,
        "style" | "accent" | "tint" => Page::Look,
        "preset" => Page::Bars,
        "widgets_opacity" | "widgets_blur" => Page::Widgets,
        "paused" => Page::Root,
        _ => Page::Dock,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(ui: &glaze_ui::Ui) -> App {
        let mut app = crate::goldens::window_app(true, ui, (1280, 800));
        app.set(&crate::actions::Edit::new(DocId::Config, "/assistant/provider", "Assistant"), json!("claude"));
        app.run(Action::Panel(Command::Open(Page::Search)));
        app
    }

    /// Types `words`, asks, and gets `answer`, without asking anyone.
    fn answer(app: &mut App, words: &str, answer: Value) {
        app.texts.insert(FieldId::Palette, words.into());
        describe::run(app, describe::Command::Ask(Target::Request));
        let id = app.panel.as_ref().unwrap().describe.asked();
        describe::answered(app, id, Ok(describe::Answer::Request(serde_json::from_value(answer).unwrap())));
    }

    /// With `GLAZE_STUDIO_LAYOUT_SHOTS`, to look at.
    fn shot(app: &mut App, ui: &mut glaze_ui::Ui, name: &str) {
        if let Some(out) = std::env::var_os("GLAZE_STUDIO_LAYOUT_SHOTS") {
            let image = crate::goldens::shot(app, ui);
            glaze_ui::golden::write(&image, &std::path::Path::new(&out).join(format!("{name}.png"))).unwrap();
        }
    }

    fn labels(app: &App, ui: &mut glaze_ui::Ui) -> Vec<String> {
        crate::view::build(app, ui).list.hits.iter().map(|hit| hit.label.to_string()).collect()
    }

    #[test]
    fn a_request_makes_the_changes_that_hold_up_as_one_step() {
        let mut ui = glaze_ui::Ui::new().unwrap();
        let mut app = app(&ui);
        let raw = |app: &App| (app.docs.doc(DocId::Config).raw.clone(), app.docs.doc(DocId::Bars).raw.clone());
        let before = raw(&app);
        let words = "a smaller dock, seconds, and an orange accent";
        answer(&mut app, words, json!({"note": "Widgets  can't be resized here.", "changes": [
            {"setting": "dock_size", "value": "20 px"},
            {"setting": "top_clock_seconds", "value": "on"},
            {"setting": "accent", "value": "#E08040"},
            {"setting": "text_size", "value": "125%"},
            {"setting": "dock_size", "value": "90"},
            {"setting": "top_button_rest_fill", "value": "reddish"},
            {"setting": "usage", "value": "On"},
            {"setting": "no_such_setting", "value": "On"},
        ]}));
        let get = |app: &App, doc, path: &str| app.get(doc, path).cloned();
        assert_eq!(get(&app, DocId::Bars, "/dock/size"), Some(json!(24)), "kept in range, and the first answer counts");
        assert_eq!(get(&app, DocId::Bars, "/top/clock/seconds"), Some(json!(true)));
        assert_eq!(get(&app, DocId::Config, "/look/accent"), Some(json!("#e08040")));
        assert_eq!(get(&app, DocId::Config, "/look/text/size"), Some(json!(1.25)));
        assert!(get(&app, DocId::Config, "/privacy/usage").is_none_or(|on| on == json!(false)));
        assert_eq!(app.toast.as_ref().unwrap().text, "Changed 4 settings");
        shot(&mut app, &mut ui, "request-changed");
        let shown = labels(&app, &mut ui);
        assert!(shown.iter().any(|label| label.contains("Dock › Icon size")), "{shown:?}");
        assert!(!shown.iter().any(|label| label.contains("Ask Claude")), "it is answered: {shown:?}");
        app.run(Action::Undo);
        assert_eq!(raw(&app), before);

        // Other words are a new request.
        app.texts.insert(FieldId::Palette, "make it all calmer".into());
        assert!(labels(&app, &mut ui).iter().any(|label| label.contains("Ask Claude to do this")));
        shot(&mut app, &mut ui, "request-offer");
        answer(&mut app, "make coffee", json!({"note": "Glaze can't make coffee.", "changes": []}));
        assert_eq!(raw(&app), before);
        assert_eq!(app.panel.as_ref().unwrap().describe.error(Target::Request), Some("Glaze can't make coffee."));
    }

    #[test]
    fn a_wallpaper_and_a_preset_bring_what_belongs_to_them() {
        let ui = glaze_ui::Ui::new().unwrap();
        let mut app = app(&ui);
        let snow = app.library.items.iter().position(|w| w.name == "Snowfall").unwrap();
        answer(&mut app, "snow, and bars like a mac", json!({"note": "", "changes": [
            {"setting": "wallpaper", "value": "Snowfall"}, {"setting": "preset", "value": "macOS"}, {"setting": "rotate", "value": "Every hour"},
        ]}));
        assert!(app.library.items[snow].active);
        assert_eq!(app.get(DocId::Bars, "/preset"), Some(&json!("macos")));
        assert_eq!(app.get(DocId::Bars, "/dock/enabled"), Some(&json!(true)));
        assert_eq!(app.get(DocId::Config, "/rotation/every"), Some(&json!(60)));
    }

    #[test]
    fn every_listed_value_reads_back_and_is_one_the_files_take() {
        let ui = glaze_ui::Ui::new().unwrap();
        let app = app(&ui);
        for knob in knobs(&app) {
            assert!(!knob.path.starts_with("/assistant") && !knob.path.starts_with("/privacy"), "{}", knob.id);
            let values = match &knob.takes {
                Takes::One(options) => options.iter().map(|(value, _)| value.clone()).collect(),
                Takes::Number { min, max, .. } => vec![crate::app::number(*min), crate::app::number(*max)],
                Takes::Text(what) if what.contains('#') => vec![json!("#e08040")],
                Takes::Text(_) => vec![json!("Inter")],
            };
            assert!(!values.is_empty(), "{}", knob.id);
            for value in values {
                assert_eq!(knob.takes.read(&knob.takes.say(&value)), Some(value.clone()), "{}", knob.id);
                assert!(holds(&app, &mut Vec::new(), &edits(&app, &knob, &value)), "{} = {value}", knob.id);
            }
        }
    }

    #[test]
    fn the_offer_needs_an_assistant_and_words_that_are_more_than_a_name() {
        let mut ui = glaze_ui::Ui::new().unwrap();
        let mut app = app(&ui);
        let mut offered = |app: &mut App, words: &str| {
            app.texts.insert(FieldId::Palette, words.into());
            labels(app, &mut ui).iter().any(|label| label.contains("Ask Claude"))
        };
        assert!(!offered(&mut app, "blur"), "a setting's name finds the setting");
        assert!(offered(&mut app, "calmer"), "nothing is called that");
        assert!(offered(&mut app, "less blur on everything"));
        app.set(&crate::actions::Edit::new(DocId::Config, "/assistant/provider", "Assistant"), json!("off"));
        assert!(!offered(&mut app, "less blur on everything"));
    }
}
