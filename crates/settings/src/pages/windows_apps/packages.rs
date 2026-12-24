//! A package registration is a virtual journal value. Absence after removal is represented
//! by a sentinel, so restore_if_unchanged can distinguish it from a later Store installation.
use super::cost::{Cost, Snapshot};
use anyhow::{Context, Result, bail, ensure};
use glaze_tweaks::{
    app_routing,
    undo::{Store, Undo, Value, Write},
    windows_apps::{lock, package_folder},
};
use serde::Serialize;
use std::{os::windows::fs::MetadataExt, path::Path, time::Duration};
use windows::{
    ApplicationModel::{Package, PackageSignatureKind},
    Management::Deployment::{DeploymentOptions, DeploymentResult, PackageManager, PackageTypes},
    Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT,
    core::HSTRING,
};

#[derive(Clone, Copy, Debug, Serialize)]
pub struct App {
    pub name: &'static str,
    pub family: &'static str,
    pub replacement: Option<&'static str>,
    #[serde(skip)]
    files: &'static [&'static str],
}

const NOTEPAD: &str = "Microsoft.WindowsNotepad_8wekyb3d8bbwe";

pub const APPS: &[App] = &[
    App { name: "Calculator", family: "Microsoft.WindowsCalculator_8wekyb3d8bbwe", replacement: Some("Calculator"), files: &["calculatorapp.exe"] },
    App { name: "Notepad", family: NOTEPAD, replacement: Some("Notes"), files: &["notepad.exe"] },
    App { name: "Photos", family: "Microsoft.Windows.Photos_8wekyb3d8bbwe", replacement: Some("Photos"), files: &["photos.exe", "microsoft.photos.exe"] },
    App { name: "Media Player", family: "Microsoft.ZuneMusic_8wekyb3d8bbwe", replacement: Some("Media"), files: &["microsoft.media.player.exe", "music.ui.exe"] },
    App { name: "Clock", family: "Microsoft.WindowsAlarms_8wekyb3d8bbwe", replacement: Some("Clock"), files: &["time.exe"] },
    App { name: "Snipping Tool", family: "Microsoft.ScreenSketch_8wekyb3d8bbwe", replacement: Some("Capture"), files: &["snippingtool.exe"] },
    App { name: "Clipchamp", family: "Clipchamp.Clipchamp_yxz26nhyzhsrt", replacement: None, files: &["clipchamp.exe"] },
    App { name: "News", family: "Microsoft.BingNews_8wekyb3d8bbwe", replacement: None, files: &[] },
    App { name: "Weather", family: "Microsoft.BingWeather_8wekyb3d8bbwe", replacement: None, files: &[] },
    App { name: "Solitaire", family: "Microsoft.MicrosoftSolitaireCollection_8wekyb3d8bbwe", replacement: None, files: &["solitaire.exe"] },
    App { name: "Feedback Hub", family: "Microsoft.WindowsFeedbackHub_8wekyb3d8bbwe", replacement: None, files: &[] },
    App { name: "Get Help", family: "Microsoft.GetHelp_8wekyb3d8bbwe", replacement: None, files: &["gethelp.exe"] },
    App { name: "Quick Assist", family: "MicrosoftCorporationII.QuickAssist_8wekyb3d8bbwe", replacement: None, files: &["quickassist.exe"] },
];

pub fn allowed(family: &str) -> Option<App> {
    APPS.iter().find(|app| app.family.eq_ignore_ascii_case(family)).copied()
}

pub fn eligible(package: &Package) -> windows::core::Result<bool> {
    Ok(package.SignatureKind()? == PackageSignatureKind::Store && !package.IsFramework()?
        && !package.IsResourcePackage()? && !package.IsBundle()? && !package.IsOptional()?
        && !package.IsDevelopmentMode()?)
}

/// Installed package files, excluding user data. Never follow a junction outside the package.
fn bytes(dir: &Path) -> std::io::Result<u64> {
    let mut sum = 0;
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let info = entry.metadata()?;
        if info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            continue;
        }
        sum += if info.is_dir() { bytes(&entry.path())? } else { info.len() };
    }
    Ok(sum)
}

#[derive(Clone, Serialize)]
pub struct Item {
    #[serde(flatten)]
    pub app: App,
    pub full: Option<String>,
    pub file_bytes: Option<u64>,
    pub cost: Cost,
    pub protected: bool,
    pub needs_editor: bool,
    pub pending: bool,
    pub store: String,
}

impl App {
    pub fn item(self, package: Option<&Package>, now: &Snapshot) -> Result<Item> {
        let full = package.map(|p| p.Id()?.FullName()).transpose()?.map(|s| s.to_string());
        let file_bytes = package.and_then(|p| {
            let dir = p.InstalledPath().ok()?.to_string();
            let dir = Path::new(&dir);
            dir.is_absolute().then(|| bytes(dir).ok()).flatten()
        });
        Ok(Item {
            app: self, full, file_bytes, cost: now.cost(self.family, self.files),
            protected: package.is_some_and(|p| !eligible(p).unwrap_or(false)),
            needs_editor: self.family == NOTEPAD && app_routing::text_editor().is_none(),
            pending: journal(self)?.pending(),
            store: format!("ms-windows-store://pdp/?PFN={}", self.family),
        })
    }

    pub fn warning(self) -> String {
        let extra = match self.family {
            NOTEPAD => " Save your tabs. Your editor will open .txt files.",
            "Microsoft.WindowsAlarms_8wekyb3d8bbwe" => " Its alarms and timers will stop.",
            "Microsoft.ScreenSketch_8wekyb3d8bbwe" => " Windows screen capture shortcuts may stop working.",
            _ => "",
        };
        format!("Your account only. Local app data may be lost.{extra} Get it back from the Store.")
    }
}

const KEY: &str = "@glaze/windows-app";
const REMOVED: Value = Value::Dword(0);

fn journal(app: App) -> Result<Undo<Registration>> {
    let path = package_folder()?.join(format!("{}.json", app.family));
    Ok(Undo::new(Registration { app, approved: None }, path, Duration::ZERO))
}

fn checked(result: DeploymentResult) -> Result<()> {
    let code = result.ExtendedErrorCode()?;
    ensure!(code.is_ok(), "Windows could not finish ({code}): {}", result.ErrorText()?);
    Ok(())
}

struct Registration {
    app: App,
    /// Only a freshly confirmed operation gets a removal target. Restore never has one.
    approved: Option<String>,
}

impl Registration {
    fn current(&self) -> Result<Option<Package>> {
        let packages = PackageManager::new()?.FindPackagesByUserSecurityIdPackageFamilyNameWithPackageTypes(
            &HSTRING::new(), &self.app.family.into(), PackageTypes::Main)?;
        let mut packages = packages.into_iter();
        let one = packages.next();
        ensure!(packages.next().is_none(), "Windows lists several versions. Check Installed apps.");
        Ok(one)
    }
}

impl Store for Registration {
    fn read(&self, key: &str, name: &str) -> Result<Option<Value>> {
        ensure!(key == KEY && name == self.app.family, "Unexpected Windows app journal.");
        Ok(Some(match self.current()? {
            Some(p) => Value::String(p.Id()?.FullName()?.to_string()),
            None => REMOVED,
        }))
    }

    fn write(&mut self, key: &str, name: &str, value: &Value) -> Result<()> {
        ensure!(key == KEY && name == self.app.family, "Unexpected Windows app journal.");
        let manager = PackageManager::new()?;
        match value {
            &REMOVED => {
                let full = self.approved.take().context("Removal needs confirmation.")?;
                let p = self.current()?.context("This app is no longer installed.")?;
                ensure!(p.Id()?.FullName()? == full.as_str() && eligible(&p)?, "This app changed. Refresh first.");
                ensure!(self.app.family != NOTEPAD || app_routing::text_editor().is_some(),
                    "Choose Glaze Notes or another editor for .txt in Default apps first.");
                ensure!(Snapshot::read()?.cost(self.app.family, self.app.files).processes == 0,
                    "Close {} and try again.", self.app.name);
                checked(manager.RemovePackageAsync(&full.into())?.join()?)
            }
            Value::String(_) => {
                if self.current()?.is_none() {
                    // Bind the target to the compiled allow list, never a path from the journal.
                    let result = manager.RegisterPackageByFamilyNameAndOptionalPackagesAsync(
                        &self.app.family.into(), None, DeploymentOptions::None, None, None,
                    )?.join()?;
                    checked(result)?;
                    ensure!(self.current()?.is_some(), "The package is no longer on this PC.");
                }
                Ok(())
            }
            _ => bail!("Unexpected Windows app journal."),
        }
    }
    fn first_missing(&self, _: &str) -> Result<Option<String>> { Ok(None) }
    fn delete_if_empty(&mut self, _: &str) -> Result<()> { Ok(()) }
    fn delete(&mut self, _: &str, _: &str) -> Result<()> { bail!("Unexpected Windows app journal.") }
}

fn unregister<S: Store>(undo: &mut Undo<S>, app: App, full: String) -> Result<()> {
    undo.apply_if_unchanged(Write { key: KEY, name: app.family, value: REMOVED }, Some(Value::String(full)))
}

pub fn remove(app: App, full: String) -> Result<()> {
    let _lock = lock()?;
    let mut old = journal(app)?;
    if old.pending() {
        // A manual reinstall supersedes the previous removal.
        ensure!(Registration { app, approved: None }.current()?.is_some(), "Already removed.");
        old.restore_if_unchanged()?;
    }
    let path = package_folder()?.join(format!("{}.json", app.family));
    let mut undo = Undo::new(Registration { app, approved: Some(full.clone()) }, path, Duration::ZERO);
    unregister(&mut undo, app, full)
}

pub fn restore(app: App) -> Result<bool> {
    let _lock = lock()?;
    restore_locked(app)
}

fn restore_locked(app: App) -> Result<bool> {
    journal(app)?.restore_if_unchanged()
        .with_context(|| format!("Get {} from the Store, then try again.", app.name))
}

pub fn restore_all() -> Result<()> {
    let _lock = lock()?;
    let dir = package_folder()?;
    if !dir.try_exists()? {
        return Ok(());
    }
    let mut errors = Vec::new();
    for &app in APPS {
        if let Err(e) = restore_locked(app) {
            errors.push(format!("{e:#}"));
        } else {
            // An interrupted atomic save can leave a temp file alongside the durable journal.
            let temp = dir.join(format!("{}.json.tmp", app.family));
            if temp.try_exists()? {
                std::fs::remove_file(temp)?;
            }
        }
    }
    ensure!(errors.is_empty(), "{}", errors.join("\n"));
    ensure!(std::fs::read_dir(dir)?.next().is_none(), "An app journal could not be read.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};

    #[derive(Clone)]
    struct Fake(Rc<RefCell<Value>>);
    impl Store for Fake {
        fn read(&self, _: &str, _: &str) -> Result<Option<Value>> { Ok(Some(self.0.borrow().clone())) }
        fn write(&mut self, _: &str, _: &str, v: &Value) -> Result<()> { self.0.replace(v.clone()); Ok(()) }
        fn first_missing(&self, _: &str) -> Result<Option<String>> { Ok(None) }
        fn delete_if_empty(&mut self, _: &str) -> Result<()> { unreachable!() }
        fn delete(&mut self, _: &str, _: &str) -> Result<()> { unreachable!() }
    }

    #[test]
    fn only_exact_families_and_confirmed_versions_and_later_reinstalls_win() -> Result<()> {
        for family in ["Microsoft.WindowsStore_8wekyb3d8bbwe", "Microsoft.WindowsNotepad_abc", "Microsoft.WindowsCalculator"] {
            assert!(allowed(family).is_none());
        }
        let app = allowed(NOTEPAD).unwrap();
        let fake = Fake(Rc::new(RefCell::new(Value::String("v1".into()))));
        let file = std::env::temp_dir().join(format!("glaze-app-test-{}.json", std::process::id()));
        let mut undo = Undo::new(fake.clone(), file, Duration::ZERO);
        assert!(unregister(&mut undo, app, "old".into()).is_err());
        unregister(&mut undo, app, "v1".into())?;
        assert_eq!(*fake.0.borrow(), REMOVED);
        assert!(undo.restore_if_unchanged()?);
        assert_eq!(*fake.0.borrow(), Value::String("v1".into()));
        unregister(&mut undo, app, "v1".into())?;
        fake.0.replace(Value::String("v2".into()));
        assert!(!undo.restore_if_unchanged()?);
        assert_eq!(*fake.0.borrow(), Value::String("v2".into()));
        Ok(())
    }
}
