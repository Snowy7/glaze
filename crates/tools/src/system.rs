use crate::{app::Page, registry as reg};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet, fs, io::Write, net::IpAddr, os::windows::process::CommandExt,
    path::PathBuf, process::Command,
};
use windows::{
    Win32::{Foundation::*, UI::WindowsAndMessaging::*},
    core::w,
};

const USER: &str = r"HKEY_CURRENT_USER\Environment";
const MACHINE: &str =
    r"HKEY_LOCAL_MACHINE\SYSTEM\CurrentControlSet\Control\Session Manager\Environment";

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub detail: String,
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub timings: Vec<Timing>,
    pub folders: Vec<Folder>,
    pub original: String,
    pub kind: u32,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Timing {
    pub date: String,
    pub seconds: f32,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Folder {
    pub path: String,
    pub issue: String,
}
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Save,
    Remove,
    Enable,
    Disable,
    Run,
    Stop,
    Install,
    Clean,
    Up,
    Down,
}
impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Self::Save => "Save",
            Self::Remove => "Remove",
            Self::Enable => "Turn on",
            Self::Disable => "Turn off",
            Self::Run => "Run now",
            Self::Stop => "Stop",
            Self::Install => "Install",
            Self::Clean => "Clean up",
            Self::Up => "Move up",
            Self::Down => "Move down",
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Change {
    pub page: Page,
    pub action: Action,
    pub item: Entry,
    pub value: String,
}
impl Change {
    pub fn admin(&self) -> bool {
        matches!(self.page, Page::Hosts | Page::Scheduled)
            || self.page == Page::Variables && self.item.id.starts_with("PC/")
            || self.page == Page::Startup && self.item.id.starts_with("PC/")
    }
    pub fn description(&self) -> String {
        let i = &self.item;
        match self.page {
            Page::Variables => {
                let scope = if i.summary == "PC" {
                    "this PC"
                } else {
                    "your account"
                };
                match self.action {
                    Action::Clean => format!(
                        "Remove these entries from {} for {scope}. Files and folders stay in place.\n{}",
                        i.name, self.value
                    ),
                    Action::Up | Action::Down => format!(
                        "New order for {} on {scope}\n{}",
                        i.name,
                        self.value
                            .split(';')
                            .enumerate()
                            .map(|(n, p)| format!("{}.   {p}", n + 1))
                            .collect::<Vec<_>>()
                            .join("\n")
                    ),
                    _ => format!(
                        "{} {} for {scope}.\n{}",
                        self.action.label(),
                        i.name,
                        self.value
                    ),
                }
            }
            Page::Hosts => format!(
                "{} the entry for {} ({}).\nA copy of the hosts file will be kept beside it.",
                self.action.label(),
                i.name,
                self.value
            ),
            Page::Fonts => format!(
                "{} {} for your account. Reopen other apps to see the change.",
                self.action.label(),
                i.name
            ),
            Page::Scheduled if self.action == Action::Run => {
                format!("Run “{}” now.\n{}\n{}", i.name, i.summary, i.detail)
            }
            _ => format!(
                "{} “{}”.\n{}\n{}",
                self.action.label(),
                i.name,
                i.summary,
                i.detail
            ),
        }
    }
    pub fn apply(&self) -> Result<()> {
        match self.page {
            Page::Variables => self.environment(),
            Page::Hosts => {
                let path = hosts_path()?;
                let before = fs::read_to_string(&path)?;
                let after = self.edit_hosts(&before)?;
                let stamp = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)?
                    .as_nanos();
                let backup = path.with_file_name(format!("hosts.glaze-{stamp}.bak"));
                let mut copy = fs::File::create_new(&backup)?;
                copy.write_all(before.as_bytes())?;
                copy.sync_all()?;
                ensure!(
                    fs::read_to_string(&path)? == before,
                    "The file changed. Refresh and try again."
                );
                if let Err(err) = fs::write(&path, after) {
                    fs::write(&path, before)?;
                    return Err(err.into());
                }
                Ok(())
            }
            Page::Fonts | Page::Scheduled | Page::Startup => {
                provider(self.page, Some(self))?;
                if self.page == Page::Fonts {
                    notify(false)
                }
                Ok(())
            }
            _ => bail!("This page is read only."),
        }
    }
    fn environment(&self) -> Result<()> {
        let item = &self.item;
        let key = if item.id.starts_with("PC/") {
            MACHINE
        } else {
            USER
        };
        ensure!(
            !item.name.is_empty() && !item.name.contains(['\0', '=']) && !self.value.contains('\0'),
            "Check the variable name and value."
        );
        let before = if item.kind == 0 {
            None
        } else {
            Some(reg::Value::parse(
                item.name.clone(),
                item.kind,
                &item.original,
            )?)
        };
        let value = if self.action == Action::Clean {
            let current = folders(&item.original);
            ensure!(
                removed(&current) == self.value,
                "Folder status changed. Review the list again."
            );
            current
                .into_iter()
                .filter(|f| f.issue.is_empty())
                .map(|f| f.path)
                .collect::<Vec<_>>()
                .join(";")
        } else {
            self.value.clone()
        };
        let after = if self.action == Action::Remove {
            None
        } else {
            Some(reg::Value::parse(
                item.name.clone(),
                if item.kind == 2 || value.contains('%') {
                    2
                } else {
                    1
                },
                &value,
            )?)
        };
        reg::execute(&[reg::Change::Set(
            key.into(),
            item.name.clone(),
            before,
            after,
        )])?;
        notify(true);
        Ok(())
    }
    fn edit_hosts(&self, before: &str) -> Result<String> {
        let i = &self.item;
        let newline = if before.contains("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        let mut out = String::new();
        let mut changed = false;
        for (n, line) in before.split_inclusive('\n').enumerate() {
            if n.to_string() != i.id {
                out.push_str(line);
                continue;
            }
            let body = line.trim_end_matches(['\n', '\r']);
            ensure!(body == i.original, "The file changed. Refresh first.");
            let body = if let Some(rest) = body.strip_prefix('\u{feff}') {
                out.push('\u{feff}');
                rest
            } else {
                body
            };
            match self.action {
                Action::Enable | Action::Disable => {
                    let active = body
                        .trim_start()
                        .strip_prefix('#')
                        .unwrap_or(body)
                        .trim_start();
                    if self.action == Action::Disable {
                        out.push_str("# ")
                    }
                    out.push_str(active)
                }
                Action::Remove => {
                    changed = true;
                    continue;
                }
                Action::Save => {
                    if i.enabled == Some(false) {
                        out.push_str("# ")
                    }
                    out.push_str(&format!("{} {}", self.value, i.name));
                    if let Some((_, comment)) = body.trim_start_matches([' ', '#']).split_once('#')
                    {
                        out.push_str(&format!(" #{}", comment))
                    }
                }
                _ => bail!("Choose a hosts action."),
            }
            out.push_str(&line[line.trim_end_matches(['\n', '\r']).len()..]);
            changed = true
        }
        if i.id.is_empty() && self.action == Action::Save {
            if !out.is_empty() && !out.ends_with('\n') {
                out.push_str(newline)
            }
            out.push_str(&format!("{} {}{newline}", self.value, i.name))
        } else {
            ensure!(changed, "The file changed. Refresh first.")
        }
        Ok(out)
    }
}

fn notify(environment: bool) {
    let data = if environment {
        LPARAM(w!("Environment").as_ptr() as isize)
    } else {
        LPARAM(0)
    };
    // SAFETY: the environment string has static storage. Hung recipients time out.
    unsafe {
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            if environment {
                WM_SETTINGCHANGE
            } else {
                WM_FONTCHANGE
            },
            WPARAM(0),
            data,
            SMTO_ABORTIFHUNG,
            1000,
            None,
        );
    }
}

pub fn removed(list: &[Folder]) -> String {
    list.iter()
        .filter(|f| !f.issue.is_empty())
        .map(|f| format!("{}  ·  {}", f.issue, f.path))
        .collect::<Vec<_>>()
        .join("\n")
}
fn folders(s: &str) -> Vec<Folder> {
    let mut seen = HashSet::new();
    s.split(';')
        .map(|path| {
            let mut expanded = path.trim().trim_matches('"').to_owned();
            for (i, key) in path.split('%').enumerate() {
                if i % 2 == 1
                    && let Ok(v) = std::env::var(key)
                {
                    expanded = expanded.replace(&format!("%{key}%"), &v)
                }
            }
            let key = expanded.trim_end_matches('\\').to_lowercase();
            let issue = if !seen.insert(key) {
                "Repeated"
            } else if !expanded.contains('%')
                && !expanded.starts_with(r"\\")
                && (expanded.is_empty()
                    || fs::metadata(&expanded).map_or_else(
                        |e| e.kind() == std::io::ErrorKind::NotFound,
                        |m| !m.is_dir(),
                    ))
            {
                "Missing"
            } else {
                ""
            };
            Folder {
                path: path.into(),
                issue: issue.into(),
            }
        })
        .collect()
}

fn variables() -> Result<Vec<Entry>> {
    let mut entries = vec![];
    for (scope, key) in [("You", USER), ("PC", MACHINE)] {
        for v in reg::read(key)?
            .values
            .into_iter()
            .filter(|v| matches!(v.ty, 1 | 2))
        {
            let detail = v.display();
            let folders = if v.name.eq_ignore_ascii_case("path") {
                folders(&detail)
            } else {
                vec![]
            };
            entries.push(Entry {
                id: format!("{scope}/{}", v.name),
                name: v.name,
                summary: scope.into(),
                original: detail.clone(),
                detail,
                folders,
                kind: v.ty,
                ..Default::default()
            })
        }
    }
    entries.sort_by_key(|i| {
        (
            i.folders.is_empty(),
            i.summary == "PC",
            i.name.to_lowercase(),
        )
    });
    Ok(entries)
}
fn hosts_path() -> Result<PathBuf> {
    Ok(
        PathBuf::from(std::env::var_os("SystemRoot").context("Windows folder unavailable.")?)
            .join(r"System32\drivers\etc\hosts"),
    )
}
fn valid(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 253
        && name.split('.').all(|part| {
            !part.is_empty()
                && part.len() <= 63
                && !part.starts_with('-')
                && !part.ends_with('-')
                && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}
pub fn hosts(s: &str) -> Vec<Entry> {
    let mut seen = HashSet::new();
    s.lines()
        .enumerate()
        .filter_map(|(n, line)| {
            let content = line.trim_start_matches('\u{feff}').trim();
            let enabled = !content.starts_with('#');
            let mut words = content
                .trim_start_matches('#')
                .split('#')
                .next()?
                .split_whitespace();
            let ip = words.next()?;
            let names = words.collect::<Vec<_>>();
            if !enabled && ip.parse::<IpAddr>().is_err() {
                return None;
            }
            let issue = if ip.parse::<IpAddr>().is_err() {
                "Check the address"
            } else if names.is_empty() || names.iter().any(|s| !valid(s)) {
                "Check the name"
            } else if enabled
                && names
                    .iter()
                    .any(|s| !seen.insert((s.to_lowercase(), ip.contains(':'))))
            {
                "Repeated name"
            } else {
                ""
            };
            Some(Entry {
                id: n.to_string(),
                name: names.join(" "),
                summary: ip.into(),
                detail: issue.into(),
                enabled: Some(enabled),
                original: line.into(),
                ..Default::default()
            })
        })
        .collect()
}

pub fn plan(
    page: Page,
    mut item: Entry,
    action: Action,
    mut value: String,
    index: usize,
) -> Result<Change> {
    use Action::*;
    let allowed = match page {
        Page::Variables => {
            ensure!(
                !item.name.is_empty() && !item.name.contains(['=', '\0']),
                "Enter a variable name without =."
            );
            if action == Clean {
                value = removed(&item.folders);
                ensure!(!value.is_empty(), "No missing or repeated folders.")
            }
            if matches!(action, Up | Down) {
                let to = if action == Up {
                    index.checked_sub(1)
                } else {
                    index.checked_add(1)
                }
                .context("Choose another folder.")?;
                ensure!(
                    index < item.folders.len() && to < item.folders.len(),
                    "Choose another folder."
                );
                item.folders.swap(index, to);
                value = item
                    .folders
                    .iter()
                    .map(|f| f.path.as_str())
                    .collect::<Vec<_>>()
                    .join(";")
            }
            matches!(action, Save | Remove | Clean | Up | Down)
        }
        Page::Hosts => {
            if action != Save {
                value = item.summary.clone()
            }
            if matches!(action, Save | Enable) {
                ensure!(value.parse::<IpAddr>().is_ok(), "Enter a valid address.");
                ensure!(
                    !item.name.is_empty() && item.name.split(' ').all(valid),
                    "Check the names. Separate names with a space."
                );
            }
            matches!(action, Enable | Disable | Save | Remove)
        }
        Page::Scheduled => match action {
            Run => item.enabled == Some(true) && item.kind != 4,
            Stop => item.kind == 4,
            Disable | Enable => true,
            _ => false,
        },
        Page::Startup => matches!(action, Enable | Disable) && item.enabled.is_some(),
        Page::Fonts => {
            if action == Install {
                let path = std::path::Path::new(&item.name);
                ensure!(
                    path.is_absolute()
                        && path
                            .extension()
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("ttf")
                                || ext.eq_ignore_ascii_case("otf")),
                    "Choose the full path to a .ttf or .otf file."
                );
            }
            action == Install || action == Remove && !item.original.is_empty()
        }
        _ => false,
    };
    ensure!(allowed, "Choose an available action.");
    item.folders.clear();
    Ok(Change {
        page,
        action,
        item,
        value,
    })
}

pub fn list(page: Page) -> Result<Vec<Entry>> {
    match page {
        Page::Variables => variables(),
        Page::Connections => connections(),
        Page::Hosts => Ok(hosts(&fs::read_to_string(hosts_path()?)?)),
        Page::Fonts => {
            let mut fonts = provider(page, None)?;
            if let Some(i) = fonts.iter().position(|f| f.name == "Segoe UI") {
                fonts[..=i].rotate_right(1);
            }
            Ok(fonts)
        }
        _ => provider(page, None),
    }
}
fn provider(page: Page, change: Option<&Change>) -> Result<Vec<Entry>> {
    let path =
        PathBuf::from(std::env::var_os("SystemRoot").context("Windows folder unavailable.")?)
            .join(r"System32\WindowsPowerShell\v1.0");
    let output = Command::new(path.join("powershell.exe"))
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            include_str!("system.ps1"),
        ])
        .env("PSModulePath", path.join("Modules"))
        .env("GLAZE_PAGE", page.title())
        .env("GLAZE_CHANGE", serde_json::to_string(&change)?)
        .creation_flags(0x08000000)
        .output()?;
    if output.status.code() == Some(5) {
        return Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied).into());
    }
    ensure!(
        output.status.success(),
        "Windows couldn’t complete this request. {}",
        String::from_utf8_lossy(&output.stderr)
            .lines()
            .next()
            .unwrap_or("Refresh and try again.")
    );
    Ok(serde_json::from_slice(&output.stdout)?)
}

#[test]
fn preserve_hosts_and_reject_stale_edits() -> Result<()> {
    let s = "# Local network\r\n127.0.0.1 a b # home\r\n# ::1 localhost\r\nbroken test\n";
    let rows = hosts(s);
    assert_eq!(rows.len(), 3);
    assert!(!rows[2].detail.is_empty());
    let change = plan(
        Page::Hosts,
        rows[0].clone(),
        Action::Disable,
        String::new(),
        0,
    )?;
    assert_eq!(change.edit_hosts(s)?, s.replace("127.", "# 127."));
    assert!(change.edit_hosts(&s.replace("127.", "128.")).is_err());
    assert!(plan(Page::Hosts, rows[0].clone(), Action::Save, "oops".into(), 0).is_err());
    Ok(())
}

pub fn lookup(ip: &str) -> Result<String> {
    let ip = ip.parse::<IpAddr>()?;
    let path =
        PathBuf::from(std::env::var_os("SystemRoot").context("Windows folder unavailable.")?)
            .join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    let result = Command::new(path)
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "[Net.Dns]::GetHostEntry([ipaddress]$env:GLAZE_ADDRESS).HostName",
        ])
        .env("GLAZE_ADDRESS", ip.to_string())
        .creation_flags(0x08000000)
        .output()?;
    ensure!(result.status.success(), "No name found.");
    Ok(String::from_utf8_lossy(&result.stdout).trim().into())
}

// Numeric output keeps a refresh local. Resolve only a separately requested address.
fn connections() -> Result<Vec<Entry>> {
    use windows::{
        Win32::System::Threading::*,
        core::{Owned, PWSTR},
    };
    let path =
        PathBuf::from(std::env::var_os("SystemRoot").context("Windows folder unavailable.")?)
            .join(r"System32\netstat.exe");
    let output = Command::new(path)
        .arg("-ano")
        .creation_flags(0x08000000)
        .output()?;
    ensure!(
        output.status.success(),
        "Couldn’t read network connections."
    );
    let mut names = std::collections::HashMap::new();
    let mut rows = vec![];
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let fields = line.split_whitespace().collect::<Vec<_>>();
        let (protocol, local, remote, state, pid) = match fields.as_slice() {
            ["TCP", a, b, state, pid] => ("TCP", *a, *b, *state, *pid),
            ["UDP", a, _, pid] => ("UDP", *a, "", "", *pid),
            _ => continue,
        };
        let Ok(id) = pid.parse::<u32>() else { continue };
        let name = names.entry(id).or_insert_with(|| {
            let mut buffer = [0u16; 1024];
            let mut n = buffer.len() as u32;
            // SAFETY: query access only, and the size passed is the buffer length in UTF-16 units.
            unsafe {
                if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id) {
                    let h = Owned::new(h);
                    if QueryFullProcessImageNameW(
                        *h,
                        PROCESS_NAME_WIN32,
                        PWSTR(buffer.as_mut_ptr()),
                        &mut n,
                    )
                    .is_ok()
                    {
                        let path = String::from_utf16_lossy(&buffer[..n as usize]);
                        return path.rsplit('\\').next().unwrap_or(&path).to_string();
                    }
                }
            }
            format!("Process {id}")
        });
        let ip = remote
            .rsplit_once(':')
            .filter(|(_, port)| *port != "0")
            .map_or("", |(addr, _)| addr.trim_matches(['[', ']']));
        let port = local.rsplit(':').next().unwrap_or("");
        let state = match state {
            "ESTABLISHED" => "Connected",
            "LISTENING" => "Listening",
            "TIME_WAIT" | "CLOSE_WAIT" => "Closing",
            "SYN_SENT" => "Connecting",
            "" => "Listening",
            s => s,
        };
        rows.push(Entry {
            id: format!("{protocol}/{id}/{local}/{remote}"),
            name: name.clone(),
            summary: if ip.is_empty() {
                format!("{protocol} {port}  ·  Listening")
            } else {
                format!("{protocol} {port}  →  {remote}")
            },
            original: ip.into(),
            detail: format!("{state}  ·  Process {id}\nThis PC  {local}"),
            ..Default::default()
        })
    }
    rows.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(rows)
}

#[test]
fn cleanup_never_reorders_surviving_paths() -> Result<()> {
    let scratch = std::env::temp_dir();
    let base = scratch.to_string_lossy();
    let missing = scratch.join(format!("glaze-missing-{}", std::process::id()));
    let value = format!(
        "{base};{};{base};%UNRESOLVED_GLAZE_FIXTURE%\\bin",
        missing.display()
    );
    let path = Entry {
        id: "You/Path".into(),
        name: "Path".into(),
        folders: folders(&value),
        original: value,
        ..Default::default()
    };
    let clean = plan(
        Page::Variables,
        path.clone(),
        Action::Clean,
        String::new(),
        0,
    )?;
    assert_eq!(
        clean.value,
        format!("Missing  ·  {}\nRepeated  ·  {base}", missing.display())
    );
    let moved = plan(
        Page::Variables,
        path.clone(),
        Action::Down,
        String::new(),
        0,
    )?;
    assert!(
        moved
            .value
            .starts_with(&format!("{};{base};", missing.display()))
    );
    assert!(plan(Page::Variables, path, Action::Up, String::new(), 0).is_err());
    Ok(())
}
