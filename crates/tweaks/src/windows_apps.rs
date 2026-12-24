//! Persistent, independent choices in Settings. Only explicit undo, uninstall or --restore
//! releases them. See crates/settings/WINDOWS-APPS.md for the source and limits of each.
use crate::{
    palette::local_dir,
    registry::Registry,
    undo::{Store, Undo, Value, Write},
};
use anyhow::{Context, Result, ensure};
use glaze_config::programs::Program;
use glaze_desktop::startup_programs;
use serde::Serialize;
use std::{
    fs::{File, OpenOptions},
    os::windows::fs::OpenOptionsExt,
    path::PathBuf,
    process::Command,
    sync::OnceLock,
    time::Duration,
};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, KEY_WOW64_64KEY};

/// What the person switched off in Windows' list of programs that start at sign-in.
const STARTUP: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const START: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
const PHONE: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData\Microsoft.YourPhone_8wekyb3d8bbwe\YourPhone.Start";
const DEVICES: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData\MicrosoftWindows.CrossDevice_cw5n1h2txyewy\CrossDevice.Start";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Choice {
    pub id: &'static str,
    pub label: &'static str,
    pub effect: &'static str,
    pub safe: bool,
    #[serde(skip)]
    key: &'static str,
    #[serde(skip)]
    name: &'static str,
}

pub const CHOICES: &[Choice] = &[
    Choice {
        id: "phone", label: "Phone Link at sign-in", key: PHONE, name: "State", safe: false,
        effect: "Phone alerts may wait until you open the app.",
    },
    Choice {
        id: "devices", label: "Mobile devices at sign-in", key: DEVICES, name: "State", safe: false,
        effect: "Resuming work from your phone may take longer.",
    },
    // Its name is Edge's own: see `edge_entry`.
    Choice {
        id: "edge", label: "Edge at sign-in", key: STARTUP, name: "", safe: true,
        effect: "Edge won’t load itself before you open it. The first time may take longer.",
    },
    Choice {
        id: "start-tips", label: "Start menu suggestions", key: START, name: "Start_IrisRecommendations", safe: true,
        effect: "Start won’t recommend apps, tips or shortcuts.",
    },
    Choice {
        id: "game-controller", label: "Open Game Bar with a controller", key: r"Software\Microsoft\GameBar",
        name: "UseNexusForGameBarEnabled", safe: false,
        effect: "The controller button stops opening Game Bar. Win + G still works.",
    },
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum State {
    Available,
    Stopped,
    AlreadyOff,
    Managed,
    Changed,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Status {
    #[serde(flatten)]
    pub choice: Choice,
    pub state: State,
    #[serde(skip)]
    before: Option<Value>,
}

fn folder() -> Result<PathBuf> {
    Ok(local_dir()?.join("windows-apps"))
}

/// Exclusive across the UI, agent processes and headless restore, including other sessions.
pub fn lock() -> Result<File> {
    let dir = folder()?;
    std::fs::create_dir_all(&dir)?;
    OpenOptions::new().write(true).create(true).truncate(false).share_mode(0)
        .custom_flags(0x04000000) // FILE_FLAG_DELETE_ON_CLOSE
        .open(dir.join("changing.lock")).context("Windows apps are busy. Try again in a moment.")
}

/// Edge starts itself under a name that is different on every PC. None when it doesn't start.
fn edge_entry() -> Result<Option<&'static str>> {
    static FOUND: OnceLock<&str> = OnceLock::new();
    if let Some(name) = FOUND.get() {
        return Ok(Some(name));
    }
    let name = startup_programs::commands(HKEY_CURRENT_USER, "Run", KEY_WOW64_64KEY)?
        .into_iter().map(|(name, _)| name).find(|name| name.starts_with("MicrosoftEdgeAutoLaunch_"));
    Ok(name.map(|name| *FOUND.get_or_init(|| name.leak())))
}

impl Choice {
    fn off(self) -> Value {
        match self.key {
            // An odd first byte is off, as Task Manager writes it. The rest is when, left empty.
            STARTUP => Value::Binary([3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0].into()),
            // StartupTaskState.DisabledByUser, as opposed to Disabled or DisabledByPolicy.
            PHONE | DEVICES => Value::Dword(1),
            _ => Value::Dword(0),
        }
    }

    fn undo(self) -> Result<Undo<Registry>> {
        Ok(Undo::new(Registry, folder()?.join(format!("undo-{}.json", self.id)), Duration::ZERO))
    }

    fn state(self, value: &Option<Value>, pending: bool) -> State {
        if pending {
            return if value.as_ref() == Some(&self.off()) { State::Stopped } else { State::Changed };
        }
        match (self.key, value) {
            (STARTUP, None) => State::Available,
            (STARTUP, Some(Value::Binary(bytes))) => match bytes.first() {
                Some(2 | 6) => State::Available,
                Some(3 | 7) => State::AlreadyOff,
                _ => State::Managed,
            },
            (PHONE | DEVICES, Some(Value::Dword(2))) => State::Available,
            (PHONE | DEVICES, Some(Value::Dword(0 | 1))) => State::AlreadyOff,
            (PHONE | DEVICES, Some(Value::Dword(3 | 4))) => State::Managed,
            (PHONE | DEVICES, _) => State::Unavailable,
            (_, Some(current)) if *current == self.off() => State::AlreadyOff,
            (_, None | Some(Value::Dword(1))) => State::Available,
            _ => State::Unavailable,
        }
    }

    pub fn status(mut self) -> Result<Status> {
        let pending = self.undo()?.pending();
        if self.key == STARTUP {
            match edge_entry()? {
                Some(name) => self.name = name,
                // Not installed, or its own settings keep it from starting.
                None if !pending => return Ok(Status { choice: self, state: State::AlreadyOff, before: None }),
                None => {}
            }
        }
        let before = Registry.read(self.key, self.name)?;
        Ok(Status { choice: self, state: self.state(&before, pending), before })
    }
}

fn stop<S: Store>(undo: &mut Undo<S>, status: &Status) -> Result<()> {
    ensure!(status.state == State::Available, "Refresh before changing this.");
    let choice = status.choice;
    let write = Write { key: choice.key, name: choice.name, value: choice.off() };
    undo.apply_if_unchanged(write, status.before.clone())
}

/// The preview is the transaction. Never add a choice which became available after it.
pub fn apply(preview: &[Status]) -> Result<()> {
    let _lock = lock()?;
    for shown in preview {
        ensure!(shown.choice.status()? == *shown && shown.state == State::Available, "This changed. Refresh first.");
    }
    for (index, shown) in preview.iter().enumerate() {
        let result = shown.choice.undo().and_then(|mut undo| stop(&mut undo, shown));
        if let Err(error) = result {
            for applied in preview[..=index].iter().rev() {
                if let Err(e) = applied.choice.undo().and_then(|mut u| u.restore_if_unchanged()) {
                    log::warn!("undoing {}: {e:#}", applied.choice.label);
                }
            }
            return Err(error);
        }
    }
    Ok(())
}

pub fn undo(choice: Choice) -> Result<bool> {
    let _lock = lock()?;
    choice.undo()?.restore_if_unchanged()
}

pub fn package_folder() -> Result<PathBuf> {
    Ok(folder()?.join("packages"))
}

pub const RESTORE_PACKAGES: &str = "--restore-windows-apps";

/// Called by core before it withdraws Glaze's file associations. Only Settings needs WinRT
/// deployment. Run it without a window and only if there are package registrations to restore.
/// An app Windows no longer keeps a copy of fails nothing: its removal said that only the Store
/// has it then, and it must not hold up uninstalling Glaze.
pub fn restore() -> Result<bool> {
    if !folder()?.try_exists()? {
        return Ok(false);
    }
    let mut changed = false;
    let mut errors = Vec::new();
    {
        let _lock = lock()?;
        for choice in CHOICES {
            match choice.undo()?.restore_if_unchanged() {
                Ok(did) => changed |= did,
                Err(e) => errors.push(format!("{}: {e:#}", choice.label)),
            }
        }
    }
    let dir = package_folder()?;
    if dir.try_exists()? && std::fs::read_dir(dir)?.next().transpose()?.is_some() {
        let exe = Program::Settings.path().context("Glaze Settings is missing. Reinstall Glaze to restore Windows apps.")?;
        let result = Command::new(exe).arg(RESTORE_PACKAGES).output()?;
        if !result.status.success() {
            log::warn!("some Windows apps are only in the Store now: {}", String::from_utf8_lossy(&result.stderr));
        }
        changed = true;
    }
    ensure!(errors.is_empty(), "{}", errors.join("\n"));
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::undo::tests::{Memory, Scratch};

    #[test]
    fn startup_only_disables_explicitly_enabled_tasks_and_keeps_later_edits() -> Result<()> {
        let choice = CHOICES[0];
        let scratch = Scratch::new("windows-startup");
        let mut store = Memory::default();
        let mut undo = Undo::new(store.clone(), scratch.journal(), Duration::ZERO);
        let status = |before| Status { choice, state: choice.state(&before, false), before };
        for old in [None, Some(0), Some(1), Some(3), Some(4), Some(7)] {
            assert!(stop(&mut undo, &status(old.map(Value::Dword))).is_err());
        }
        let enabled = status(Some(Value::Dword(2)));
        assert!(stop(&mut undo, &enabled).is_err());
        assert!(!undo.pending());
        store.write(PHONE, "State", &Value::Dword(2))?;
        stop(&mut undo, &enabled)?;
        assert_eq!(store.read(PHONE, "State")?, Some(Value::Dword(1)));
        store.write(PHONE, "State", &Value::Dword(3))?;
        assert!(!undo.restore_if_unchanged()?);
        assert_eq!(store.read(PHONE, "State")?, Some(Value::Dword(3)));
        Ok(())
    }

    #[test]
    fn edge_is_switched_off_as_task_manager_does_and_back_to_nothing_noted() -> Result<()> {
        let choice = Choice { name: "MicrosoftEdgeAutoLaunch_0", ..*CHOICES.iter().find(|c| c.id == "edge").unwrap() };
        let noted = |first: u8| Some(Value::Binary(vec![first, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8]));
        assert_eq!(choice.state(&noted(2), false), State::Available);
        assert_eq!(choice.state(&noted(3), false), State::AlreadyOff);
        assert_eq!(choice.state(&noted(9), false), State::Managed);
        let scratch = Scratch::new("edge-startup");
        let store = Memory::default();
        let mut undo = Undo::new(store.clone(), scratch.journal(), Duration::ZERO);
        stop(&mut undo, &Status { choice, state: choice.state(&None, false), before: None })?;
        let off = store.read(STARTUP, choice.name)?;
        assert!(matches!(&off, Some(Value::Binary(bytes)) if bytes.len() == 12 && bytes[0] == 3));
        assert_eq!(choice.state(&off, true), State::Stopped);
        assert!(undo.restore_if_unchanged()?);
        assert_eq!(store.read(STARTUP, choice.name)?, None);
        Ok(())
    }

    #[test]
    fn test_key_restores_existing_and_absent_values() -> Result<()> {
        use windows::{Win32::System::Registry::*, core::HSTRING};
        let scratch = Scratch::new("windows-test-key");
        let key: &'static str = Box::leak(format!(r"Software\Glaze Tests\WindowsApps-{}", std::process::id()).into_boxed_str());
        let choice = Choice { key, ..*CHOICES.iter().find(|c| c.id == "start-tips").unwrap() };
        ensure!(Registry.first_missing(key)?.is_some(), "test key in use");
        let mut handle = HKEY::default();
        // SAFETY: the tests' parent is volatile. Pre-create the child with the same lifetime.
        unsafe {
            RegCreateKeyExW(HKEY_CURRENT_USER, &HSTRING::from(key), None, None,
                REG_OPTION_VOLATILE, KEY_READ, None, &mut handle, None).ok()?;
            RegCloseKey(handle).ok()?;
        }
        let mut undo = Undo::new(Registry, scratch.journal(), Duration::ZERO);
        let mut status = Status { choice, state: State::Available, before: None };
        stop(&mut undo, &status)?;
        assert_eq!(Registry.read(key, choice.name)?, Some(Value::Dword(0)));
        assert!(undo.restore_if_unchanged()?);
        assert_eq!(Registry.read(key, choice.name)?, None);
        let mut outer = Undo::new(Registry, scratch.0.join("setup.json"), Duration::ZERO);
        outer.apply(&[Write { key, name: choice.name, value: Value::Dword(1) }])?;
        status.before = Some(Value::Dword(1));
        stop(&mut undo, &status)?;
        assert!(undo.restore_if_unchanged()?);
        assert_eq!(Registry.read(key, choice.name)?, status.before);
        outer.restore_if_unchanged()?;
        Registry.delete_if_empty(key)?;
        Ok(())
    }
}
