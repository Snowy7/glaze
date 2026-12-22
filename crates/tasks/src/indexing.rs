//! The original Task Manager's reversible, one-folder indexing preference.
use crate::sample::Owned;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
};
use windows::{
    Win32::{Foundation::*, Storage::FileSystem::*, System::Threading::*},
    core::{HSTRING, w},
};

#[derive(Serialize, Deserialize, Debug)]
#[serde(rename_all = "PascalCase")]
pub struct Plan {
    pub folder: PathBuf,
    pub ids: BTreeMap<String, String>,
    pub bytes: u64,
    #[serde(skip)]
    original: Option<Vec<u8>>,
}
const EXCLUDE: u32 = FILE_ATTRIBUTE_NOT_CONTENT_INDEXED.0;
const SKIP: u32 = FILE_ATTRIBUTE_SYSTEM.0
    | FILE_ATTRIBUTE_OFFLINE.0
    | FILE_ATTRIBUTE_REPARSE_POINT.0
    | FILE_ATTRIBUTE_TEMPORARY.0;

pub fn journal() -> Result<PathBuf> {
    Ok(
        PathBuf::from(std::env::var_os("LOCALAPPDATA").context("Local app data unavailable")?)
            .join("glaze/performance/indexing.json"),
    )
}
fn check(folder: &Path) -> Result<()> {
    ensure!(
        folder.is_absolute()
            && folder.parent().is_some()
            && folder
                .components()
                .all(|p| !matches!(p, std::path::Component::ParentDir)),
        "Choose a local folder"
    );
    let root = folder.ancestors().last().unwrap();
    ensure!(
        // SAFETY: terminated root path, queried only.
        unsafe { GetDriveTypeW(&HSTRING::from(root)) } == 3,
        "Choose a folder on a fixed drive"
    );
    let win = glaze_app::files::known(&windows::Win32::UI::Shell::FOLDERID_Windows)
        .context("Windows folder unavailable")?
        .canonicalize()?;
    for dir in folder.ancestors().take_while(|d| d.parent().is_some()) {
        let meta = fs::symlink_metadata(dir)?;
        ensure!(
            meta.is_dir()
                && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0
                && !dir
                    .canonicalize()?
                    .as_os_str()
                    .eq_ignore_ascii_case(win.as_os_str()),
            "Choose a folder outside Windows and linked folders"
        );
    }
    Ok(())
}
fn open(path: &Path, write: bool) -> windows::core::Result<(Owned, BY_HANDLE_FILE_INFORMATION)> {
    // SAFETY: open the entry itself, not a link target. No delete sharing during the update.
    unsafe {
        let h = Owned(CreateFileW(
            &HSTRING::from(path),
            if write { 0x180 } else { 0x80 },
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            None,
        )?);
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        GetFileInformationByHandle(h.0, &mut info)?;
        Ok((h, info))
    }
}
fn identity(f: &BY_HANDLE_FILE_INFORMATION) -> String {
    // COM FILETIME fields in the C# journal were signed.
    format!(
        "{}-{}-{}-{}-{}",
        f.dwVolumeSerialNumber,
        f.nFileIndexHigh,
        f.nFileIndexLow,
        f.ftCreationTime.dwHighDateTime as i32,
        f.ftCreationTime.dwLowDateTime as i32
    )
}
fn eligible(f: &BY_HANDLE_FILE_INFORMATION, folder: bool) -> bool {
    f.dwFileAttributes & SKIP == 0
        && (f.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0) == folder
        && (folder || f.nNumberOfLinks == 1)
}
pub fn review(folder: PathBuf) -> Result<Plan> {
    check(&folder)?;
    let mut plan = Plan {
        folder,
        ids: BTreeMap::new(),
        bytes: 0,
        original: None,
    };
    let (_, dir) = open(&plan.folder, false)?;
    if eligible(&dir, true) && dir.dwFileAttributes & EXCLUDE == 0 {
        plan.ids.insert(String::new(), identity(&dir));
    }
    let mut seen = 0;
    for file in fs::read_dir(&plan.folder)? {
        let file = file?;
        if !file.file_type()?.is_file() {
            continue;
        }
        seen += 1;
        ensure!(seen <= 2048, "Choose a folder with at most 2,048 files");
        let (_, info) = open(&file.path(), false)?;
        if !eligible(&info, false) || info.dwFileAttributes & EXCLUDE != 0 {
            continue;
        }
        let name = file
            .file_name()
            .into_string()
            .map_err(|_| anyhow::anyhow!("File name unavailable"))?;
        plan.ids.insert(name, identity(&info));
        plan.bytes += (info.nFileSizeHigh as u64) << 32 | info.nFileSizeLow as u64;
    }
    ensure!(!plan.ids.is_empty(), "No eligible files or folders");
    Ok(plan)
}

impl Plan {
    pub fn read(journal: &Path) -> Result<Self> {
        let bytes = fs::read(journal)?;
        let mut plan: Plan =
            serde_json::from_slice(bytes.strip_prefix(&[239, 187, 191]).unwrap_or(&bytes))?;
        plan.original = Some(bytes);
        Ok(plan)
    }
    pub fn restoring(&self) -> bool {
        self.original.is_some()
    }
    fn set(&self, exclude: bool) -> Result<()> {
        check(&self.folder)?;
        ensure!(
            self.ids.len() <= 2049
                && self
                    .ids
                    .keys()
                    .all(|name| !matches!(name.as_str(), "." | "..")
                        && !name.contains(['\\', '/', ':', '\0'])),
            "Invalid index history entry"
        );
        for (leaf, id) in &self.ids {
            let path = if leaf.is_empty() {
                self.folder.clone()
            } else {
                self.folder.join(leaf)
            };
            let (h, info) = match open(&path, true) {
                Err(e)
                    if !exclude
                        && [ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND]
                            .iter()
                            .any(|c| c.to_hresult() == e.code()) =>
                {
                    continue;
                }
                other => other?,
            };
            if !eligible(&info, leaf.is_empty()) || identity(&info) != *id {
                ensure!(!exclude, "Folder changed. Review it again.");
                continue;
            }
            if (info.dwFileAttributes & EXCLUDE != 0) == exclude {
                continue;
            }
            let flags = (info.dwFileAttributes ^ EXCLUDE)
                & !(FILE_ATTRIBUTE_DIRECTORY.0 | FILE_ATTRIBUTE_NORMAL.0);
            let change = FILE_BASIC_INFO {
                FileAttributes: if flags == 0 {
                    FILE_ATTRIBUTE_NORMAL.0
                } else {
                    flags
                },
                ..Default::default()
            };
            // SAFETY: update through the same handle used to verify identity above.
            unsafe {
                SetFileInformationByHandle(
                    h.0,
                    FileBasicInfo,
                    (&raw const change).cast(),
                    size_of_val(&change) as u32,
                )?;
            }
        }
        Ok(())
    }
    pub fn apply(&self, journal: &Path) -> Result<()> {
        // SAFETY: the named mutex serializes changes with older Glaze versions as well.
        let gate = unsafe {
            Owned(CreateMutexW(
                None,
                false,
                w!(r"Local\Glaze.Performance.Indexing"),
            )?)
        };
        ensure!(
            matches!(
                // SAFETY: live mutex, acquired and released on this worker.
                unsafe { WaitForSingleObject(gate.0, 0) },
                WAIT_OBJECT_0 | WAIT_ABANDONED
            ),
            "Another index change is in progress"
        );
        let result = self.change(journal);
        // SAFETY: the wait succeeded.
        unsafe {
            ReleaseMutex(gate.0)?;
        }
        result
    }
    fn change(&self, journal: &Path) -> Result<()> {
        if let Some(bytes) = &self.original {
            ensure!(
                &fs::read(journal)? == bytes,
                "Index history changed. Review again."
            );
            self.set(false)
                .context("Restore incomplete. Close busy files and retry.")?;
            fs::remove_file(journal)?;
        } else {
            fs::create_dir_all(journal.parent().context("Missing history folder")?)?;
            let pending = journal.with_extension(format!("{}.tmp", std::process::id()));
            let mut file = fs::File::create_new(&pending)?;
            let publish = (|| -> Result<()> {
                file.write_all(&serde_json::to_vec(self)?)?;
                file.sync_all()?;
                drop(file);
                // MoveFileW won't replace another outstanding journal.
                // SAFETY: both paths live through the call.
                unsafe {
                    MoveFileW(&HSTRING::from(pending.as_path()), &HSTRING::from(journal))?;
                }
                Ok(())
            })();
            if let Err(e) = publish {
                let _ = fs::remove_file(&pending);
                return Err(e);
            }
            if let Err(e) = self.set(true) {
                self.set(false)
                    .context("Restore the partial change from index history")?;
                fs::remove_file(journal)?;
                return Err(e);
            }
        }
        Ok(())
    }
}

#[test]
fn journal_preserves_exclusions_and_replacements() -> Result<()> {
    // An elevated session's temporary folder is inside Windows, which is refused.
    let base = std::env::current_exe()?.with_file_name(format!("glaze-tasks-test-{}", std::process::id()));
    fs::create_dir(&base)?;
    let folder = base.join("cache");
    fs::create_dir_all(&folder)?;
    let file = folder.join("file");
    let old = folder.join("old");
    let kept = folder.join("kept");
    for f in [&file, &old, &kept] {
        fs::write(f, b"test")?;
        // SAFETY: build directories can pass down an indexing exclusion. Start with ordinary test files.
        unsafe {
            SetFileAttributesW(&HSTRING::from(f.as_path()), FILE_ATTRIBUTE_NORMAL)?;
        }
    }
    // SAFETY: disposable test file.
    unsafe {
        SetFileAttributesW(
            &HSTRING::from(kept.as_path()),
            FILE_ATTRIBUTE_NOT_CONTENT_INDEXED,
        )?;
    }
    let plan = review(folder.clone())?;
    assert!(!plan.ids.contains_key("kept"));
    let journal = base.join("indexing.json");
    plan.apply(&journal)?;
    let excluded = |p: &Path| fs::metadata(p).unwrap().file_attributes() & EXCLUDE != 0;
    assert!(excluded(&file));
    let undo = Plan::read(&journal)?;
    fs::rename(&old, folder.join("moved"))?;
    fs::write(&old, b"new")?;
    // SAFETY: disposable test replacement.
    unsafe {
        SetFileAttributesW(
            &HSTRING::from(old.as_path()),
            FILE_ATTRIBUTE_NOT_CONTENT_INDEXED,
        )?;
    }
    let bytes = fs::read(&journal)?;
    fs::write(&journal, [bytes.as_slice(), b" "].concat())?;
    assert!(undo.apply(&journal).is_err());
    Plan::read(&journal)?.apply(&journal)?;
    assert!(!excluded(&file) && excluded(&kept) && excluded(&old) && !journal.exists());
    fs::remove_dir_all(base)?;
    Ok(())
}
