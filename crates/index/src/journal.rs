//! Offline catch-up from the NTFS/ReFS change journal, without elevation.
//!
//! Windows 10 1709+ lets any user read a volume's journal through an ordinary handle on a
//! directory (`FSCTL_READ_UNPRIVILEGED_USN_JOURNAL`), but strips file names. A replay
//! therefore yields the *directories* whose entries changed between two cursors; the
//! service refreshes those directories through its normal final-state path. Opening a
//! directory by its file ID also works unelevated, for directories the user can traverse.

use std::collections::HashSet;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::{Deserialize, Serialize};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{
    FSCTL_QUERY_USN_JOURNAL, FSCTL_READ_UNPRIVILEGED_USN_JOURNAL, READ_USN_JOURNAL_DATA_V1,
    USN_JOURNAL_DATA_V0,
};
use windows::core::PCWSTR;

use crate::scan::long;

/// A position in one volume's journal. `next` is a record boundary returned by Windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cursor {
    pub journal: u64,
    pub next: i64,
}

/// Distinct file IDs read before giving up and using a full scan instead.
const MAX_IDS: usize = 262_144;
const BUFFER_BYTES: usize = 256 * 1024;

pub enum Replay {
    /// Changed directories that exist now, are under the root and passed `keep`. Sorted.
    Directories(Vec<PathBuf>),
    /// The journal cannot prove what changed; the caller must fall back to a full scan.
    Lost(String),
}

fn open(root: &Path) -> Result<OwnedHandle> {
    let name = long(root);
    // SAFETY: attribute-free directory open with all sharing modes; no elevation required.
    let handle = unsafe {
        CreateFileW(
            PCWSTR(name.as_ptr()),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            None,
        )?
    };
    // SAFETY: transfers a successful native handle to its sole owner.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle.0) })
}

fn query(volume: &OwnedHandle) -> Result<USN_JOURNAL_DATA_V0> {
    let mut data = USN_JOURNAL_DATA_V0::default();
    let mut returned = 0u32;
    // SAFETY: fixed-size output structure owned by this frame.
    unsafe {
        DeviceIoControl(
            HANDLE(volume.as_raw_handle()),
            FSCTL_QUERY_USN_JOURNAL,
            None,
            0,
            Some((&raw mut data).cast()),
            size_of_val(&data) as u32,
            Some(&mut returned),
            None,
        )?;
    }
    Ok(data)
}

/// The journal position now. Fails on volumes without an active journal (FAT, network).
pub fn cursor(root: &Path) -> Result<Cursor> {
    let data = query(&open(root)?)?;
    Ok(Cursor {
        journal: data.UsnJournalID,
        next: data.NextUsn,
    })
}

fn retained(data: &USN_JOURNAL_DATA_V0, since: Cursor) -> bool {
    data.UsnJournalID == since.journal
        && since.next >= data.FirstUsn.max(data.LowestValidUsn)
        && since.next <= data.NextUsn
}

/// Whether every change after `since` is still in the journal (same journal, not wrapped).
pub fn covers(root: &Path, since: Cursor) -> bool {
    open(root)
        .and_then(|volume| query(&volume))
        .is_ok_and(|data| retained(&data, since))
}

/// Collects parent directory IDs from one read's records, stopping at `until`.
/// Returns `true` once a record at or beyond `until` was seen.
fn parents(records: &[u8], until: i64, ids: &mut HashSet<u128>) -> bool {
    let mut at = 0usize;
    while at + 8 <= records.len() {
        let field = |offset: usize, len: usize| records.get(at + offset..at + offset + len);
        let length = u32::from_le_bytes(field(0, 4).unwrap().try_into().unwrap()) as usize;
        if length < 8 || at + length > records.len() {
            break;
        }
        let major = u16::from_le_bytes(field(4, 2).unwrap().try_into().unwrap());
        // V2: 64-bit IDs (parent at 16, USN at 24). V3: 128-bit IDs (parent at 24, USN at 40).
        let (parent, usn) = match major {
            2 => (
                field(16, 8).map(|b| u128::from(u64::from_le_bytes(b.try_into().unwrap()))),
                field(24, 8),
            ),
            3 => (
                field(24, 16).map(|b| u128::from_le_bytes(b.try_into().unwrap())),
                field(40, 8),
            ),
            _ => (None, None),
        };
        if let Some(usn) = usn.map(|b| i64::from_le_bytes(b.try_into().unwrap())) {
            if usn >= until {
                return true;
            }
            if let Some(parent) = parent {
                ids.insert(parent);
            }
        }
        at += length;
    }
    false
}

/// Opens a file by ID and returns its DOS path, or `None` if it no longer exists or is
/// not accessible to this user.
fn path(volume: &OwnedHandle, id: u128) -> Option<PathBuf> {
    let mut descriptor = FILE_ID_DESCRIPTOR {
        dwSize: size_of::<FILE_ID_DESCRIPTOR>() as u32,
        ..Default::default()
    };
    if id >> 64 == 0 {
        descriptor.Type = FileIdType;
        descriptor.Anonymous.FileId = id as i64;
    } else {
        descriptor.Type = ExtendedFileIdType;
        descriptor.Anonymous.ExtendedFileId.Identifier = id.to_le_bytes();
    }
    // SAFETY: valid descriptor; attribute-free open returns a handle owned below.
    let handle = unsafe {
        OpenFileById(
            HANDLE(volume.as_raw_handle()),
            &descriptor,
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            FILE_FLAG_BACKUP_SEMANTICS,
        )
    }
    .ok()?;
    // SAFETY: transfers the successful handle to its owner so it closes on every path.
    let handle = unsafe { OwnedHandle::from_raw_handle(handle.0) };
    let mut buffer = vec![0u16; 1024];
    loop {
        // SAFETY: writable buffer sized by its slice length.
        let len = unsafe {
            GetFinalPathNameByHandleW(
                HANDLE(handle.as_raw_handle()),
                &mut buffer,
                GETFINALPATHNAMEBYHANDLE_FLAGS(FILE_NAME_NORMALIZED.0 | VOLUME_NAME_DOS.0),
            )
        } as usize;
        if len == 0 {
            return None;
        }
        if len < buffer.len() {
            let text = String::from_utf16_lossy(&buffer[..len]);
            // Local DOS paths only; `\\?\UNC\` and volume GUID paths never match a root.
            return text
                .strip_prefix(r"\\?\")
                .filter(|path| !path.starts_with("UNC\\"))
                .map(PathBuf::from);
        }
        buffer.resize(len + 1, 0);
    }
}

/// Case-insensitive path containment with component boundaries.
pub(crate) fn within(root: &Path, path: &Path) -> bool {
    let root = root.to_string_lossy().to_lowercase();
    let root = root.trim_end_matches('\\');
    let path = path.to_string_lossy().to_lowercase();
    path == root
        || path
            .strip_prefix(root)
            .is_some_and(|rest| rest.starts_with('\\'))
}

/// Directories under `root` whose entries changed in `(since, until)`, or `Lost` when the
/// journal was reset/wrapped or the change set is too large to be cheaper than a scan.
/// `limit` bounds the returned directories after `keep` filtering.
pub fn changed_directories(
    root: &Path,
    since: Cursor,
    until: Cursor,
    limit: usize,
    keep: impl Fn(&Path) -> bool,
) -> Result<Replay> {
    let volume = open(root)?;
    let data = query(&volume)?;
    if !retained(&data, since) {
        return Ok(Replay::Lost(format!(
            "saved journal {:#x} @ {:#x}; volume journal {:#x} retains {:#x}..{:#x}",
            since.journal, since.next, data.UsnJournalID, data.FirstUsn, data.NextUsn
        )));
    }
    let mut ids = HashSet::new();
    let mut buffer = vec![0u64; BUFFER_BYTES / 8];
    let mut start = since.next;
    while start < until.next {
        let input = READ_USN_JOURNAL_DATA_V1 {
            StartUsn: start,
            ReasonMask: u32::MAX,
            ReturnOnlyOnClose: 0,
            Timeout: 0,
            BytesToWaitFor: 0,
            UsnJournalID: since.journal,
            MinMajorVersion: 2,
            MaxMajorVersion: 3,
        };
        let mut returned = 0u32;
        // SAFETY: input/output buffers outlive this synchronous call.
        let read = unsafe {
            DeviceIoControl(
                HANDLE(volume.as_raw_handle()),
                FSCTL_READ_UNPRIVILEGED_USN_JOURNAL,
                Some((&raw const input).cast()),
                size_of_val(&input) as u32,
                Some(buffer.as_mut_ptr().cast()),
                BUFFER_BYTES as u32,
                Some(&mut returned),
                None,
            )
        };
        if let Err(error) = read {
            // Entry-deleted/not-active/journal-ID mismatch all mean the same: no proof.
            return Ok(Replay::Lost(format!("journal read: {error}")));
        }
        let bytes: &[u8] = &bytemuck::cast_slice(&buffer)[..returned as usize];
        if bytes.len() < 8 {
            break;
        }
        let next = i64::from_le_bytes(bytes[..8].try_into().unwrap());
        if parents(&bytes[8..], until.next, &mut ids) || next <= start {
            break;
        }
        if ids.len() > MAX_IDS {
            return Ok(Replay::Lost(format!(
                "more than {MAX_IDS} changed file IDs"
            )));
        }
        start = next;
    }
    let mut directories: Vec<_> = ids
        .into_iter()
        .filter_map(|id| path(&volume, id))
        .filter(|path| within(root, path) && keep(path))
        .collect();
    if directories.len() > limit {
        return Ok(Replay::Lost(format!(
            "{} changed directories exceed {limit}",
            directories.len()
        )));
    }
    directories.sort();
    directories.dedup();
    Ok(Replay::Directories(directories))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v2(usn: i64, parent: u64) -> Vec<u8> {
        let mut record = vec![0u8; 64];
        record[..4].copy_from_slice(&64u32.to_le_bytes());
        record[4..6].copy_from_slice(&2u16.to_le_bytes());
        record[16..24].copy_from_slice(&parent.to_le_bytes());
        record[24..32].copy_from_slice(&usn.to_le_bytes());
        record
    }

    fn v3(usn: i64, parent: u128) -> Vec<u8> {
        let mut record = vec![0u8; 80];
        record[..4].copy_from_slice(&80u32.to_le_bytes());
        record[4..6].copy_from_slice(&3u16.to_le_bytes());
        record[24..40].copy_from_slice(&parent.to_le_bytes());
        record[40..48].copy_from_slice(&usn.to_le_bytes());
        record
    }

    #[test]
    fn parents_collects_both_record_versions_and_stops_at_the_cursor() {
        let records = [v2(10, 5), v3(20, 1 << 70), v2(30, 5), v2(40, 9)].concat();
        let mut ids = HashSet::new();
        assert!(parents(&records, 40, &mut ids));
        assert_eq!(ids, HashSet::from([5, 1 << 70]));
        let mut ids = HashSet::new();
        assert!(!parents(&records, 100, &mut ids));
        assert_eq!(ids.len(), 3);
        // A truncated trailing record is ignored rather than read past the buffer.
        let mut ids = HashSet::new();
        assert!(!parents(&records[..64 + 40], 100, &mut ids));
        assert_eq!(ids, HashSet::from([5]));
    }

    #[test]
    fn within_is_case_insensitive_and_respects_component_boundaries() {
        assert!(within(Path::new(r"C:\"), Path::new(r"c:\Users")));
        assert!(within(Path::new(r"C:\Data"), Path::new(r"c:\data\x")));
        assert!(within(Path::new(r"C:\Data"), Path::new(r"C:\DATA")));
        assert!(!within(Path::new(r"C:\Data"), Path::new(r"C:\Database")));
        assert!(!within(Path::new(r"C:\"), Path::new(r"D:\x")));
    }

    /// Exercises the real journal of the temp directory's volume, unelevated.
    #[test]
    fn replay_reports_directories_changed_after_the_cursor() {
        let root = std::env::temp_dir().join(format!("glaze-journal-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("before")).unwrap();
        std::fs::create_dir_all(root.join("moved-from")).unwrap();
        std::fs::create_dir_all(root.join("moved-to")).unwrap();
        std::fs::write(root.join("before/old.txt"), b"x").unwrap();
        std::fs::write(root.join("moved-from/file.txt"), b"x").unwrap();
        let Ok(since) = cursor(&root) else {
            eprintln!("temp volume has no change journal; skipping");
            std::fs::remove_dir_all(&root).unwrap();
            return;
        };
        std::fs::create_dir(root.join("created")).unwrap();
        std::fs::write(root.join("created/new.txt"), b"x").unwrap();
        std::fs::rename(
            root.join("moved-from/file.txt"),
            root.join("moved-to/file.txt"),
        )
        .unwrap();
        let until = cursor(&root).unwrap();
        std::fs::write(root.join("before/after-until.txt"), b"x").unwrap();
        let Replay::Directories(changed) =
            changed_directories(&root, since, until, 1000, |_| true).unwrap()
        else {
            panic!("journal lost");
        };
        let canonical = |name: &str| std::fs::canonicalize(root.join(name)).unwrap();
        let strip = |path: PathBuf| {
            PathBuf::from(
                path.to_string_lossy()
                    .trim_start_matches(r"\\?\")
                    .to_owned(),
            )
        };
        let changed: HashSet<_> = changed
            .into_iter()
            .map(|p| p.to_string_lossy().to_lowercase())
            .collect();
        for name in ["", "created", "moved-from", "moved-to"] {
            let expected = strip(canonical(name)).to_string_lossy().to_lowercase();
            assert!(
                changed.contains(expected.trim_end_matches('\\')),
                "{name} missing from {changed:?}"
            );
        }
        // Changes after `until` belong to live notifications, not this replay.
        let before = strip(canonical("before")).to_string_lossy().to_lowercase();
        assert!(!changed.contains(&before));
        assert!(!covers(
            &root,
            Cursor {
                journal: since.journal ^ 1,
                next: since.next
            }
        ));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
