//! The helper Glaze's apps can ask, off until the person turns it on in Settings.
//!
//! ```ignore
//! if let Some(name) = glaze_assist::ready() { /* offer the action, and say what goes to `name` */ }
//! // On a worker thread, and only from a click:
//! let text = glaze_assist::ask(&Ask::new("You name screenshots. Answer with the name only.", ocr_text))?;
//! let plan: Plan = glaze_assist::ask_json(&Ask::new(..), schema)?;
//! ```
//!
//! Nothing here talks to a network: each question starts `glaze-assistant.exe`, which reads the
//! key, asks, answers on stdout and exits. So no app holds a key or an HTTP stack, and nothing
//! stays running between questions. Answers are suggestions for the person to accept, never
//! commands.

mod key;

use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail, ensure};
use glaze_config::AssistantProvider;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use key::{forget_key, has_key, save_key};
#[doc(hidden)]
pub use key::read_key;

const PROGRAM: &str = "glaze-assistant.exe";

/// One question. The system text says what the helper is and how to answer; the prompt holds
/// only what this answer needs.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Ask {
    pub system: String,
    pub prompt: String,
    /// A JSON schema the answer must match (every object with `required` and
    /// `additionalProperties: false`). Set by [`ask_json`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schema: Option<Value>,
    /// JPEG or PNG files, at most 1568 px on the long side: more is scaled down anyway.
    #[serde(skip)]
    pub images: Vec<Vec<u8>>,
}

impl Ask {
    pub fn new(system: impl Into<String>, prompt: impl Into<String>) -> Self {
        Self { system: system.into(), prompt: prompt.into(), ..Self::default() }
    }

    pub fn image(mut self, file: Vec<u8>) -> Self {
        self.images.push(file);
        self
    }
}

/// What the helper program is asked to do: a line of JSON, then the pictures' bytes.
#[doc(hidden)]
#[derive(Debug, Serialize, Deserialize)]
pub enum Request {
    Ask { ask: Ask, images: Vec<usize> },
    /// Whether the provider answers, before it is switched on.
    Check(AssistantProvider),
    /// The models installed on this PC.
    LocalModels,
}

#[doc(hidden)]
#[derive(Debug, Serialize, Deserialize)]
pub enum Reply {
    Text(String),
    Models(Vec<String>),
    Error(String),
}

/// Who answers ("Claude", or "the model on this PC"), or `None` while the assistant is off.
/// Reads the settings, so ask when a view opens or the settings change, not on every frame.
pub fn ready() -> Option<&'static str> {
    match glaze_config::Config::load().ok()?.assistant.provider {
        AssistantProvider::Off => None,
        AssistantProvider::Claude => Some("Claude"),
        AssistantProvider::Local => Some("the model on this PC"),
    }
}

/// Waits for an answer in plain text. Takes seconds: call it on a worker thread.
pub fn ask(question: &Ask) -> Result<String> {
    let images = question.images.iter().map(Vec::len).collect();
    match run(&Request::Ask { ask: question.clone(), images }, &question.images)? {
        Reply::Text(text) => Ok(text),
        Reply::Error(message) => bail!(message),
        Reply::Models(_) => bail!("The assistant gave an unexpected answer."),
    }
}

/// Like [`ask`], with the answer read into `T`.
pub fn ask_json<T: DeserializeOwned>(question: &Ask, schema: Value) -> Result<T> {
    let text = ask(&Ask { schema: Some(schema), ..question.clone() })?;
    parse(&text)
}

/// A local model may still wrap its JSON in a code block.
fn parse<T: DeserializeOwned>(text: &str) -> Result<T> {
    let text = text.trim();
    let text = text.strip_prefix("```json").or_else(|| text.strip_prefix("```")).unwrap_or(text);
    serde_json::from_str(text.trim_end_matches("```").trim()).ok().context("The assistant's answer could not be read. Try again.")
}

/// Asks the provider for a short sign of life, so Settings can say what is missing.
pub fn check(provider: AssistantProvider) -> Result<()> {
    match run(&Request::Check(provider), &[])? {
        Reply::Error(message) => bail!(message),
        _ => Ok(()),
    }
}

/// The models the local server has, newest first.
pub fn local_models() -> Result<Vec<String>> {
    match run(&Request::LocalModels, &[])? {
        Reply::Models(models) => Ok(models),
        Reply::Error(message) => bail!(message),
        Reply::Text(_) => bail!("The assistant gave an unexpected answer."),
    }
}

fn program() -> Result<PathBuf> {
    let path = std::env::current_exe()?.with_file_name(PROGRAM);
    ensure!(path.is_file(), "{PROGRAM} is missing beside this app. Reinstall Glaze.");
    Ok(path)
}

fn run(request: &Request, images: &[Vec<u8>]) -> Result<Reply> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut child = Command::new(program()?)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .context("The assistant could not start.")?;
    {
        let mut input = child.stdin.take().context("no stdin")?;
        let mut head = serde_json::to_vec(request)?;
        head.push(b'\n');
        input.write_all(&head)?;
        for image in images {
            input.write_all(image)?;
        }
    }
    let output = child.wait_with_output()?;
    serde_json::from_slice(&output.stdout).ok().context("The assistant stopped before it answered.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_read_with_and_without_a_code_block() {
        #[derive(Deserialize, PartialEq, Debug)]
        struct Name {
            name: String,
        }
        let want = Name { name: "a".into() };
        assert_eq!(parse::<Name>(r#"{"name":"a"}"#).unwrap(), want);
        assert_eq!(parse::<Name>("```json\n{\"name\":\"a\"}\n```").unwrap(), want);
        // Apps show this as it is, so no parser's words may follow it.
        let error = parse::<Name>("Sure! Here it is").unwrap_err();
        assert_eq!(format!("{error:#}"), "The assistant's answer could not be read. Try again.");
    }

    #[test]
    fn pictures_travel_beside_the_question_not_inside_it() {
        let ask = Ask::new("s", "p").image(vec![1, 2, 3]);
        let text = serde_json::to_string(&Request::Ask { images: vec![3], ask }).unwrap();
        assert!(!text.contains("[1,2,3]"), "{text}");
        assert!(text.contains(r#""images":[3]"#), "{text}");
    }
}
