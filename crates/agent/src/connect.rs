//! Connecting the coding agents on this PC: tells each one, through its own command line, to
//! start `glaze-ctl mcp`. Glaze never edits an agent's settings file itself, and reads from it
//! only whether Glaze is there.
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;

/// The name Glaze has in every agent's list of servers.
const SERVER: &str = "glaze";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Agent {
    Claude,
    Codex,
    OpenCode,
    Gemini,
    Cursor,
    VsCode,
}

/// How an agent stands to this copy of Glaze.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    /// It is not on this PC.
    Missing,
    Off,
    On,
    /// It starts another copy of Glaze, such as one that was moved or removed.
    Elsewhere,
}

impl Agent {
    pub const ALL: [Self; 6] = [Self::Claude, Self::Codex, Self::OpenCode, Self::Gemini, Self::Cursor, Self::VsCode];

    pub fn id(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::OpenCode => "opencode",
            Self::Gemini => "gemini",
            Self::Cursor => "cursor",
            Self::VsCode => "vscode",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Codex => "Codex",
            Self::OpenCode => "OpenCode",
            Self::Gemini => "Gemini CLI",
            Self::Cursor => "Cursor",
            Self::VsCode => "VS Code",
        }
    }

    pub fn by_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.id() == id)
    }

    /// Its command on the PATH.
    fn command(self) -> &'static str {
        match self {
            Self::VsCode => "code",
            other => other.id(),
        }
    }

    /// Where it keeps its list of servers, and where in there.
    fn list(self) -> Option<(PathBuf, &'static str)> {
        let home = || std::env::home_dir();
        let dir = |variable: &str| std::env::var_os(variable).filter(|v| !v.is_empty()).map(PathBuf::from);
        Some(match self {
            Self::Claude => (dir("CLAUDE_CONFIG_DIR").or_else(home)?.join(".claude.json"), "/mcpServers"),
            Self::Codex => (dir("CODEX_HOME").or_else(|| Some(home()?.join(".codex")))?.join("config.toml"), "mcp_servers"),
            Self::OpenCode => {
                let dir = dir("XDG_CONFIG_HOME").or_else(|| Some(home()?.join(".config")))?.join("opencode");
                let commented = dir.join("opencode.jsonc");
                (if commented.is_file() { commented } else { dir.join("opencode.json") }, "/mcp")
            }
            Self::Gemini => (home()?.join(".gemini").join("settings.json"), "/mcpServers"),
            Self::Cursor => (home()?.join(".cursor").join("mcp.json"), "/mcpServers"),
            Self::VsCode => (dir("APPDATA")?.join(r"Code\User\mcp.json"), "/servers"),
        })
    }

    pub fn status(self) -> Status {
        let Some((path, place)) = self.list() else { return Status::Missing };
        let entry = std::fs::read_to_string(path).ok().and_then(|text| match self {
            Self::Codex => toml_command(&text),
            _ => json_command(&text, place),
        });
        match entry {
            Some(command) if ctl().is_ok_and(|ours| same_path(&ours, &command)) => Status::On,
            Some(_) => Status::Elsewhere,
            None if self.program().is_some() => Status::Off,
            None => Status::Missing,
        }
    }

    fn program(self) -> Option<PathBuf> {
        on_path(self.command())
    }

    /// Adds Glaze to it, for every project. Takes a second or two. Cursor asks the person itself.
    pub fn connect(self) -> Result<()> {
        let ctl = ctl()?.display().to_string();
        let server = serde_json::json!({"name": SERVER, "command": ctl, "args": ["mcp"]}).to_string();
        if self.status() == Status::Elsewhere && self.can_disconnect() {
            self.disconnect()?;
        }
        match self {
            Self::Claude => self.run(&["mcp", "add", "--scope", "user", SERVER, "--", &ctl, "mcp"]),
            Self::Codex => self.run(&["mcp", "add", SERVER, "--", &ctl, "mcp"]),
            Self::OpenCode => self.run(&["mcp", "add", "--global", SERVER, "--", &ctl, "mcp"]),
            Self::Gemini => self.run(&["mcp", "add", "--scope", "user", SERVER, &ctl, "mcp"]),
            Self::VsCode => self.run(&["--add-mcp", &server]),
            Self::Cursor => {
                let config = crate::base64(serde_json::json!({"command": ctl, "args": ["mcp"]}).to_string().as_bytes());
                // Base64's own signs mean something else in an address.
                let config = config.replace('+', "%2B").replace('/', "%2F").replace('=', "%3D");
                open(&format!("cursor://anysphere.cursor-deeplink/mcp/install?name={SERVER}&config={config}"))
            }
        }
    }

    /// Whether it has a command to forget a server. The others do it in their own settings.
    pub fn can_disconnect(self) -> bool {
        matches!(self, Self::Claude | Self::Codex | Self::Gemini)
    }

    pub fn disconnect(self) -> Result<()> {
        match self {
            Self::Claude | Self::Gemini => self.run(&["mcp", "remove", "--scope", "user", SERVER]),
            Self::Codex => self.run(&["mcp", "remove", SERVER]),
            _ => {
                let place = self.list().map(|(path, _)| path.display().to_string()).unwrap_or_default();
                bail!("{} has no command for this. Remove \"{SERVER}\" in {place}.", self.name())
            }
        }
    }

    fn run(self, args: &[&str]) -> Result<()> {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let program = self.program().with_context(|| format!("{} is not on this PC's PATH.", self.name()))?;
        let output = Command::new(program)
            .args(args)
            // Not from a project's folder: some agents would read that project's settings.
            .current_dir(std::env::temp_dir())
            .stdin(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .with_context(|| format!("{} did not start", self.name()))?;
        if !output.status.success() {
            let said = String::from_utf8_lossy(if output.stderr.is_empty() { &output.stdout } else { &output.stderr });
            let line = said.lines().map(str::trim).rfind(|l| !l.is_empty()).unwrap_or("It did not say why.");
            bail!("{} refused: {line}", self.name());
        }
        Ok(())
    }
}

/// The program every agent starts.
pub fn ctl() -> Result<PathBuf> {
    crate::beside("glaze-ctl")
}

/// The command under `place` for Glaze. Files with comments cannot be read as JSON; for those it
/// is enough that `glaze-ctl` is named.
fn json_command(text: &str, place: &str) -> Option<String> {
    let Ok(all) = serde_json::from_str::<Value>(text.trim_start_matches('\u{feff}')) else {
        let at = text.find("glaze-ctl")?;
        let from = text[..at].rfind('"')? + 1;
        let to = at + text[at..].find('"')?;
        return Some(text[from..to].replace("\\\\", "\\"));
    };
    // OpenCode 2 has its servers one level deeper, and command and arguments in one list.
    let list = all.pointer(place)?;
    let command = &list.get(SERVER).or_else(|| list.get("servers")?.get(SERVER))?["command"];
    command.as_str().or_else(|| command[0].as_str()).map(str::to_owned)
}

/// The same for Codex's TOML: the `command` line of its `[mcp_servers.glaze]` table.
fn toml_command(text: &str) -> Option<String> {
    let mut lines = text.lines().map(str::trim).skip_while(|l| *l != format!("[mcp_servers.{SERVER}]")).skip(1);
    let line = lines.by_ref().take_while(|l| !l.starts_with('[')).find(|l| l.starts_with("command"))?;
    let value = line.split_once('=')?.1.trim();
    Some(match value.strip_prefix('\'') {
        Some(literal) => literal.trim_end_matches('\'').to_owned(),
        None => value.trim_matches('"').replace("\\\\", "\\"),
    })
}

fn same_path(ours: &Path, theirs: &str) -> bool {
    ours.to_string_lossy().replace('/', "\\").eq_ignore_ascii_case(&theirs.replace('/', "\\"))
}

/// Finds a command as a terminal would. Agents installed through npm are `.cmd` files.
fn on_path(command: &str) -> Option<PathBuf> {
    let kinds = std::env::var("PATHEXT").unwrap_or_else(|_| ".COM;.EXE;.BAT;.CMD".into());
    std::env::split_paths(&std::env::var_os("PATH")?)
        .filter(|dir| dir.is_absolute())
        .flat_map(|dir| kinds.split(';').map(|kind| dir.join(format!("{command}{kind}"))).collect::<Vec<_>>())
        .find(|path| path.is_file())
}

fn open(address: &str) -> Result<()> {
    use windows::Win32::UI::Shell::ShellExecuteW;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{HSTRING, PCWSTR, w};
    // SAFETY: every string outlives the call, and there is no owner window.
    let done = unsafe { ShellExecuteW(None, w!("open"), &HSTRING::from(address), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL) };
    ensure!(done.0 as isize > 32, "Windows could not open it.");
    Ok(())
}

/// `glaze-ctl` by its bare name in every terminal: Glaze's folder on the person's own PATH.
pub mod terminal {
    use super::*;
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, LPARAM, WPARAM};
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_EXPAND_SZ, REG_VALUE_TYPE, RegCloseKey, RegOpenKeyExW,
        RegQueryValueExW, RegSetValueExW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE};
    use windows::core::w;

    pub fn is_on() -> bool {
        let Ok(ours) = ctl() else { return false };
        path().is_ok_and(|p| p.split(';').any(|dir| is_ours(&ours, dir)))
    }

    pub fn set(on: bool) -> Result<()> {
        let ours = ctl()?;
        let before = path()?;
        let after = with(&before, &ours, on);
        if after == before {
            return Ok(());
        }
        let text: Vec<u8> = after.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
        let key = Key::open()?;
        // Entries such as %USERPROFILE%\bin only work in this kind of value.
        // SAFETY: the key is open and the text ends in a zero.
        unsafe { RegSetValueExW(key.0, w!("Path"), None, REG_EXPAND_SZ, Some(&text)) }.ok()?;
        // Terminals opened from now on see it.
        // SAFETY: the string is static, and no window can hold this up for longer than the timeout.
        unsafe {
            SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(w!("Environment").as_ptr() as isize), SMTO_ABORTIFHUNG, 500, None)
        };
        Ok(())
    }

    /// The PATH with or without our folder; every other entry stays as it was written.
    pub(super) fn with(before: &str, ours: &Path, on: bool) -> String {
        let folder = ours.parent().unwrap_or(ours).display().to_string();
        let has = before.split(';').any(|dir| is_ours(ours, dir));
        match (on, has) {
            (true, false) if before.is_empty() || before.ends_with(';') => format!("{before}{folder}"),
            (true, false) => format!("{before};{folder}"),
            (false, true) => before.split(';').filter(|dir| !is_ours(ours, dir)).collect::<Vec<_>>().join(";"),
            _ => before.to_owned(),
        }
    }

    fn is_ours(ours: &Path, dir: &str) -> bool {
        !dir.is_empty() && same_path(ours, &format!("{}\\glaze-ctl.exe", dir.trim_end_matches(['\\', '/'])))
    }

    struct Key(HKEY);

    impl Key {
        fn open() -> Result<Self> {
            let mut key = HKEY::default();
            // SAFETY: the out-pointer lives across the call.
            unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, w!("Environment"), None, KEY_READ | KEY_WRITE, &mut key) }.ok()?;
            Ok(Self(key))
        }
    }

    impl Drop for Key {
        fn drop(&mut self) {
            // SAFETY: opened by us, closed once.
            let _ = unsafe { RegCloseKey(self.0) };
        }
    }

    /// As it is stored, with its variables unexpanded.
    fn path() -> Result<String> {
        let key = Key::open()?;
        let mut size = 0;
        let mut kind = REG_VALUE_TYPE::default();
        // SAFETY: asks only for the size.
        let found = unsafe { RegQueryValueExW(key.0, w!("Path"), None, Some(&mut kind), None, Some(&mut size)) };
        if found == ERROR_FILE_NOT_FOUND {
            return Ok(String::new());
        }
        found.ok()?;
        let mut bytes = vec![0u8; size as usize];
        // SAFETY: the buffer has the size just reported, which the call checks again.
        unsafe { RegQueryValueExW(key.0, w!("Path"), None, None, Some(bytes.as_mut_ptr()), Some(&mut size)) }.ok()?;
        let wide: Vec<u16> = bytes[..size as usize].chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
        Ok(String::from_utf16_lossy(&wide).trim_end_matches('\0').to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_glaze_in_every_kind_of_list() {
        let ours = Path::new(r"C:\Glaze\glaze-ctl.exe");
        let json = r#"{"mcpServers":{"other":{"command":"x"},"glaze":{"command":"C:\\Glaze\\glaze-ctl.exe","args":["mcp"]}}}"#;
        assert!(same_path(ours, &json_command(json, "/mcpServers").unwrap()));
        assert_eq!(json_command(r#"{"mcpServers":{"other":{"command":"glaze-ctl.exe"}}}"#, "/mcpServers"), None);
        let listed = r#"{"mcp":{"glaze":{"type":"local","command":["c:/glaze/glaze-ctl.exe","mcp"]}}}"#;
        assert!(same_path(ours, &json_command(listed, "/mcp").unwrap()));
        let deeper = r#"{"mcp":{"servers":{"glaze":{"type":"local","command":["c:/glaze/glaze-ctl.exe","mcp"]}}}}"#;
        assert!(same_path(ours, &json_command(deeper, "/mcp").unwrap()));
        let commented = "{\n// mine\n\"servers\":{\"glaze\":{\"command\":\"C:\\\\Glaze\\\\glaze-ctl.exe\",},}}";
        assert!(same_path(ours, &json_command(commented, "/servers").unwrap()));

        let toml = "[mcp_servers.other]\ncommand = \"x\"\n\n[mcp_servers.glaze]\ncommand = \"C:\\\\Glaze\\\\glaze-ctl.exe\"\nargs = [\"mcp\"]\n";
        assert!(same_path(ours, &toml_command(toml).unwrap()));
        assert!(same_path(ours, &toml_command("[mcp_servers.glaze]\ncommand = 'C:\\Glaze\\glaze-ctl.exe'").unwrap()));
        assert_eq!(toml_command("[mcp_servers.glaze]\nargs = []\n[mcp_servers.other]\ncommand = \"x\""), None);
    }

    #[test]
    fn the_path_keeps_every_other_entry() {
        let ours = Path::new(r"C:\Glaze\glaze-ctl.exe");
        let mine = r"%USERPROFILE%\bin;C:\Tools\";
        let on = terminal::with(mine, ours, true);
        assert_eq!(on, format!(r"{mine};C:\Glaze"));
        assert_eq!(terminal::with(&on, ours, true), on, "once");
        assert_eq!(terminal::with(&on, ours, false), mine);
        assert_eq!(terminal::with("", ours, true), r"C:\Glaze");
        assert_eq!(terminal::with(mine, ours, false), mine);
    }
}
