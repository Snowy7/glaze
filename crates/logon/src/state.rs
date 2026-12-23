//! What the next sign-in and core need to know about this one, in `%LOCALAPPDATA%\glaze\logon`:
//! no file when all is well, else Glaze's version and either how many starts in a row did not
//! last, the running one included, or that the PC went back to Explorer because of them.

use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Tried(u32),
    WentBack,
}

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("glaze").join("logon"))
}

/// A new version starts over: what failed may be repaired in it.
fn parse(text: &str) -> State {
    match text.trim().split_once(' ') {
        Some((VERSION, "explorer")) => State::WentBack,
        Some((VERSION, tries)) => State::Tried(tries.parse().unwrap_or(0)),
        _ => State::Tried(0),
    }
}

pub fn read() -> State {
    let text = file().and_then(|f| std::fs::read_to_string(f).ok());
    parse(&text.unwrap_or_default())
}

pub fn write(state: State) {
    let Some(file) = file() else { return };
    let done = match state {
        State::Tried(0) if !file.exists() => Ok(()),
        State::Tried(0) => std::fs::remove_file(&file),
        State::Tried(n) => std::fs::write(&file, format!("{VERSION} {n}")),
        State::WentBack => std::fs::write(&file, format!("{VERSION} explorer")),
    };
    if let Err(error) = done {
        log::warn!("noting the start in {}: {error}", file.display());
    }
}

/// Signing out soon after signing in is no failed start.
pub fn signing_out() {
    if let State::Tried(n) = read() {
        write(State::Tried(n.saturating_sub(1)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_this_versions_note_counts() {
        assert_eq!(parse(&format!("{VERSION} 2\r\n")), State::Tried(2));
        assert_eq!(parse(&format!("{VERSION} explorer")), State::WentBack);
        assert_eq!(parse("0.0.1 explorer"), State::Tried(0));
        assert_eq!(parse(""), State::Tried(0));
    }
}
