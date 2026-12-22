//! Settings › AI & agents, its first part: the coding agents on this PC (Claude Code, Codex and
//! others), and connecting them to `glaze-ctl`, which gives them everything Glaze can do
//! (docs/agent-control.md). Each agent's own command does the connecting.

use std::cell::{Cell, RefCell};

use glaze_agent::connect::{Agent, Status, ctl, terminal};
use serde_json::json;

use super::controls::{action_row, group, info_row, notice, setting};
use crate::actions::Action;
use crate::app::{App, Msg};
use crate::theme::glyph;
use crate::ui::{B, Col};

/// What a look around this PC found.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub agents: Vec<(Agent, Status)>,
    /// `glaze-ctl` works by its bare name in a terminal.
    pub terminal: bool,
}

impl Found {
    fn look() -> Self {
        let agents = Agent::ALL.into_iter().map(|a| (a, a.status())).filter(|(_, status)| *status != Status::Missing);
        Self { agents: agents.collect(), terminal: terminal::is_on() }
    }

    fn fixture() -> Self {
        Self { agents: vec![(Agent::Claude, Status::On), (Agent::Codex, Status::Off), (Agent::OpenCode, Status::Off)], terminal: false }
    }
}

/// How it went, and how things are after it.
pub type Done = (Result<Option<String>, String>, Found);

#[derive(Debug, Default)]
pub struct State {
    /// Looked for once per visit.
    found: RefCell<Option<Found>>,
    busy: Cell<bool>,
    /// The one being connected or disconnected.
    with: Cell<Option<Agent>>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Command {
    Connect(Agent),
    Disconnect(Agent),
    Terminal(bool),
    CopySetup,
}

fn state(app: &App) -> &State {
    &app.panel.as_ref().unwrap().agents
}

/// Runs `job` on a worker, and looks around again after it.
fn work(app: &App, with: Option<Agent>, job: impl FnOnce() -> anyhow::Result<Option<String>> + Send + 'static) {
    state(app).busy.set(true);
    state(app).with.set(with);
    let Some(inbox) = app.inbox.clone().filter(|_| !app.fixture) else { return };
    let thread = app.thread;
    std::thread::spawn(move || {
        let result = job().map_err(|e| format!("{e:#}"));
        let _ = inbox.send(Msg::Agents((result, Found::look())));
        crate::wake(thread);
    });
}

pub fn done(app: &mut App, (result, found): Done) {
    if app.panel.is_none() { return; }
    state(app).busy.set(false);
    state(app).with.set(None);
    state(app).found.replace(Some(found));
    match result {
        Ok(Some(said)) => app.toast(said, None),
        Ok(None) => {}
        Err(error) => app.alert(error),
    }
    app.dirty = true;
}

pub fn run(app: &mut App, command: Command) {
    match command {
        Command::Connect(agent) => work(app, Some(agent), move || {
            agent.connect()?;
            Ok(Some(match agent {
                Agent::Cursor => "Cursor asks you to confirm".into(),
                other => format!("{} is connected. It has Glaze from its next session on", other.name()),
            }))
        }),
        Command::Disconnect(agent) => work(app, Some(agent), move || {
            agent.disconnect()?;
            Ok(Some(format!("{} is disconnected", agent.name())))
        }),
        Command::Terminal(on) => work(app, None, move || {
            terminal::set(on)?;
            Ok(Some(if on { "glaze-ctl works in terminals you open from now on" } else { "Removed from the terminal" }.into()))
        }),
        Command::CopySetup => match ctl() {
            Ok(path) => {
                let setup = json!({"mcpServers": {"glaze": {"command": path, "args": ["mcp"]}}});
                crate::system::copy_text(&serde_json::to_string_pretty(&setup).expect("plain JSON"));
                app.toast("Copied. Paste it into the agent's MCP settings", None);
            }
            Err(e) => app.alert(format!("{e:#}")),
        },
    }
}

pub fn view(app: &App, b: &mut B, c: &mut Col) {
    let state = state(app);
    if app.fixture {
        state.found.borrow_mut().get_or_insert_with(Found::fixture);
    } else if state.found.borrow().is_none() && !state.busy.get() {
        work(app, None, || Ok(None));
    }
    let free = !state.busy.get();
    let act = |command| Action::Panel(super::Command::Agents(command));
    let found = state.found.borrow();
    group(b, c, "Your own agents", |b, c| {
        c.y += b.px(4.0);
        notice(b, c, "Agents you already use can do everything Glaze can: change settings, make wallpapers, arrange widgets, find files, clear space. They run on your own accounts, outside Glaze.");
        match &*found {
            None => notice(b, c, "Looking for the agents on this PC…"),
            Some(found) if found.agents.is_empty() => {
                notice(b, c, "None of Claude Code, Codex, OpenCode, Gemini CLI, Cursor or VS Code is on this PC.");
            }
            Some(found) => {
                for (agent, status) in &found.agents {
                    let (caption, button, command) = match status {
                        Status::On if agent.can_disconnect() => ("Connected. Ask it for anything in Glaze", "Disconnect", Command::Disconnect(*agent)),
                        Status::On => ("Connected. Ask it for anything in Glaze", "Connect again", Command::Connect(*agent)),
                        Status::Elsewhere => ("Connected to another copy of Glaze", "Connect to this one", Command::Connect(*agent)),
                        Status::Off | Status::Missing => ("Not connected yet", "Connect", Command::Connect(*agent)),
                    };
                    let caption = if state.with.get() == Some(*agent) { "One moment…" } else { caption };
                    action_row(b, c, agent.name(), caption, button, free, act(command));
                }
            }
        }
        action_row(b, c, "Any other agent", "Copy what it needs for its list of MCP servers", "Copy setup", true, act(Command::CopySetup));
        let on = found.as_ref().is_some_and(|f| f.terminal);
        action_row(b, c, "Command line", "The same tools in every terminal: glaze-ctl help", if on { "Remove" } else { "Add" }, free && found.is_some(), act(Command::Terminal(!on)));
        setting(app, b, c, "agents_ask", "Ask me first", "Before an agent clears files or ends a program");
    });
    group(b, c, "Things to ask them", |b, c| {
        for (icon, ask, what) in [
            (glyph::WALLPAPERS, "“Make me a calm rainy wallpaper and match the accent to it”", "It sees what it made, and changes it until you like it"),
            (glyph::FOLDER, "“What fills my C: drive, and what can go?”", "It suggests, and Glaze asks you before anything moves to the Recycle Bin"),
            (glyph::SLIDERS, "“Set my desktop up for work”", "Bars, widgets and look in one go, and one word takes it back"),
        ] {
            info_row(b, c, icon, ask, what);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::panel::Page;

    #[test]
    fn each_agent_has_one_button_that_waits_its_turn() {
        let mut ui = glaze_ui::Ui::new().unwrap();
        let mut app = crate::goldens::window_app(true, &ui, (1280, 1000));
        app.run(Action::Panel(super::super::Command::Open(Page::Assistant)));
        let enabled = |app: &App, ui: &mut glaze_ui::Ui, command: Command| {
            crate::view::build(app, ui).targets.iter().any(|t| t.action == Action::Panel(super::super::Command::Agents(command)))
        };
        assert!(enabled(&app, &mut ui, Command::Disconnect(Agent::Claude)));
        assert!(enabled(&app, &mut ui, Command::Connect(Agent::Codex)));
        run(&mut app, Command::Connect(Agent::Codex));
        assert!(!enabled(&app, &mut ui, Command::Connect(Agent::OpenCode)), "one at a time");
        let now = Found { agents: vec![(Agent::Codex, Status::On)], terminal: true };
        done(&mut app, (Ok(Some("Codex is connected".into())), now));
        assert!(enabled(&app, &mut ui, Command::Disconnect(Agent::Codex)));
        assert!(enabled(&app, &mut ui, Command::Terminal(false)));
    }
}
