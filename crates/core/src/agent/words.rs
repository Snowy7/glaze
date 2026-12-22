//! The tools as commands: `glaze-ctl settings_change dock_size=48`. What a tool takes comes from
//! its schema, so a new tool is a command without a line here.

use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail, ensure};
use glaze_agent::connect::{Agent, Status, terminal};
use glaze_agent::{Answer, TOOLS, Tool};
use serde_json::{Map, Value, json};

use crate::agent::desk::{Desk, Outcome};

/// The tool a command names; `files-find` is `files_find` too. `wait` is for agents that cannot.
pub fn tool(command: &str) -> Option<&'static Tool> {
    glaze_agent::tool(&command.replace('-', "_")).filter(|t| t.name != "wait")
}

/// Runs a tool to its end.
pub fn run(desk: &Desk, tool: &Tool, args: &[String], stdin: impl FnOnce() -> Result<String>) -> Result<Value> {
    let (who, input) = input(tool, args, stdin)?;
    let who = who.or_else(caller).unwrap_or_default();
    let answer = match desk.start(tool, input, &who)? {
        Outcome::Done(answer) => answer,
        Outcome::Working(mut work) => loop {
            if let Some(answer) = desk.wait(&mut work, Duration::from_secs(60)) {
                break answer?;
            }
        },
    };
    with_pictures(tool, answer)
}

/// Agents say who they are in the terminals they open.
fn caller() -> Option<String> {
    [("CLAUDECODE", "Claude Code"), ("CODEX_THREAD_ID", "Codex"), ("OPENCODE", "OpenCode"), ("GEMINI_CLI", "Gemini CLI")]
        .into_iter()
        .find(|(variable, _)| std::env::var_os(variable).is_some())
        .map(|(_, name)| name.to_owned())
}

/// Pictures become files, as a terminal shows none.
fn with_pictures(tool: &Tool, answer: Answer) -> Result<Value> {
    let mut value = answer.value;
    if answer.pictures.is_empty() {
        return Ok(value);
    }
    let dir = std::env::temp_dir().join("glaze-ctl");
    std::fs::create_dir_all(&dir)?;
    let mut paths = Vec::new();
    for (i, picture) in answer.pictures.iter().enumerate() {
        let kind = if picture.kind == "image/png" { "png" } else { "jpg" };
        let path = dir.join(format!("{}-{}-{i}.{kind}", tool.name, chrono::Local::now().format("%H%M%S")));
        std::fs::write(&path, glaze_agent::from_base64(&picture.data)?)?;
        paths.push(path);
    }
    if let Some(map) = value.as_object_mut() {
        map.insert("pictures".into(), json!(paths));
    }
    Ok(value)
}

/// Reads a tool's input from words: `--name value`, `--flag`, `--no-flag`, and bare words for the
/// input that matters most. A JSON object, `--json` and `--stdin` are the whole input.
fn input(tool: &Tool, args: &[String], stdin: impl FnOnce() -> Result<String>) -> Result<(Option<String>, Value)> {
    let schema = (tool.input)();
    let properties = schema["properties"].as_object().expect("every tool's input is an object");
    let mut input = Map::new();
    let mut words = Vec::new();
    let mut who = None;
    let mut stdin = Some(stdin);
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let Some(option) = arg.strip_prefix("--").filter(|o| !o.is_empty()) else {
            match object(arg) {
                Ok(whole) if arg.starts_with('{') => input.extend(whole),
                _ => words.push(arg.as_str()),
            }
            continue;
        };
        let (name, inline) = option.split_once('=').map_or((option, None), |(n, v)| (n, Some(v.to_owned())));
        let name = name.replace('-', "_");
        let mut value = || inline.clone().or_else(|| args.next().cloned()).with_context(|| format!("--{name} needs a value"));
        match name.as_str() {
            "as" => who = Some(value()?),
            "json" => input.extend(object(&value()?)?),
            "stdin" => input.extend(object(&stdin.take().context("--stdin only once")?()?)?),
            _ if properties.contains_key(&name) => {
                let kind = &properties[&name];
                let read = if kind["type"] == "boolean" { json!(inline.as_deref().is_none_or(|v| v != "false")) } else { typed(kind, &value()?)? };
                match (input.get_mut(&name), read) {
                    (Some(Value::Array(list)), Value::Array(more)) => list.extend(more),
                    (_, read) => {
                        input.insert(name, read);
                    }
                }
            }
            _ => match name.strip_prefix("no_").filter(|n| properties.get(*n).is_some_and(|p| p["type"] == "boolean")) {
                Some(flag) => {
                    input.insert(flag.to_owned(), json!(false));
                }
                None => bail!("{} has no --{name}. See `glaze-ctl {} --help`.", tool.name, tool.name),
            },
        }
    }
    if !words.is_empty() {
        ensure!(!tool.first.is_empty(), "{} takes no bare words, such as {:?}. See `glaze-ctl {} --help`.", tool.name, words[0], tool.name);
        let kind = &properties[tool.first];
        let read = match kind["type"].as_str() {
            Some("array") if kind["items"]["type"] == "string" => json!(words),
            // The one tool that takes pairs.
            Some("array") => words
                .iter()
                .map(|word| {
                    let (setting, value) = word.split_once('=').with_context(|| format!("{word:?} is not setting=value"))?;
                    Ok(json!({"setting": setting, "value": loose(value)}))
                })
                .collect::<Result<_>>()?,
            _ => typed(kind, &words.join(" "))?,
        };
        input.insert(tool.first.to_owned(), read);
    }
    Ok((who, Value::Object(input)))
}

fn object(text: &str) -> Result<Map<String, Value>> {
    match serde_json::from_str(text.trim_start_matches('\u{feff}')).context("that is not JSON")? {
        Value::Object(map) => Ok(map),
        _ => bail!("the input is not a JSON object"),
    }
}

/// A word as its schema wants it.
fn typed(kind: &Value, word: &str) -> Result<Value> {
    match kind["type"].as_str() {
        Some("string") => Ok(json!(word)),
        Some("array") if kind["items"]["type"] == "string" && !word.starts_with('[') => Ok(json!([word])),
        // A bare `0,0,0.5,1` is a list too.
        Some("array") if !word.starts_with('[') => serde_json::from_str(&format!("[{word}]")).with_context(|| format!("{word:?} is not a list")),
        _ => serde_json::from_str(word).with_context(|| format!("{word:?} is not a value for this")),
    }
}

fn loose(word: &str) -> Value {
    serde_json::from_str(word).ok().filter(|v: &Value| v.is_number() || v.is_boolean()).unwrap_or_else(|| json!(word))
}

/// One line for each tool, for `--help`.
pub fn list() -> String {
    let mut text = String::new();
    for tool in TOOLS.iter().filter(|t| t.name != "wait") {
        text += &format!("  {:<22}{}\n", tool.name, tool.title);
    }
    text
}

/// What one tool does and takes.
pub fn help(tool: &Tool) -> String {
    let schema = (tool.input)();
    let required = |name: &str| schema["required"].as_array().is_some_and(|r| r.iter().any(|n| n == name));
    let mut text = format!("glaze-ctl {}: {}\n\n{}\n", tool.name, tool.title, tool.about);
    let properties = schema["properties"].as_object().expect("every tool's input is an object");
    if !properties.is_empty() {
        text += "\nINPUT (as --name value, or all of it as '{...}' or --stdin):\n";
    }
    for (name, kind) in properties {
        let mut about = kind["description"].as_str().unwrap_or_default().to_owned();
        if let Some(values) = kind["enum"].as_array() {
            let values: Vec<_> = values.iter().map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned)).collect();
            about = format!("{about}{}one of {}", if about.is_empty() { "" } else { "; " }, values.join(", "));
        }
        if kind["items"]["type"] == "object" {
            about = format!("{about} JSON list of {}", kind["items"]["properties"]);
        } else if kind["properties"].is_object() {
            about = format!("{about} JSON object of {}", kind["properties"]);
        }
        let mark = if required(name) { " (required)" } else { "" };
        text += &format!("  --{name}{mark}\n      {}\n", about.trim());
    }
    if !tool.first.is_empty() {
        text += &format!("\nWords without a name are its {}", tool.first);
        text += if tool.first == "changes" { ": glaze-ctl settings_change <setting>=<value> …\n" } else { ".\n" };
    }
    text
}

/// `connect` alone says which agents there are; with names, connects those.
pub fn connect(names: &[String]) -> Result<Value> {
    if names.is_empty() {
        let mut agents: Vec<_> = Agent::ALL
            .into_iter()
            .map(|a| {
                let state = match a.status() {
                    Status::Missing => "not on this PC",
                    Status::Off => "not connected",
                    Status::On => "connected",
                    Status::Elsewhere => "connected to another copy of Glaze",
                };
                json!({"agent": a.id(), "name": a.name(), "state": state})
            })
            .collect();
        let state = if terminal::is_on() { "connected" } else { "not connected" };
        agents.push(json!({"agent": "terminal", "name": "glaze-ctl in every terminal", "state": state}));
        let by_hand = json!({"command": glaze_agent::connect::ctl()?, "args": ["mcp"]});
        return Ok(json!({"agents": agents, "any_other_mcp_client": by_hand}));
    }
    let mut done = Vec::new();
    for name in names {
        match (name.as_str(), Agent::by_id(name)) {
            ("terminal", _) => terminal::set(true)?,
            (_, Some(agent)) => agent.connect()?,
            _ => return Err(unknown(name)),
        }
        done.push(name);
    }
    Ok(json!({"connected": done, "note": "Agents that are open now see it after a restart."}))
}

/// `everything` is all that is connected to this copy of Glaze, for the uninstaller.
pub fn disconnect(names: &[String]) -> Result<Value> {
    ensure!(!names.is_empty(), "Which one? See `glaze-ctl connect`.");
    if names == ["everything"] {
        let ours = Agent::ALL.into_iter().filter(|a| a.status() == Status::On);
        let (gone, left): (Vec<_>, Vec<_>) = ours.partition(|a| a.can_disconnect() && a.disconnect().is_ok());
        terminal::set(false)?;
        let ids = |agents: Vec<Agent>| agents.into_iter().map(Agent::id).collect::<Vec<_>>();
        return Ok(json!({"disconnected": ids(gone), "remove_glaze_yourself_in": ids(left)}));
    }
    for name in names {
        match (name.as_str(), Agent::by_id(name)) {
            ("terminal", _) => terminal::set(false)?,
            (_, Some(agent)) => agent.disconnect()?,
            _ => return Err(unknown(name)),
        }
    }
    Ok(json!({"disconnected": names}))
}

fn unknown(name: &str) -> anyhow::Error {
    let known: Vec<_> = Agent::ALL.iter().map(|a| a.id()).collect();
    anyhow!("{name:?} is not one of {}, terminal.", known.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(command: &str, args: &[&str]) -> Result<Value> {
        let args: Vec<_> = args.iter().map(|a| (*a).to_owned()).collect();
        input(tool(command).unwrap(), &args, || Ok(r#"{"limit": 3}"#.into())).map(|(_, input)| input)
    }

    #[test]
    fn words_become_input() {
        assert_eq!(read("settings-find", &["dock", "size", "--limit", "5"]).unwrap(), json!({"words": "dock size", "limit": 5}));
        assert_eq!(
            read("settings_change", &["dock_size=48", "accent=#ff8800", "clock_24=false"]).unwrap(),
            json!({"changes": [
                {"setting": "dock_size", "value": 48},
                {"setting": "accent", "value": "#ff8800"},
                {"setting": "clock_24", "value": false}
            ]})
        );
        assert_eq!(
            read("files_recycle", &[r"C:\a b", r"C:\c", "--why", "old"]).unwrap(),
            json!({"paths": [r"C:\a b", r"C:\c"], "why": "old"})
        );
        assert_eq!(
            read("photo_edit", &["a.jpg", "--auto", "--no-mirror", "--crop=0,0,0.5,1"]).unwrap(),
            json!({"paths": ["a.jpg"], "auto": true, "mirror": false, "crop": [0, 0, 0.5, 1]})
        );
        assert_eq!(read("files_find", &["x", "--stdin"]).unwrap(), json!({"words": "x", "limit": 3}));
        assert_eq!(read("config_change", &[r#"{"ops": []}"#]).unwrap(), json!({"ops": []}));
        assert!(read("glaze", &["word"]).is_err());
        assert!(read("files_find", &["--nope", "1"]).is_err());
        assert!(read("settings_change", &["dock_size"]).is_err());
    }
}
