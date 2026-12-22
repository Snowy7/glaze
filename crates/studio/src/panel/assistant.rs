//! Settings › AI & agents, below the person's own agents (`agents`): who answers the questions Glaze's apps can ask (`glaze_assist`), off
//! until someone picks one here. Studio only says whether a key is stored; it never shows it,
//! and the check itself runs in `glaze-assistant.exe`, not here.

use std::cell::{Cell, RefCell};

use glaze_config::AssistantProvider as Provider;
use serde_json::{Value, json};

use super::controls::{action_row, group, info_row, notice, page_title, setting};
use crate::actions::{Action, Edit};
use crate::app::{App, Msg};
use crate::docs::{DocId, Op};
use crate::theme::glyph;
use crate::ui::{B, Col};

/// Where a person makes a key, and where Ollama comes from.
const CLAUDE_KEYS: &str = "https://platform.claude.com/settings/keys";
const OLLAMA: &str = "https://ollama.com/download";

/// The models offered for Claude: the config's value (none is the best one) and its name.
const CLAUDE_MODELS: [(Option<&str>, &str); 3] = [
    (None, "Claude Opus 5.6 · best answers"),
    (Some("claude-sonnet-5-6"), "Claude Sonnet 5.6 · costs less"),
    (Some("claude-haiku-5-5"), "Claude Haiku 5.5 · costs least"),
];

/// What a check found: the models on this PC (none for Claude), or what is missing.
pub type Found = Result<Vec<String>, String>;

#[derive(Debug, Default)]
pub struct State {
    /// Whether Windows holds a key; read once per visit.
    key: Cell<Option<bool>>,
    checking: Cell<bool>,
    found: RefCell<Option<Found>>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Command {
    PasteKey,
    ForgetKey,
    Check,
}

fn provider(app: &App) -> Provider {
    app.get(DocId::Config, "/assistant/provider")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

fn state(app: &App) -> &State {
    &app.panel.as_ref().unwrap().assistant
}

/// Asks the chosen provider for a sign of life on a worker thread.
fn check(app: &App, provider: Provider) {
    let Some(inbox) = app.inbox.clone().filter(|_| !app.fixture) else { return };
    state(app).checking.set(true);
    state(app).found.replace(None);
    let thread = app.thread;
    std::thread::spawn(move || {
        let found = match provider {
            Provider::Local => glaze_assist::local_models(),
            provider => glaze_assist::check(provider).map(|()| Vec::new()),
        };
        let _ = inbox.send(Msg::Assistant(provider, found.map_err(|e| format!("{e:#}"))));
        crate::wake(thread);
    });
}

pub fn checked(app: &mut App, asked: Provider, found: Found) {
    // The person may have picked another one while this was running.
    if app.panel.is_none() || provider(app) != asked { return; }
    state(app).checking.set(false);
    state(app).found.replace(Some(found));
    app.dirty = true;
}

pub fn run(app: &mut App, command: Command) {
    match command {
        Command::Check => check(app, provider(app)),
        Command::PasteKey => {
            let copied = crate::editing::integrations::clipboard_text().unwrap_or_default();
            if copied.trim().is_empty() {
                return app.alert("Copy your key first, then choose Paste");
            }
            match glaze_assist::save_key(&copied) {
                Ok(()) => {
                    crate::system::copy_text("");
                    state(app).key.set(Some(true));
                    app.toast("Key saved, and cleared from the clipboard", None);
                    check(app, Provider::Claude);
                }
                Err(e) => app.alert(format!("{e:#}")),
            }
        }
        Command::ForgetKey => match glaze_assist::forget_key() {
            Ok(()) => {
                app.panel.as_mut().unwrap().assistant = State::default();
                app.toast("Your key was removed from this PC", None);
            }
            Err(e) => app.alert(format!("{e:#}")),
        },
    }
}

/// Changing who answers also drops the model: its name belongs to the old one.
pub fn intercept_set(app: &mut App, edit: &Edit, value: &Value) -> bool {
    if edit.doc != DocId::Config || edit.path.as_ref() != "/assistant/provider" { return false; }
    app.apply("Assistant", vec![
        Op { doc: DocId::Config, path: "/assistant/provider".into(), value: Some(value.clone()) },
        Op { doc: DocId::Config, path: "/assistant/model".into(), value: None },
    ]);
    app.panel.as_mut().unwrap().assistant = State::default();
    true
}

pub fn view(app: &App, b: &mut B, c: &mut Col) {
    page_title(app, b, c, "AI & agents", "");
    super::agents::view(app, b, c);
    let provider = provider(app);
    group(b, c, "Help inside Glaze's apps", |b, c| {
        setting(app, b, c, "assistant", "Answers come from", "");
        c.y += b.px(6.0);
        notice(b, c, match provider {
            Provider::Off => "Optional help inside Glaze's apps. While it is off, nothing is asked and nothing is sent.",
            Provider::Claude => "Only an action you click asks, and only the text or picture it names goes to Claude. File names and moves wait for your OK, and Undo takes back a wallpaper, a look or a setting.",
            Provider::Local => "Questions are answered on this PC and are not sent anywhere. File names and moves wait for your OK, and Undo takes back a wallpaper, a look or a setting.",
        });
    });
    match provider {
        Provider::Off => {}
        Provider::Claude => claude(app, b, c),
        Provider::Local => local(app, b, c),
    }
    group(b, c, "What you can ask it", |b, c| {
        for (icon, app, what) in [
            (glyph::SEARCH, "Settings", "Say what to change in the search box, such as a smaller dock or a calmer look"),
            (glyph::WALLPAPERS, "Wallpapers and Look", "Make a wallpaper from a description, change one in your own words, or describe a look"),
            (glyph::FOLDER, "Files", "Names for many files at once, what a folder is for, and finding things in your own words"),
            (glyph::IMAGE, "Photos and Capture", "Describe a picture, or name a screenshot by what is in it"),
            (glyph::MUSIC, "Media", "A mix for a mood from your own music, and subtitles in your language"),
            (glyph::GAUGE, "Task Manager", "What a process is and whether it matters"),
        ] {
            info_row(b, c, icon, app, what);
        }
    });
}

fn model(app: &App, b: &mut B, c: &mut Col, options: Vec<(Value, String)>) {
    let value = app.get(DocId::Config, "/assistant/model").cloned().unwrap_or(Value::Null);
    super::editors::select(b, c, "Model", value, Edit::new(DocId::Config, "/assistant/model", "Assistant model"), options);
}

fn check_row(app: &App, b: &mut B, c: &mut Col, idle: &str, works: &str, enabled: bool) {
    let state = state(app);
    let checking = state.checking.get();
    let found = state.found.borrow();
    let caption = match &*found {
        _ if checking => "Checking…",
        Some(Ok(_)) => works,
        Some(Err(message)) => message.as_str(),
        None => idle,
    };
    action_row(b, c, "Connection", caption, "Check", enabled && !checking, Action::Panel(super::Command::Assistant(Command::Check)));
}

fn claude(app: &App, b: &mut B, c: &mut Col) {
    let has_key = state(app).key.get().unwrap_or_else(|| {
        let found = !app.fixture && glaze_assist::has_key();
        state(app).key.set(Some(found));
        found
    });
    group(b, c, "Your Claude account", |b, c| {
        if has_key {
            action_row(b, c, "API key", "Kept by Windows, not in Glaze's settings", "Remove", true, Action::Panel(super::Command::Assistant(Command::ForgetKey)));
        } else {
            action_row(b, c, "1. Make a key", "On Claude's developer site, with your own account", "Open site", true, Action::Open(CLAUDE_KEYS.into()));
            action_row(b, c, "2. Copy it, then paste it here", "Windows keeps it, not Glaze's settings", "Paste key", true, Action::Panel(super::Command::Assistant(Command::PasteKey)));
        }
        let options = CLAUDE_MODELS.iter().map(|(id, name)| (json!(id), (*name).to_owned())).collect();
        model(app, b, c, options);
        check_row(app, b, c, "Asks one short question", "Claude answered. You're set.", has_key);
        c.y += b.px(6.0);
        notice(b, c, "Answers are billed to your account. Claude Opus 5.6 needs an account that keeps API data for 30 days.");
    });
}

fn local(app: &App, b: &mut B, c: &mut Col) {
    let state = state(app);
    // Look for the server once per visit, as the model list comes from it.
    if state.found.borrow().is_none() && !state.checking.get() {
        check(app, Provider::Local);
    }
    let models = match &*state.found.borrow() {
        Some(Ok(models)) => models.clone(),
        _ => Vec::new(),
    };
    group(b, c, "A model on this PC", |b, c| {
        let missing = state.found.borrow().as_ref().is_some_and(|found| found.as_ref().map_or(true, Vec::is_empty));
        if missing || app.fixture {
            action_row(b, c, "Ollama", "The free program that runs models on this PC", "Get Ollama", true, Action::Open(OLLAMA.into()));
        }
        if !models.is_empty() {
            let mut options = vec![(Value::Null, format!("Newest · {}", models[0]))];
            options.extend(models.iter().map(|name| (json!(name), name.clone())));
            model(app, b, c, options);
        }
        let works = if models.is_empty() { "Ollama is running, but it has no model yet. Get one with: ollama pull gemma3" } else { "Ollama is running. You're set." };
        check_row(app, b, c, "Looks for Ollama on this PC", works, true);
        c.y += b.px(6.0);
        notice(b, c, "Smaller models answer less well than Claude, and need a graphics card with enough memory to be quick.");
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panel::Page;

    fn labels(app: &App, ui: &mut glaze_ui::Ui) -> Vec<String> {
        crate::view::build(app, ui).list.hits.iter().map(|h| h.label.to_string()).collect()
    }

    #[test]
    fn it_is_off_until_chosen_and_changing_who_answers_drops_the_old_model() {
        let mut ui = glaze_ui::Ui::new().unwrap();
        let mut app = crate::goldens::window_app(true, &ui, (1280, 800));
        app.run(Action::Panel(super::super::Command::Open(Page::Assistant)));
        assert_eq!(provider(&app), Provider::Off);
        assert!(!labels(&app, &mut ui).iter().any(|l| l == "Paste key"));

        let edit = Edit::new(DocId::Config, "/assistant/provider", "Assistant");
        app.set(&edit, json!("claude"));
        assert!(labels(&app, &mut ui).iter().any(|l| l == "Paste key"));
        app.set(&Edit::new(DocId::Config, "/assistant/model", "Model"), json!("claude-haiku-5-5"));
        app.set(&edit, json!("local"));
        assert_eq!(app.get(DocId::Config, "/assistant/model"), None);
        app.run(Action::Undo);
        assert_eq!(app.get(DocId::Config, "/assistant/model"), Some(&json!("claude-haiku-5-5")), "one undo step");
        assert_eq!(provider(&app), Provider::Claude);
    }

    #[test]
    fn an_answer_for_a_provider_no_longer_chosen_is_ignored() {
        let mut ui = glaze_ui::Ui::new().unwrap();
        let mut app = crate::goldens::window_app(true, &ui, (1280, 800));
        app.run(Action::Panel(super::super::Command::Open(Page::Assistant)));
        app.set(&Edit::new(DocId::Config, "/assistant/provider", "Assistant"), json!("local"));
        checked(&mut app, Provider::Claude, Ok(vec![]));
        assert!(state(&app).found.borrow().is_none());
        checked(&mut app, Provider::Local, Ok(vec!["gemma3".into()]));
        assert!(labels(&app, &mut ui).iter().any(|l| l.contains("gemma3")));
    }
}
