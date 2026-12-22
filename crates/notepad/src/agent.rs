use anyhow::{Result, ensure};
use glaze_agent::{Answer, Call, SoFar};
use serde::Deserialize;
use std::{
    path::PathBuf,
    process::{Command, Stdio},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Open {
    path: PathBuf,
}

pub fn answer(call: &Call, _: SoFar) -> Result<Answer> {
    ensure!(call.tool == "notes_open", "Unknown Notepad tool.");
    let Open { path } = call.read()?;
    let path = std::path::absolute(path)?;
    ensure!(path.is_file(), "Choose an existing text file.");
    Command::new(std::env::current_exe()?)
        // The editor outlives the agent request. Do not hold its reply pipe open.
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .args(["--inactive", "--"])
        .arg(&path)
        .spawn()?;
    Ok(serde_json::json!({"opened": path}).into())
}
