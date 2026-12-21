//! What apps do with files besides reading them: known folders, the Recycle Bin, showing one in
//! its folder, and a free name beside another.
use anyhow::{Context, Result, ensure};
use std::path::{Path, PathBuf};
use windows::{
    Win32::{
        Foundation::HWND,
        System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree},
        UI::Shell::*,
    },
    core::{GUID, HSTRING},
};

/// A folder Windows knows by what it is for, wherever the person moved it.
pub fn known(folder: &GUID) -> Option<PathBuf> {
    // SAFETY: the shell's string is copied and freed once.
    unsafe {
        let name = SHGetKnownFolderPath(folder, KF_FLAG_DEFAULT, None).ok()?;
        let path = name.to_string().ok();
        CoTaskMemFree(Some(name.0.cast()));
        path.map(PathBuf::from).filter(|p| p.is_dir())
    }
}

/// Moves files to the Recycle Bin, with Windows' own prompts where it has any. Call it from
/// [`Window::modal`](crate::Window::modal). `false` when the person said no.
pub fn recycle(owner: HWND, paths: &[PathBuf]) -> Result<bool> {
    // SAFETY: the app's UI thread joined OLE; the items live through the operation.
    unsafe {
        let work: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        work.SetOwnerWindow(owner)?;
        work.SetOperationFlags(FOF_ALLOWUNDO | FOFX_ADDUNDORECORD | FOFX_RECYCLEONDELETE)?;
        for path in paths {
            let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path.as_path()), None)
                .with_context(|| path.display().to_string())?;
            work.DeleteItem(&item, None)?;
        }
        work.PerformOperations()?;
        Ok(!work.GetAnyOperationsAborted()?.as_bool())
    }
}

/// Opens the file's folder with the file selected.
pub fn reveal(path: &Path) -> Result<()> {
    let mut id = std::ptr::null_mut();
    // SAFETY: the item list lives through the call and is freed once, whatever it returned.
    unsafe {
        SHParseDisplayName(&HSTRING::from(path), None, &mut id, 0, None)?;
        let shown = SHOpenFolderAndSelectItems(id, None, 0);
        CoTaskMemFree(Some(id.cast()));
        shown?;
    }
    Ok(())
}

/// A name nothing has yet: `folder/stem.ending`, then `stem 2`, `stem 3`…
pub fn free_name(folder: &Path, stem: &str, ending: &str) -> Result<PathBuf> {
    let first = folder.join(format!("{stem}.{ending}"));
    if !first.exists() {
        return Ok(first);
    }
    let free = (2..10_000)
        .map(|n| folder.join(format!("{stem} {n}.{ending}")))
        .find(|path| !path.exists());
    ensure!(free.is_some(), "{} has too many copies", folder.display());
    Ok(free.unwrap_or(first))
}

/// A size as people say it: 912 KB, 3.4 MB.
pub fn size(bytes: u64) -> String {
    let mut value = bytes as f64;
    let mut unit = "bytes";
    for next in ["KB", "MB", "GB", "TB"] {
        if value < 1000.0 {
            break;
        }
        value /= 1024.0;
        unit = next;
    }
    if unit == "bytes" || value >= 100.0 {
        format!("{value:.0} {unit}")
    } else {
        format!("{value:.1} {unit}")
    }
}

#[test]
fn a_copy_never_takes_a_name_in_use() -> Result<()> {
    let folder = std::env::temp_dir().join(format!("glaze-names-{}", std::process::id()));
    std::fs::create_dir_all(&folder)?;
    assert_eq!(free_name(&folder, "a", "png")?, folder.join("a.png"));
    std::fs::write(folder.join("a.png"), b"")?;
    std::fs::write(folder.join("a 2.png"), b"")?;
    assert_eq!(free_name(&folder, "a", "png")?, folder.join("a 3.png"));
    std::fs::remove_dir_all(folder)?;
    assert_eq!((size(912), size(1536), size(250 << 20)), ("912 bytes".into(), "1.5 KB".into(), "250 MB".into()));
    Ok(())
}
