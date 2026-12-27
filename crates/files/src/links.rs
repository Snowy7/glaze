//! Shortcuts to files, folders and drives, made where they are dropped or pasted.

use crate::shell::{self, Operation};
use anyhow::{Context, Result};
use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};
use windows::{
    Win32::{
        Foundation::{E_ACCESSDENIED, HWND},
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree, IPersistFile},
        UI::Shell::{IShellLinkW, SHGetIDListFromObject, SIGDN_NORMALDISPLAY, ShellLink},
    },
    core::{Error, HSTRING, Interface},
};

const ENDING: &str = " - Shortcut";

/// Each item with its shortcut in that folder, under a name nothing there has yet.
pub fn planned(items: &[String], folder: &Path) -> Vec<(String, PathBuf)> {
    let mut used = HashSet::new();
    let planned = items.iter().map(|item| {
        let base = base(item);
        let taken = |name: &str| used.contains(&name.to_lowercase()) || folder.join(name).symlink_metadata().is_ok();
        let name = glaze_desktop::desktop_view::unique_name(&base, ".lnk", taken);
        used.insert(name.to_lowercase());
        (item.clone(), folder.join(name))
    });
    planned.collect()
}

fn is_link(path: &Path) -> bool {
    path.extension().is_some_and(|kind| kind.eq_ignore_ascii_case("lnk"))
}

/// What a shortcut to it is called, as Windows calls it.
fn base(item: &str) -> String {
    let path = Path::new(item);
    let name = match (path.file_name(), path.file_stem()) {
        (Some(_), Some(stem)) if is_link(path) || path.extension().is_some_and(|kind| kind.eq_ignore_ascii_case("exe")) => {
            stem.to_string_lossy().into_owned()
        }
        (Some(name), _) if path.is_absolute() => name.to_string_lossy().into_owned(),
        // A drive or a share, or something that is no file at all.
        _ if path.is_absolute() => item.trim_end_matches('\\').rsplit('\\').next().unwrap_or_default().to_owned(),
        _ => shell::item(item).and_then(|item| shell::display(&item, SIGDN_NORMALDISPLAY)).unwrap_or_else(|_| "Item".into()),
    };
    let name: String = name.chars().filter(|c| !r#"\/:*?"<>|"#.contains(*c)).collect();
    if name.ends_with(ENDING) { name } else { name + ENDING }
}

/// Where only an administrator may write, Windows asks for one.
pub fn make(items: &[String], folder: &str, owner: HWND) -> Result<()> {
    let aside = std::env::temp_dir().join(format!("glaze-shortcuts-{}", std::process::id()));
    let mut refused = Vec::new();
    for (item, link) in planned(items, Path::new(folder)) {
        match write(&item, &link) {
            Err(error) if error.downcast_ref::<Error>().is_some_and(|error| error.code() == E_ACCESSDENIED) => {
                std::fs::create_dir_all(&aside)?;
                let made = aside.join(link.file_name().context("a shortcut without a name")?);
                write(&item, &made)?;
                refused.push(made.to_string_lossy().into_owned());
            }
            done => done.with_context(|| format!("No shortcut to {item} can be made there"))?,
        }
    }
    if refused.is_empty() {
        return Ok(());
    }
    let moved = shell::operate_with_dialog(Operation::Copy { paths: refused, destination: folder.into(), moving: true }, owner, None);
    let _ = std::fs::remove_dir_all(&aside);
    moved
}

/// A shortcut to a shortcut would lead nowhere useful, so that one is copied.
fn write(item: &str, link: &Path) -> Result<()> {
    let path = Path::new(item);
    if is_link(path) {
        std::fs::copy(path, link).map_err(Error::from)?;
        return Ok(());
    }
    // SAFETY: COM objects of this thread's apartment; the ID list is freed once, after its copy.
    unsafe {
        let target = shell::item(item)?;
        let shortcut: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        let list = SHGetIDListFromObject(&target)?;
        let set = shortcut.SetIDList(list);
        CoTaskMemFree(Some(list.cast()));
        set?;
        if path.is_file()
            && let Some(folder) = path.parent()
        {
            shortcut.SetWorkingDirectory(&HSTRING::from(folder))?;
        }
        shortcut.cast::<IPersistFile>()?.Save(&HSTRING::from(link), true)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_get_free_names_and_lead_to_their_items() -> Result<()> {
        use windows::Win32::System::Com::STGM_READ;
        let _sta = shell::Apartment::new()?;
        let root = std::env::temp_dir().join(format!("glaze-links-{}", std::process::id()));
        std::fs::create_dir_all(root.join("Trips"))?;
        std::fs::write(root.join("plan.txt"), "plan")?;
        std::fs::write(root.join("Tool.exe"), "")?;
        let path = |name: &str| root.join(name).to_string_lossy().into_owned();
        let items = [path("plan.txt"), path("Trips"), path("Tool.exe"), r"C:\".into()];
        let names = |items: &[String]| -> Vec<String> {
            planned(items, &root).iter().map(|(_, link)| link.file_name().unwrap().to_string_lossy().into_owned()).collect()
        };
        assert_eq!(names(&items), ["plan.txt - Shortcut.lnk", "Trips - Shortcut.lnk", "Tool - Shortcut.lnk", "C - Shortcut.lnk"]);

        make(&items, &root.to_string_lossy(), HWND::default())?;
        let target = |name: &str| -> Result<String> {
            let mut path = [0u16; 512];
            // SAFETY: COM calls of this apartment; the buffer outlives the call.
            unsafe {
                let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
                link.cast::<IPersistFile>()?.Load(&HSTRING::from(root.join(name).as_path()), STGM_READ)?;
                link.GetPath(&mut path, std::ptr::null_mut(), 0)?;
            }
            Ok(String::from_utf16_lossy(&path).trim_end_matches('\0').to_owned())
        };
        assert!(target("plan.txt - Shortcut.lnk")?.ends_with(r"\plan.txt"));
        assert!(target("Trips - Shortcut.lnk")?.ends_with(r"\Trips"));
        assert_eq!(target("C - Shortcut.lnk")?, r"C:\");

        // Once more, and a shortcut to a shortcut is another one to the same place.
        assert_eq!(names(&items[..1]), ["plan.txt - Shortcut (2).lnk"]);
        make(&[path("plan.txt - Shortcut.lnk")], &root.to_string_lossy(), HWND::default())?;
        assert!(target("plan.txt - Shortcut (2).lnk")?.ends_with(r"\plan.txt"));
        std::fs::remove_dir_all(&root)?;
        Ok(())
    }
}
