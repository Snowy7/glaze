//! Storage never falls back to permanent deletion. Keep Windows' exact recycled item IDs
//! in memory for Undo, so an older copy with the same name can never be restored instead.
use crate::{shell, storage::data};
use anyhow::{Context, Result, ensure};
use std::{
    path::Path,
    sync::{Arc, Mutex},
};
use windows::{
    Win32::{
        Foundation::{E_ABORT, HWND},
        System::Com::*,
        UI::Shell::*,
    },
    core::{HRESULT, HSTRING, PCWSTR, Ref, implement},
};

#[derive(Clone)]
pub struct Receipt {
    pub path: String,
    pub size: u64,
    id: Vec<u8>,
}

impl Receipt {
    /// Kept on disk for an agent's `undo_change`, after this process ended.
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({"path": self.path, "size": self.size, "id": glaze_agent::base64(&self.id)})
    }

    pub fn from_json(value: &serde_json::Value) -> Result<Self> {
        let text = |key: &str| value[key].as_str().context("Unreadable receipt");
        let id = glaze_agent::from_base64(text("id")?)?;
        ensure!(whole(&id), "Unreadable receipt");
        Ok(Self {
            path: text("path")?.into(),
            size: value["size"].as_u64().unwrap_or(0),
            id,
        })
    }
}

/// Whether the bytes are an item list to its end: each part says its length, and a zero ends it.
fn whole(mut id: &[u8]) -> bool {
    while let [low, high, ..] = *id {
        match usize::from(u16::from_le_bytes([low, high])) {
            0 => return id.len() == 2,
            1 => return false,
            length => match id.get(length..) {
                Some(rest) => id = rest,
                None => return false,
            },
        }
    }
    false
}

/// One of the person's own wallpapers, which the guard keeps with the rest of Glaze's files.
pub fn own_wallpaper(path: &Path) -> Result<()> {
    let themes = glaze_config::user_themes_dir()?;
    ensure!(
        path.parent() == Some(themes.as_path()) && path.is_dir(),
        "{} is not one of your wallpapers",
        path.display()
    );
    Ok(())
}

#[implement(IFileOperationProgressSink)]
struct Sink {
    path: String,
    size: u64,
    restored: Option<crate::trash::Original>,
    receipts: Arc<Mutex<Vec<Receipt>>>,
}
#[allow(non_snake_case)]
impl IFileOperationProgressSink_Impl for Sink_Impl {
    fn PreDeleteItem(&self, flags: u32, _: Ref<IShellItem>) -> windows_core::Result<()> {
        if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 == 0
            || self.restored.as_ref().is_some_and(|item| !item.unchanged())
        {
            return Err(E_ABORT.into());
        }
        Ok(())
    }
    fn PostDeleteItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        hr: HRESULT,
        new: Ref<IShellItem>,
    ) -> windows_core::Result<()> {
        hr.ok()?;
        let new = new.ok()?;
        // SAFETY: copy the shell's terminated PIDL before freeing its task allocation.
        let id = unsafe {
            let p = SHGetIDListFromObject(new)?;
            let bytes =
                std::slice::from_raw_parts(p.cast::<u8>(), ILGetSize(Some(p)) as usize).to_vec();
            CoTaskMemFree(Some(p.cast()));
            bytes
        };
        self.receipts.lock().unwrap().push(Receipt {
            path: self.path.clone(),
            size: self.size,
            id,
        });
        Ok(())
    }
    fn StartOperations(&self) -> windows_core::Result<()> {
        Ok(())
    }
    fn FinishOperations(&self, _: HRESULT) -> windows_core::Result<()> {
        Ok(())
    }
    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> windows_core::Result<()> {
        Ok(())
    }
    fn PostRenameItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> windows_core::Result<()> {
        Ok(())
    }
    fn PreMoveItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
    ) -> windows_core::Result<()> {
        Ok(())
    }
    fn PostMoveItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> windows_core::Result<()> {
        Ok(())
    }
    fn PreCopyItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
    ) -> windows_core::Result<()> {
        Ok(())
    }
    fn PostCopyItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> windows_core::Result<()> {
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> windows_core::Result<()> {
        Ok(())
    }
    fn PostNewItem(
        &self,
        _: u32,
        _: Ref<IShellItem>,
        _: &PCWSTR,
        _: &PCWSTR,
        _: u32,
        _: HRESULT,
        _: Ref<IShellItem>,
    ) -> windows_core::Result<()> {
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> windows_core::Result<()> {
        Ok(())
    }
    fn ResetTimer(&self) -> windows_core::Result<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> windows_core::Result<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> windows_core::Result<()> {
        Ok(())
    }
}

pub enum Work {
    Recycle(Vec<glaze_index::Hit>),
    /// The same for Studio's wallpapers ([`own_wallpaper`]), and nothing else.
    Wallpapers(Vec<glaze_index::Hit>),
    Undo(Vec<Receipt>),
    Redo(Vec<crate::trash::Original>),
    Empty,
}

pub fn run(owner: HWND, work: Work, receipts: Arc<Mutex<Vec<Receipt>>>) -> Result<()> {
    let _apt = shell::Apartment::new()?;
    // SAFETY: all shell objects are created, used and released in this STA. Windows
    // owns confirmation and conflict prompts; the bin is never emptied silently.
    unsafe {
        let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
        op.SetOwnerWindow(owner)?;
        op.SetOperationFlags(FOF_ALLOWUNDO | FOFX_ADDUNDORECORD | FOFX_RECYCLEONDELETE)?;
        match work {
            Work::Empty => return Ok(SHEmptyRecycleBinW(Some(owner), PCWSTR::null(), 0)?),
            Work::Recycle(_) | Work::Wallpapers(_) => {
                let (items, guard) = match work {
                    Work::Recycle(items) => (items, Some(data::Guard::current())),
                    Work::Wallpapers(items) => (items, None),
                    _ => unreachable!(),
                };
                for h in items {
                    let path = Path::new(&h.path);
                    data::plain(path)?;
                    match &guard {
                        Some(guard) => {
                            if let Some(reason) = guard.reason(&h.path) {
                                anyhow::bail!("{reason} · {}", h.name);
                            }
                        }
                        None => own_wallpaper(path)?,
                    }
                    let meta = std::fs::symlink_metadata(path)?;
                    ensure!(
                        !h.excluded
                            && !h.size_unknown
                            && meta.is_dir() == h.directory
                            && (h.directory
                                || (meta.len() == h.size
                                    && data::seconds(meta.modified()?) == h.modified)),
                        "{} changed. Measure again before recycling.",
                        h.name
                    );
                    let item = shell::item(&h.path)?;
                    let sink: IFileOperationProgressSink = Sink {
                        path: h.path,
                        size: h.size,
                        restored: None,
                        receipts: receipts.clone(),
                    }
                    .into();
                    op.DeleteItem(&item, &sink)?;
                }
            }
            Work::Redo(items) => {
                // Check the whole selection now and each item again when the shell reaches it.
                for item in items {
                    ensure!(item.unchanged(), "A restored item changed. Select it again to delete it.");
                    let source = shell::item(&item.path)?;
                    let sink: IFileOperationProgressSink = Sink {
                        path: item.path.clone(),
                        size: item.size,
                        restored: Some(item),
                        receipts: receipts.clone(),
                    }.into();
                    op.DeleteItem(&source, &sink)?;
                }
            }
            Work::Undo(items) => {
                for r in items {
                    let path = Path::new(&r.path);
                    let parent = path.parent().context("Original folder missing")?;
                    data::plain(parent)?;
                    ensure!(!path.try_exists()?, "The original name is already in use");
                    let recycled: IShellItem = SHCreateItemFromIDList(r.id.as_ptr().cast())?;
                    op.MoveItem(
                        &recycled,
                        &shell::item(parent.to_str().context("Invalid folder")?)?,
                        &HSTRING::from(path.file_name().context("Missing name")?),
                        None,
                    )?;
                }
            }
        }
        op.PerformOperations()?;
        ensure!(
            !op.GetAnyOperationsAborted()?.as_bool(),
            "Stopped. Check the Recycle Bin for moved items."
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn hit(path: &Path, size: u64) -> Result<glaze_index::Hit> {
        let meta = fs::metadata(path)?;
        Ok(glaze_index::Hit {
            name: path.file_name().unwrap().to_string_lossy().into(),
            path: path.to_string_lossy().into(),
            directory: meta.is_dir(),
            size,
            files: 1,
            modified: data::seconds(meta.modified()?),
            size_unknown: false,
            excluded: false,
        })
    }

    /// The bin ends as it began: Undo takes the same items out of it again.
    #[test]
    #[ignore = "moves its own files through the real Recycle Bin"]
    fn recycled_items_come_back_as_they_were() -> Result<()> {
        let root = std::env::temp_dir().join(format!("glaze-recycle-{}", std::process::id()));
        let (file, folder) = (root.join("old film.mkv"), root.join("cache"));
        fs::create_dir_all(&folder)?;
        fs::write(&file, "film")?;
        fs::write(folder.join("part.tmp"), "part")?;
        let receipts = Arc::new(Mutex::new(Vec::new()));
        let recycle = |items| run(HWND::default(), Work::Recycle(items), receipts.clone());

        // One that changed since it was measured stops the lot before anything moves.
        ensure!(recycle(vec![hit(&folder, 4)?, hit(&file, 5)?]).is_err());
        ensure!(file.exists() && folder.exists() && receipts.lock().unwrap().is_empty());

        recycle(vec![hit(&file, 4)?, hit(&folder, 4)?])?;
        ensure!(!file.exists() && !folder.exists());
        let moved = receipts.lock().unwrap().clone();
        assert_eq!(moved.len(), 2);

        // Something new under the old name is never replaced.
        fs::write(&file, "another film")?;
        ensure!(run(HWND::default(), Work::Undo(moved.clone()), receipts.clone()).is_err());
        assert_eq!(fs::read_to_string(&file)?, "another film");
        fs::remove_file(&file)?;

        run(HWND::default(), Work::Undo(moved), receipts)?;
        assert_eq!(fs::read_to_string(&file)?, "film");
        assert_eq!(fs::read_to_string(folder.join("part.tmp"))?, "part");
        Ok(fs::remove_dir_all(&root)?)
    }
}
