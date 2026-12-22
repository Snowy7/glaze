//! What a coding agent on this PC (Claude Code, Codex, OpenCode…) can do with Glaze.
//!
//! [`TOOLS`] is the one list of it. `glaze-ctl` offers that list twice, as commands and as an
//! MCP server, and passes each call to the app it belongs to: it starts `glaze-files.exe
//! --agent`, writes a line of JSON, and reads the answer. The app shows no window and ends with
//! the answer, so nothing keeps running and every app keeps its own rules in its own code.
//!
//! ```ignore
//! // First thing in an app's `main`:
//! if let Some(code) = glaze_agent::serve(agent::answer) { return code; }
//! ```

pub mod connect;
mod tools;

use std::io::{BufRead, BufReader, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, ensure};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use tools::{Effect, Program, TOOLS, Tool, tool};

/// What starts an app in its answering mode.
const FLAG: &str = "--agent";

/// One call, as the app gets it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Call {
    pub tool: String,
    #[serde(default)]
    pub input: Value,
    /// The agent's own name for itself, for the question a person is asked.
    #[serde(default)]
    pub who: String,
    /// The person said that agents need not ask (Studio, Settings, AI & agents).
    #[serde(default)]
    pub trusted: bool,
}

impl Call {
    /// The input as the tool's own type.
    pub fn read<T: DeserializeOwned>(&self) -> Result<T> {
        let input = if self.input.is_null() { Value::Object(Default::default()) } else { self.input.clone() };
        serde_json::from_value(input).map_err(|e| anyhow!("{}: {e}", self.tool))
    }

    pub fn who(&self) -> &str {
        if self.who.is_empty() { "An agent" } else { &self.who }
    }
}

/// What an app answers.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Answer {
    /// What the agent reads.
    pub value: Value,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pictures: Vec<Picture>,
    /// What is left for `glaze-ctl`, in order, before the agent hears of it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub then: Vec<Then>,
}

impl From<Value> for Answer {
    fn from(value: Value) -> Self {
        Self { value, ..Self::default() }
    }
}

/// A step an app leaves to `glaze-ctl`, which has the one list of what can be undone.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Then {
    /// Write these settings: operations as `config_change` takes them.
    Settings { summary: String, ops: Vec<Value> },
    /// Move these to the Recycle Bin, after asking the person unless they are the agent's own.
    /// `over` is the wallpaper they are the former state of: undoing puts them in its place.
    Recycle { summary: String, paths: Vec<PathBuf>, ask: Option<String>, over: Option<PathBuf> },
    /// These went to the Recycle Bin, and can come back by these receipts.
    Recycled { summary: String, receipts: Vec<Value> },
    /// This change was taken back.
    Undone { id: String },
}

/// A picture for the agent to look at.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Picture {
    /// `image/jpeg` or `image/png`.
    #[serde(rename = "type")]
    pub kind: String,
    /// Base64.
    pub data: String,
}

impl Picture {
    pub fn jpeg(bytes: &[u8]) -> Self {
        Self { kind: "image/jpeg".into(), data: base64(bytes) }
    }
}

pub fn base64(bytes: &[u8]) -> String {
    use ::base64::Engine;
    ::base64::engine::general_purpose::STANDARD.encode(bytes)
}

pub fn from_base64(text: &str) -> Result<Vec<u8>> {
    use ::base64::Engine;
    Ok(::base64::engine::general_purpose::STANDARD.decode(text)?)
}

/// What an app writes, a line each: how far it is, then how it ended.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Line {
    SoFar(Value),
    Done(Answer),
    Failed(String),
}

/// Tells the caller what there is until now, for work that takes a while.
pub type SoFar<'a> = &'a dyn Fn(Value);

/// Answers the call on standard input when this process was started for one, and gives `main`
/// its exit code. `None` when the app was started for a person.
pub fn serve(answer: impl FnOnce(&Call, SoFar) -> Result<Answer>) -> Option<ExitCode> {
    if std::env::args().nth(1).as_deref() != Some(FLAG) {
        return None;
    }
    keep_own_pipes();
    let say = |line: &Line| {
        let mut out = std::io::stdout().lock();
        // The caller is gone when this fails, and there is nobody else to tell.
        let _ = serde_json::to_writer(&mut out, line).map_err(std::io::Error::from).and_then(|()| out.write_all(b"\n")).and_then(|()| out.flush());
    };
    let result = (|| {
        let mut text = String::new();
        std::io::stdin().lock().read_line(&mut text)?;
        let call: Call = serde_json::from_str(&text).context("The call could not be read")?;
        answer(&call, &|value| say(&Line::SoFar(value)))
    })();
    Some(match result {
        Ok(answer) => {
            say(&Line::Done(answer));
            ExitCode::SUCCESS
        }
        Err(error) => {
            say(&Line::Failed(format!("{error:#}")));
            ExitCode::FAILURE
        }
    })
}

/// A call an app is working on. Dropping it ends the app.
pub struct Running {
    child: Child,
    /// Ends the app with us, also when we are stopped from outside: nobody would hear its answer.
    _bond: Bond,
    lines: Receiver<Line>,
    so_far: Option<Value>,
}

impl Running {
    /// Starts the app the tool belongs to.
    pub fn start(program: &str, call: &Call) -> Result<Self> {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let path = beside(program)?;
        let mut child = Command::new(path)
            .arg(FLAG)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .with_context(|| format!("{program} could not start"))?;
        let bond = Bond::with(&child)?;
        let mut text = serde_json::to_vec(call)?;
        text.push(b'\n');
        child.stdin.take().context("no input")?.write_all(&text)?;
        let output = BufReader::new(child.stdout.take().context("no output")?);
        let (send, lines) = channel();
        std::thread::spawn(move || {
            for text in output.lines().map_while(Result::ok) {
                // An app's own words on the way are not part of the answer.
                if let Ok(line) = serde_json::from_str(&text)
                    && send.send(line).is_err()
                {
                    break;
                }
            }
        });
        Ok(Self { child, _bond: bond, lines, so_far: None })
    }

    /// The answer, or `None` when it takes longer than `patience`.
    pub fn wait(&mut self, patience: Duration) -> Option<Result<Answer>> {
        let until = Instant::now() + patience;
        loop {
            match self.lines.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(Line::SoFar(value)) => self.so_far = Some(value),
                Ok(Line::Done(answer)) => return Some(Ok(answer)),
                Ok(Line::Failed(message)) => return Some(Err(anyhow!(message))),
                Err(RecvTimeoutError::Timeout) => return None,
                Err(RecvTimeoutError::Disconnected) => return Some(Err(anyhow!("The app stopped before it answered."))),
            }
        }
    }

    /// The last thing it said on the way.
    pub fn so_far(&self) -> Option<&Value> {
        self.so_far.as_ref()
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // It ends by itself after an answer; after a cancelled call it must not go on.
        if !matches!(self.child.try_wait(), Ok(Some(_))) && self.child.kill().is_ok() {
            let _ = self.child.wait();
        }
    }
}

/// Starts a program that goes on when we end: it leaves the job we are in ([`Bond`], or the
/// agent's own) if that lets it.
pub fn start_apart(command: &mut Command) -> std::io::Result<Child> {
    const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
    // Left over from the agent's own terminal; it breaks the links people open from Glaze.
    command.env_remove("ELECTRON_RUN_AS_NODE").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    command.creation_flags(CREATE_BREAKAWAY_FROM_JOB).spawn().or_else(|_| command.creation_flags(0).spawn())
}

/// A job that Windows ends together with the process that made it.
struct Bond(#[expect(dead_code, reason = "held for its end")] OwnedHandle);

impl Bond {
    fn with(child: &Child) -> Result<Self> {
        use windows::Win32::Foundation::HANDLE;
        use windows::Win32::System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_BREAKAWAY_OK, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
            JobObjectExtendedLimitInformation, SetInformationJobObject,
        };
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_BREAKAWAY_OK;
        // SAFETY: the job is owned from the moment it exists, the limits are read with their own
        // size, and the child's handle is open while `child` is borrowed.
        unsafe {
            let job = CreateJobObjectW(None, None)?;
            let owned = Self(OwnedHandle::from_raw_handle(job.0));
            SetInformationJobObject(job, JobObjectExtendedLimitInformation, (&raw const limits).cast(), size_of_val(&limits) as u32)?;
            AssignProcessToJobObject(job, HANDLE(child.as_raw_handle()))?;
            Ok(owned)
        }
    }
}

/// Keeps this process's own input and output to itself. An app it opens would otherwise hold on
/// to them, and the agent at the other end would wait for that app to close.
pub fn keep_own_pipes() {
    use windows::Win32::Foundation::{HANDLE_FLAG_INHERIT, HANDLE_FLAGS, SetHandleInformation};
    use windows::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE};
    for which in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: changes one flag of a handle this process has; a missing one is an error, not a crash.
        unsafe {
            if let Ok(handle) = GetStdHandle(which) {
                let _ = SetHandleInformation(handle, HANDLE_FLAG_INHERIT.0, HANDLE_FLAGS(0));
            }
        }
    }
}

/// One of Glaze's programs, next to this one.
pub fn beside(program: &str) -> Result<PathBuf> {
    let path = std::env::current_exe()?.with_file_name(format!("{program}.exe"));
    ensure!(path.is_file(), "{program}.exe is missing beside this program. Reinstall Glaze.");
    Ok(path)
}

/// What agents call a display: `DISPLAY1`, without what Windows puts before it.
pub fn display_name(device: &str) -> &str {
    device.strip_prefix(r"\\.\").unwrap_or(device)
}

/// Whether an agent meant this display: by that name, its number, or as the main one.
pub fn is_display(device: &str, main: bool, asked: &str) -> bool {
    let (name, asked) = (display_name(device), display_name(asked.trim()));
    name.eq_ignore_ascii_case(asked)
        || (main && asked.eq_ignore_ascii_case("main"))
        || name.strip_prefix("DISPLAY").is_some_and(|number| number == asked)
}
