//! The Recycle Bin as a folder: what is in it, where it all was, and putting it back.
//!
//! Only the bin's own shell items know an item's name and its old folder. The same file, reached
//! by its path in `$Recycle.Bin`, is just a file with a made-up name, and moving that leaves the
//! bin's note about it behind. So everything here goes through the bin.
use crate::{
    model::{Entry, Size},
    native, shell,
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};
use windows::{
    Win32::{
        Foundation::{FILETIME, HWND, PROPERTYKEY},
        System::SystemServices::*,
        UI::Shell::*,
    },
    core::{GUID, HSTRING, Interface, PCWSTR, s},
};

pub const PATH: &str = "shell:RecycleBinFolder";

const fn key(set: u128, pid: u32) -> PROPERTYKEY {
    PROPERTYKEY {
        fmtid: GUID::from_u128(set),
        pid,
    }
}
/// `System.FileName`, which keeps the ending even where Windows hides those.
const NAME: PROPERTYKEY = key(0x41cf5ae0_f75a_4806_bd87_59c7d9248eb9, 100);
const SIZE: PROPERTYKEY = key(0xb725f130_47ef_101a_a5f1_02608c9eebac, 12);
const KIND: PROPERTYKEY = key(0xb725f130_47ef_101a_a5f1_02608c9eebac, 4);
/// `System.Recycle.DeletedFrom` and `System.Recycle.DateDeleted`.
const FROM: PROPERTYKEY = key(0x9b174b33_40ff_11d2_a27e_00c04fc30871, 2);
const DELETED: PROPERTYKEY = key(0x9b174b33_40ff_11d2_a27e_00c04fc30871, 3);

/// Whether a path is the bin itself.
pub fn is(path: &str) -> bool {
    path.eq_ignore_ascii_case(PATH)
        || path.eq_ignore_ascii_case("::{645FF040-5081-101B-9F08-00AA002F954E}")
}

/// Whether a path is one of the bin's items: `C:\$Recycle.Bin\S-1-5-…\$RAB12CD.txt`.
pub fn holds(path: &str) -> bool {
    Path::new(path)
        .ancestors()
        .nth(2)
        .and_then(Path::file_name)
        .is_some_and(|name| name.eq_ignore_ascii_case("$Recycle.Bin"))
}

struct Deleted {
    item: IShellItem2,
    /// Where it is now, which names it in lists and requests.
    path: String,
}
impl Deleted {
    fn text(&self, key: &PROPERTYKEY) -> Option<String> {
        // SAFETY: a live item and a constant key; the returned string is released by text().
        shell::text(unsafe { self.item.GetString(key) }.ok()?).ok()
    }

    fn name(&self) -> String {
        self.text(&NAME)
            .or_else(|| shell::display(&self.item, SIGDN_NORMALDISPLAY).ok())
            .unwrap_or_default()
    }

    /// In file time, as everywhere in Files, and whole seconds.
    fn deleted(&self) -> u64 {
        // SAFETY: a live item and a constant key.
        ticks(unsafe { self.item.GetFileTime(&DELETED) }.unwrap_or_default())
    }

    /// The same without the rounding, from the bin's note about the item: `$IAB12CD.txt` beside
    /// `$RAB12CD.txt`, with the time after a version and a size.
    fn deleted_exactly(&self) -> u64 {
        let path = Path::new(&self.path);
        let note = path
            .file_name()
            .and_then(|name| name.to_str()?.strip_prefix("$R"))
            .and_then(|rest| std::fs::read(path.with_file_name(format!("$I{rest}"))).ok());
        note.and_then(|note| Some(u64::from_le_bytes(note.get(16..24)?.try_into().ok()?)))
            .unwrap_or_else(|| self.deleted())
    }

    fn entry(&self) -> Entry {
        // SAFETY: a live item, asked for its attributes and size.
        let (attributes, size) = unsafe {
            let wanted = SFGAO_FOLDER | SFGAO_STREAM;
            (
                self.item.GetAttributes(wanted).unwrap_or_default(),
                self.item.GetUInt64(&SIZE).ok(),
            )
        };
        Entry {
            path: self.path.clone(),
            name: self.name(),
            // The shell also looks into archives, but those are files.
            directory: attributes.contains(SFGAO_FOLDER) && !attributes.contains(SFGAO_STREAM),
            size: size.map(Size::Exact),
            modified: self.deleted(),
            kind: self.text(&KIND).unwrap_or_default(),
            // The shell lists hidden items here like the others, and does not tell.
            hidden: false,
            from: Some(self.text(&FROM).unwrap_or_default().into()),
        }
    }
}

fn ticks(time: FILETIME) -> u64 {
    (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
}

/// A moment to look back to with [`Which::Undo`]. The bin keeps whole milliseconds, so what is
/// deleted at once would otherwise seem to have been there before.
pub fn now() -> u64 {
    // SAFETY: returns the time by value.
    let now = ticks(unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() });
    now - now % 10_000
}

/// Goes through the bins of all drives until `take` has had enough.
fn each(mut take: impl FnMut(Deleted) -> bool) -> Result<()> {
    let bin = shell::item(PATH)?;
    // SAFETY: the live bin is bound and read on this thread's own apartment.
    let list: IEnumShellItems = unsafe { bin.BindToHandler(None, &BHID_EnumItems) }?;
    loop {
        let mut next = [None];
        // SAFETY: one writable slot for the one item asked for.
        unsafe { list.Next(&mut next, None) }?;
        let Some(item) = next[0].take() else {
            return Ok(());
        };
        let path = shell::display(&item, SIGDN_DESKTOPABSOLUTEPARSING)?;
        let item = item.cast()?;
        if !take(Deleted { item, path }) {
            return Ok(());
        }
    }
}

/// What the bin holds.
pub fn entries(cancelled: impl Fn() -> bool, first: impl Fn(&[Entry])) -> Result<Vec<Entry>> {
    let mut entries = Vec::new();
    each(|deleted| {
        entries.push(deleted.entry());
        if entries.len() == 128 {
            first(&entries);
        }
        !cancelled()
    })?;
    Ok(if cancelled() { Vec::new() } else { entries })
}

/// The bin's own items for paths that [`holds`] knows, each with the name it goes back to.
pub fn items(paths: &[String]) -> Result<Vec<(IShellItem, HSTRING)>> {
    let mut wanted: HashSet<_> = paths.iter().map(|path| path.to_lowercase()).collect();
    let mut found = Vec::with_capacity(paths.len());
    each(|deleted| {
        if wanted.remove(&deleted.path.to_lowercase()) {
            let name = HSTRING::from(deleted.name());
            found.push((deleted.item.into(), name));
        }
        !wanted.is_empty()
    })?;
    ensure!(
        wanted.is_empty(),
        "This is no longer in the Recycle Bin. Refresh to see what is"
    );
    Ok(found)
}

#[derive(Debug, Clone)]
pub enum Which {
    All,
    /// By where they are in the bin.
    Items(Vec<String>),
    /// By where they were, for undoing a deletion that began at `since`. An older item from the
    /// same place stays in the bin.
    Undo { paths: Vec<String>, since: u64 },
}

/// Puts items back where they were, as Explorer's Restore does: folders that are gone are made
/// again, and Windows asks before anything is replaced.
pub fn restore(which: &Which, owner: HWND) -> Result<()> {
    undo(which, owner).map(|_| ())
}

/// Puts back what was moved to the bin from `paths` since `since`, a moment from [`now`]. The
/// calling thread has joined COM in an apartment of its own.
pub fn put_back(paths: &[std::path::PathBuf], since: u64, owner: HWND) -> Result<()> {
    let paths = paths.iter().map(|path| path.to_string_lossy().into_owned()).collect();
    restore(&Which::Undo { paths, since }, owner)
}

/// A name alone cannot identify a restored item. A replacement must never be recycled by redo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Original {
    pub path: String,
    volume: u32,
    file: u64,
    written: u64,
    pub size: u64,
}

impl Original {
    fn read(path: &str) -> Option<Self> {
        use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
        use windows::Win32::{Foundation::HANDLE, Storage::FileSystem::*};
        let handle = std::fs::File::options().access_mode(FILE_READ_ATTRIBUTES.0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0)
            .open(path).ok()?;
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: the file owns the handle throughout the read into a local structure.
        unsafe { GetFileInformationByHandle(HANDLE(handle.as_raw_handle()), &mut info) }.ok()?;
        let file = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
        (file != 0 && info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT.0 == 0).then(|| Self {
            path: path.into(),
            volume: info.dwVolumeSerialNumber,
            file,
            written: ticks(info.ftLastWriteTime),
            size: (u64::from(info.nFileSizeHigh) << 32) | u64::from(info.nFileSizeLow),
        })
    }

    pub fn unchanged(&self) -> bool {
        Self::read(&self.path).as_ref() == Some(self)
    }
}

pub fn undo(which: &Which, owner: HWND) -> Result<Vec<Original>> {
    let mut found: Vec<Deleted> = Vec::new();
    match which {
        Which::All => each(|deleted| {
            found.push(deleted);
            true
        })?,
        Which::Items(paths) => {
            let wanted: HashSet<_> = paths.iter().map(|path| path.to_lowercase()).collect();
            each(|deleted| {
                if wanted.contains(&deleted.path.to_lowercase()) {
                    found.push(deleted);
                }
                found.len() < wanted.len()
            })?;
        }
        Which::Undo { paths, since } => {
            let old = |path: &str| path.replace('/', "\\").to_lowercase();
            let wanted: HashSet<_> = paths.iter().map(|path| old(path)).collect();
            // The first since then: taking back a replacement bins the new one under the same name.
            let mut first: HashMap<String, (u64, Deleted)> = HashMap::new();
            each(|deleted| {
                let from = deleted.text(&FROM).unwrap_or_default();
                let was = old(&Path::new(&from).join(deleted.name()).to_string_lossy());
                if wanted.contains(&was) {
                    let at = deleted.deleted_exactly();
                    if at >= *since && first.get(&was).is_none_or(|(other, _)| *other > at) {
                        first.insert(was, (at, deleted));
                    }
                }
                true
            })?;
            found.extend(first.into_values().map(|(_, deleted)| deleted));
        }
    }
    ensure!(
        !found.is_empty(),
        match which {
            Which::All => "The Recycle Bin is empty",
            _ => "This is no longer in the Recycle Bin",
        }
    );
    let originals = if matches!(which, Which::Undo { .. }) {
        found.iter().map(|deleted| {
            let mut original = Original::read(&deleted.path)?;
            let path = Path::new(&deleted.text(&FROM)?).join(deleted.name());
            original.path = path.to_str()?.to_owned();
            Some(original)
        }).collect::<Option<Vec<_>>>().unwrap_or_default()
    } else {
        Vec::new()
    };
    let gone = if let Which::Undo { paths, .. } = which { paths.len().saturating_sub(found.len()) } else { 0 };
    let items: Vec<IShellItem> = found.iter().map(|d| d.item.clone().into()).collect();
    native::run_verb(owner, &items, s!("undelete"), true)?;
    // The shell does not say what became of them.
    let left = found
        .iter()
        .filter(|deleted| Path::new(&deleted.path).symlink_metadata().is_ok())
        .count();
    match (left, found.len()) {
        (0, _) if gone > 0 => bail!("{gone} of {} items are no longer in the Recycle Bin", gone + found.len()),
        (0, _) if originals.iter().all(Original::unchanged) => Ok(originals),
        (0, _) => Ok(Vec::new()),
        (left, all) if left == all => bail!("Nothing was put back"),
        (left, all) => bail!("{left} of {all} items are still in the Recycle Bin"),
    }
}

/// Windows asks first, and says how much there is.
pub fn empty(owner: HWND) -> Result<()> {
    // SAFETY: a live owner and no path, which means every drive; the query fills a local.
    unsafe {
        SHEmptyRecycleBinW(Some(owner), PCWSTR::null(), 0).context("Emptying the Recycle Bin")?;
        let mut info = SHQUERYRBINFO {
            cbSize: size_of::<SHQUERYRBINFO>() as u32,
            ..Default::default()
        };
        SHQueryRecycleBinW(PCWSTR::null(), &mut info)?;
        ensure!(info.i64NumItems == 0, "The Recycle Bin was not emptied");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::Operation;
    use std::fs;

    #[test]
    fn redo_rejects_a_replacement_even_with_the_same_name_and_size() -> Result<()> {
        let root = std::env::temp_dir().join(format!("glaze-redo-{}-{}", std::process::id(), now()));
        fs::create_dir(&root)?;
        let path = root.join("one.txt");
        fs::write(&path, "one")?;
        let original = Original::read(&path.to_string_lossy()).context("Missing file ID")?;
        assert!(original.unchanged());
        fs::rename(&path, root.join("other.txt"))?;
        fs::write(&path, "two")?;
        assert!(!original.unchanged());
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn the_bin_and_its_items_are_told_from_other_places() {
        assert!(is("shell:recyclebinfolder") && is("::{645ff040-5081-101b-9f08-00aa002f954e}"));
        assert!(!is(r"C:\$Recycle.Bin") && !is("shell:Downloads"));
        assert!(holds(r"D:\$RECYCLE.BIN\S-1-5-21-1\$RAB12CD.txt"));
        for path in [
            r"C:\$Recycle.Bin\S-1-5-21-1",
            r"C:\$Recycle.Bin\S-1-5-21-1\$RAB12CD\inside.txt",
            r"C:\Users\Alex\note.txt",
            PATH,
        ] {
            assert!(!holds(path), "{path}");
        }
    }

    /// Only this test's own files go in, and each comes out again.
    #[test]
    #[ignore = "moves its own files through the real Recycle Bin"]
    fn deleted_items_are_listed_and_come_back() -> Result<()> {
        // SAFETY: initializes OLE on this test thread only, which ends with it.
        unsafe { windows::Win32::System::Ole::OleInitialize(None)? };
        let root = Path::new(&std::env::var("LOCALAPPDATA")?)
            .join(format!("glaze-bin-{}", std::process::id()));
        let deep = root.join("gone").join("deep");
        fs::create_dir_all(&deep)?;
        let (note, folder, hidden) = (
            deep.join("note.txt"),
            root.join("a folder"),
            root.join("hidden.zip"),
        );
        let text = |path: &Path| path.to_string_lossy().into_owned();
        let delete = |paths: &[&Path]| {
            shell::operate(
                Operation::Delete {
                    paths: paths.iter().map(|path| text(path)).collect(),
                    permanent: false,
                },
                HWND::default(),
            )
        };
        let mine = || -> Result<Vec<Entry>> {
            let root = text(&root);
            let mut all = entries(|| false, |_| {})?;
            all.retain(|e| e.from.as_ref().is_some_and(|from| from.starts_with(&root)));
            all.sort_by(|a, b| a.name.cmp(&b.name));
            Ok(all)
        };
        fs::write(&note, "older")?;
        delete(&[&note])?;
        std::thread::sleep(std::time::Duration::from_millis(20));

        let since = now();
        fs::write(&note, "note")?;
        fs::create_dir_all(&folder)?;
        fs::write(folder.join("inside.txt"), "inside")?;
        fs::write(&hidden, "not really an archive")?;
        std::process::Command::new("attrib")
            .arg("+h")
            .arg(&hidden)
            .status()?;
        delete(&[&note, &folder, &hidden])?;
        fs::remove_dir_all(root.join("gone"))?;

        // The list says what each was, where, and when.
        let list = mine()?;
        let names: Vec<_> = list.iter().map(|e| (e.name.as_str(), e.directory)).collect();
        assert_eq!(
            names,
            [
                ("a folder", true),
                ("hidden.zip", false),
                ("note.txt", false),
                ("note.txt", false)
            ]
        );
        assert!(list.iter().all(|e| holds(&e.path)));
        assert!(list.iter().all(|e| !e.kind.is_empty()));
        assert_eq!(list[2].from.as_deref(), Some(text(&deep).as_str()));
        assert_eq!(list[0].size, Some(Size::Exact(6)));
        assert!(list[0].modified + 10_000_000 > since && list[0].modified <= now());

        // Undo takes the one deleted since then, and makes the folder it was in again.
        let paths = vec![text(&note), text(&hidden)];
        restore(&Which::Undo { paths, since }, HWND::default())?;
        assert_eq!(fs::read_to_string(&note)?, "note");
        assert_eq!(fs::read_to_string(&hidden)?, "not really an archive");
        let list = mine()?;
        assert_eq!(list.len(), 2, "the older note and the folder stay");
        let since = now();
        let paths = vec![text(&note)];
        assert!(restore(&Which::Undo { paths, since }, HWND::default()).is_err());

        // What programs are given for a deleted item names it as it was.
        let data = crate::transfer::data_object(&[(&list[0]).into()])?;
        assert_eq!(crate::transfer::files(&data)?, [list[0].path.clone()]);

        // A folder goes back whole, and an item can be moved somewhere else instead.
        restore(&Which::Items(vec![list[0].path.clone()]), HWND::default())?;
        assert_eq!(fs::read_to_string(folder.join("inside.txt"))?, "inside");
        shell::operate(
            Operation::Copy {
                paths: vec![list[1].path.clone()],
                destination: text(&folder),
                moving: false,
            },
            HWND::default(),
        )?;
        assert_eq!(fs::read_to_string(folder.join("note.txt"))?, "older");
        assert!(mine()?.is_empty(), "the bin ends as it began");
        assert!(restore(&Which::Items(vec![list[1].path.clone()]), HWND::default()).is_err());
        Ok(fs::remove_dir_all(&root)?)
    }
}
