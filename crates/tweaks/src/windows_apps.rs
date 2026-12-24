//! Persistent, independent choices in Settings. Only explicit undo, uninstall or --restore
//! releases them. See crates/settings/WINDOWS-APPS.md for the source and limits of each.
use crate::{
    palette::local_dir,
    registry::Registry,
    undo::{Store, Undo, Value, Write},
};
use anyhow::{Context, Result, ensure};
use glaze_config::programs::Program;
use serde::Serialize;
use std::{
    fs::{File, OpenOptions},
    os::windows::fs::OpenOptionsExt,
    path::PathBuf,
    process::Command,
    time::Duration,
};
use windows::{Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_ANY, RegGetValueW}, core::HSTRING};

const EDGE: &str = r"Software\Policies\Microsoft\Edge";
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
    Choice {
        id: "edge-boost", label: "Edge startup boost", key: EDGE, name: "StartupBoostEnabled", safe: true,
        effect: "Edge won’t preload. Opening it may take longer.",
    },
    Choice {
        id: "edge-background", label: "Edge in the background", key: EDGE, name: "BackgroundModeEnabled", safe: false,
        effect: "Apps and alerts may stop when you close Edge.",
    },
    Choice {
        id: "edge-tab", label: "Edge new tab preload", key: EDGE, name: "NewTabPagePrerenderEnabled", safe: false,
        effect: "Edge won’t prepare the new tab page in advance. New tabs may open more slowly.",
    },
    Choice {
        id: "edge-prediction", label: "Edge page prediction", key: EDGE, name: "NetworkPredictionOptions", safe: false,
        effect: "Edge won’t make predicted connections or load pages ahead of time. Sites may open more slowly.",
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

impl Choice {
    fn off(self) -> Value {
        // StartupTaskState.DisabledByUser, as opposed to Disabled or DisabledByPolicy.
        Value::Dword(match self.name {
            "State" => 1,
            "NetworkPredictionOptions" => 2,
            _ => 0,
        })
    }

    fn undo(self) -> Result<Undo<Registry>> {
        Ok(Undo::new(Registry, folder()?.join(format!("undo-{}.json", self.id)), Duration::ZERO))
    }

    fn state(self, value: &Option<Value>, pending: bool, machine: bool) -> State {
        if pending {
            return if value.as_ref() == Some(&self.off()) { State::Stopped } else { State::Changed };
        }
        if machine {
            return State::Managed;
        }
        match (self.key, value) {
            (PHONE | DEVICES, Some(Value::Dword(2))) => State::Available,
            (PHONE | DEVICES, Some(Value::Dword(0 | 1))) => State::AlreadyOff,
            (PHONE | DEVICES, Some(Value::Dword(3 | 4))) => State::Managed,
            (PHONE | DEVICES, _) => State::Unavailable,
            (_, Some(current)) if *current == self.off() => State::AlreadyOff,
            (EDGE, Some(_)) => State::Managed,
            (_, None | Some(Value::Dword(1))) => State::Available,
            _ => State::Unavailable,
        }
    }

    pub fn status(self) -> Result<Status> {
        let before = Registry.read(self.key, self.name)?;
        let machine = self.key == EDGE && {
            // SAFETY: size query only. Only a missing key/value proves there is no policy.
            let result = unsafe {
                RegGetValueW(HKEY_LOCAL_MACHINE, &HSTRING::from(EDGE), &HSTRING::from(self.name),
                    RRF_RT_ANY, None, None, Some(&mut 0))
            };
            !matches!(result.0, 2 | 3)
        };
        Ok(Status { choice: self, state: self.state(&before, self.undo()?.pending(), machine), before })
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
        let status = |before| Status { choice, state: choice.state(&before, false, false), before };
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
    fn network_prediction_respects_existing_policies_and_restores_absence() -> Result<()> {
        let choice = *CHOICES.iter().find(|c| c.id == "edge-prediction").unwrap();
        assert_eq!(choice.state(&Some(Value::Dword(0)), false, false), State::Managed);
        assert_eq!(choice.state(&Some(Value::Dword(2)), false, false), State::AlreadyOff);
        assert_eq!(choice.state(&None, false, true), State::Managed);
        let scratch = Scratch::new("edge-prediction");
        let store = Memory::default();
        let mut undo = Undo::new(store.clone(), scratch.journal(), Duration::ZERO);
        stop(&mut undo, &Status { choice, state: choice.state(&None, false, false), before: None })?;
        assert_eq!(store.read(EDGE, choice.name)?, Some(Value::Dword(2)));
        assert!(undo.restore_if_unchanged()?);
        assert_eq!(store.read(EDGE, choice.name)?, None);
        Ok(())
    }

    #[test]
    fn test_key_restores_existing_and_absent_values() -> Result<()> {
        use windows::Win32::System::Registry::*;
        let scratch = Scratch::new("windows-test-key");
        let key: &'static str = Box::leak(format!(r"Software\Glaze Tests\WindowsApps-{}", std::process::id()).into_boxed_str());
        let choice = Choice { key, ..CHOICES[2] };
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
