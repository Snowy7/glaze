//! Storage provider metadata only. No sector probes, directory walks or volume handles.
use anyhow::{Context, Result, ensure};
use glaze_app::files::size;
use serde::{Deserialize, Serialize};
use std::{os::windows::process::CommandExt, process::Command};
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Disk {
    pub number: u32,
    pub id: String,
    pub name: String,
    pub style: String,
    pub bus: String,
    pub size: u64,
    pub health: String,
    pub offline: bool,
    pub readonly: bool,
    pub system: bool,
    pub volumes: Vec<Volume>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Volume {
    pub part: u32,
    pub id: String,
    pub name: String,
    pub letter: String,
    pub fs: String,
    pub health: String,
    pub kind: String,
    pub size: u64,
    pub capacity: u64,
    pub free: u64,
    pub offset: u64,
    pub protected: bool,
}
impl Volume {
    pub fn title(&self) -> String {
        let mut title = if self.part == 0 {
            "Unallocated".into()
        } else if self.name.is_empty() {
            if self.kind == "Basic" {
                "Unnamed volume".into()
            } else {
                self.kind.clone()
            }
        } else {
            self.name.clone()
        };
        if !self.letter.is_empty() {
            title.push_str(&format!("  ({}:)", self.letter))
        }
        title
    }
}
const MIB: u64 = 1 << 20;
impl Disk {
    pub fn layout(&self) -> Vec<Volume> {
        let mut rows = vec![];
        let mut next = MIB;
        for v in &self.volumes {
            if v.offset >= next + MIB {
                rows.push(Volume {
                    offset: next,
                    size: v.offset - next,
                    ..Default::default()
                })
            }
            next = v.offset.saturating_add(v.size).next_multiple_of(MIB);
            rows.push(v.clone());
        }
        let end = self.size.saturating_sub(MIB) / MIB * MIB;
        if !self.offline && end >= next + MIB {
            rows.push(Volume {
                offset: next,
                size: end - next,
                ..Default::default()
            })
        }
        rows
    }
    pub fn actions(&self, v: &Volume) -> Vec<Action> {
        use Action::*;
        if self.id.trim().is_empty() {
            return vec![];
        }
        if self.offline {
            return if self.system { vec![] } else { vec![Online] };
        }
        if self.readonly {
            return vec![];
        }
        if v.part == 0 {
            return if matches!(self.style.as_str(), "GPT" | "MBR") && v.size >= MIB {
                vec![Create]
            } else {
                vec![]
            };
        }
        if v.protected || v.id.trim().is_empty() {
            return vec![];
        }
        let mut actions = vec![Letter, Rename, Resize];
        if !v.name.trim().is_empty() {
            actions.extend([Format, Delete])
        }
        if !self.system
            && !v.letter.is_empty()
            && matches!(self.bus.as_str(), "USB" | "SD" | "MMC")
            && self.volumes.iter().all(|v| !v.protected)
        {
            actions.push(Eject)
        }
        actions
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub enum Action {
    Letter,
    Rename,
    Resize,
    Format,
    Delete,
    Create,
    Eject,
    Online,
}
impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Self::Letter => "Change letter",
            Self::Rename => "Rename",
            Self::Resize => "Resize",
            Self::Format => "Format",
            Self::Delete => "Delete",
            Self::Create => "New volume",
            Self::Eject => "Eject",
            Self::Online => "Bring online",
        }
    }
    pub fn prompt(self) -> &'static str {
        match self {
            Self::Letter => "New drive letter (A–Z). Links to the old letter will stop working.",
            Self::Rename => "New volume name",
            Self::Resize => {
                "New total size in MiB. Back up your files before growing or shrinking."
            }
            Self::Create => {
                "Partition size in MiB. Windows will assign a letter. The partition starts unformatted."
            }
            Self::Format => "Erase all data and format as NTFS. Type the volume name to continue.",
            Self::Delete => {
                "Erase this partition and all its files. Type the volume name to continue."
            }
            Self::Eject => "Eject the entire disk and all its volumes. Close open files first.",
            Self::Online => "Make all partitions on this disk available to Windows.",
        }
    }
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Request {
    action: Action,
    number: u32,
    disk: String,
    disk_size: u64,
    volume: String,
    name: String,
    letter: String,
    part: u32,
    offset: u64,
    size: u64,
    input: String,
    amount: u64,
}
impl Request {
    pub fn new(action: Action, d: &Disk, v: &Volume, input: String) -> Result<Self> {
        let mut req = Self {
            action,
            number: d.number,
            disk: d.id.clone(),
            disk_size: d.size,
            volume: v.id.clone(),
            name: v.name.clone(),
            letter: v.letter.clone(),
            part: v.part,
            offset: v.offset,
            size: v.size,
            input,
            amount: 0,
        };
        if matches!(action, Action::Resize | Action::Create) {
            req.amount = req
                .input
                .parse::<u64>()
                .ok()
                .and_then(|n| n.checked_mul(MIB))
                .context("Enter a whole number of MiB.")?
        }
        req.check(d, v)?;
        Ok(req)
    }
    fn check(&self, d: &Disk, v: &Volume) -> Result<()> {
        ensure!(
            self.number == d.number
                && self.disk == d.id
                && self.disk_size == d.size
                && self.volume == v.id
                && self.name == v.name
                && self.letter == v.letter
                && self.offset == v.offset
                && self.part == v.part
                && self.size == v.size
                && d.actions(v).contains(&self.action),
            "This volume changed or is protected. Refresh and choose again."
        );
        match self.action {
            Action::Format | Action::Delete => {
                ensure!(self.input == self.name, "Type the exact volume name.")
            }
            Action::Rename => ensure!(
                !self.input.trim().is_empty()
                    && !self.input.contains('\0')
                    && self.input.encode_utf16().count() <= 32,
                "Use a name of up to 32 characters."
            ),
            Action::Letter => ensure!(
                self.input.len() == 1 && self.input.as_bytes()[0].is_ascii_alphabetic(),
                "Enter one drive letter."
            ),
            Action::Resize | Action::Create => ensure!(
                self.amount >= MIB
                    && self.amount
                        <= if self.action == Action::Create {
                            v.size
                        } else {
                            d.size.saturating_sub(v.offset)
                        },
                "Choose a size that fits on the disk."
            ),
            _ => {}
        }
        Ok(())
    }
    pub fn description(&self) -> String {
        let target = if self.volume.is_empty() {
            format!("Disk {}", self.number)
        } else {
            format!("Disk {} · {} · {}", self.number, self.name, self.volume)
        };
        let change = match self.action {
            Action::Resize | Action::Create => {
                format!("{} MiB at byte {}", self.amount / MIB, self.offset)
            }
            Action::Letter | Action::Rename => self.input.clone(),
            _ => size(self.size),
        };
        format!("{target}\n{} · {change}", self.action.label())
    }
    pub fn execute(&self) -> Result<()> {
        let disks = list()?;
        let disk = disks
            .iter()
            .find(|d| d.number == self.number)
            .context("Disk disconnected.")?;
        let v = if self.action == Action::Online {
            Volume::default()
        } else {
            disk.layout()
                .into_iter()
                .find(|v| v.offset == self.offset)
                .context("Partition moved.")?
        };
        self.check(disk, &v)?;
        storage(Some(self))?;
        Ok(())
    }
}
fn storage(req: Option<&Request>) -> Result<Vec<u8>> {
    let path = std::env::var_os("SystemRoot").context("Windows folder unavailable.")?;
    let output = Command::new(
        std::path::PathBuf::from(&path).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"),
    )
    .args([
        "-NoLogo",
        "-NonInteractive",
        "-NoProfile",
        "-Command",
        include_str!("storage.ps1"),
    ])
    .env(
        "PSModulePath",
        std::path::PathBuf::from(path).join(r"System32\WindowsPowerShell\v1.0\Modules"),
    )
    .env("GLAZE_TOOLS_EXE", std::env::current_exe()?)
    .env("GLAZE_DISK_REQUEST", serde_json::to_string(&req)?)
    .creation_flags(0x08000000)
    .output()?;
    ensure!(
        output.status.success(),
        "Windows could not access storage. {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(output.stdout)
}
pub fn list() -> Result<Vec<Disk>> {
    Ok(serde_json::from_slice(&storage(None)?)?)
}
#[test]
fn refuse_unconfirmed_protected_or_replaced_volumes() -> Result<()> {
    let mut v = Volume {
        part: 1,
        name: "Photos".into(),
        id: "unique".into(),
        letter: "E".into(),
        size: 100 * MIB,
        ..Default::default()
    };
    let d = Disk {
        id: "drive".into(),
        bus: "USB".into(),
        size: 200 * MIB,
        volumes: vec![v.clone()],
        ..Default::default()
    };
    for action in [Action::Delete, Action::Format] {
        assert!(Request::new(action, &d, &v, "photos".into()).is_err());
        let req = Request::new(action, &d, &v, "Photos".into())?;
        let mut changed = v.clone();
        changed.id = "replacement".into();
        assert!(req.check(&d, &changed).is_err());
        changed = v.clone();
        changed.protected = true;
        assert!(req.check(&d, &changed).is_err());
        assert!(d.actions(&changed).is_empty());
        let mut other = d.clone();
        other.id.clear();
        assert!(req.check(&other, &v).is_err());
    }
    v.name.clear();
    assert!(!d.actions(&v).contains(&Action::Format));
    Ok(())
}

#[test]
fn storage_provider_protects_windows_recovery_and_glaze() -> Result<()> {
    // Exercise just the classification function with invented CIM properties.
    let script = include_str!("storage.ps1");
    let start = script
        .find("function Protected")
        .context("Missing protection check")?;
    let end = script
        .find("if (!$req)")
        .context("Missing inventory boundary")?;
    let fixtures = r#"
$ErrorActionPreference = 'Stop'
$env:GLAZE_TOOLS_EXE = 'D:\Glaze\glaze-tools.exe'
$env:SystemDrive = 'C:'
$homeVolume = @{UniqueId='tools'}
$d = @{PartitionStyle='GPT';IsReadOnly=$false;IsOffline=$false}
$p = @{GptType='{ebd0a0a2-b9e5-4433-87c0-68b6b72699c7}';IsSystem=$false;IsBoot=$false;IsHidden=$false;DriveLetter='E'}
$v = @{UniqueId='storage'}
if (Protected $d $p $v) { throw 'Data volume rejected' }
foreach ($flag in 'IsBoot','IsSystem','IsHidden','IsReadOnly','IsActive') {
    $p[$flag]=$true
    if (!(Protected $d $p $v)) { throw $flag }
    $p[$flag]=$false
}
foreach ($id in 'tools','') {
    if (!(Protected $d $p @{UniqueId=$id})) { throw 'Volume identity ignored' }
}
$p.GptType='{de94bba4-06d1-4d40-a16a-bfd50179d6ac}'
if (!(Protected $d $p $v)) { throw 'Recovery partition' }
"#;
    let result = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            &format!("{}\n{fixtures}", &script[start..end]),
        ])
        .creation_flags(0x08000000)
        .output()?;
    ensure!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    Ok(())
}
