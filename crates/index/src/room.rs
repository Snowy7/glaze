//! Waiting for disk space. A scan writes through a mapped file, and a mapping has no way to report
//! a full disk: the process just ends. So big writes ask first, and what doesn't fit waits here.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::core::HSTRING;

/// How often to look for room again.
pub(crate) const RETRY: Duration = Duration::from_secs(60);

pub(crate) struct Room {
    /// Bytes to leave free for everything else.
    pub spare: u64,
    /// Folders to scan once there is room. The index keeps what it last knew of them.
    pub waiting: BTreeSet<PathBuf>,
}

impl Default for Room {
    fn default() -> Self {
        Self {
            spare: 256 * 1024 * 1024,
            waiting: BTreeSet::new(),
        }
    }
}

impl Room {
    /// Whether `copies` files as big as the last snapshot fit beside `cache`. Yes when Windows
    /// can't say how much is free.
    pub fn fits(&self, cache: &Path, copies: u64) -> bool {
        let snapshot = std::fs::metadata(cache.join("snapshot.bin")).map_or(0, |file| file.len());
        let mut free = 0;
        // SAFETY: a NUL-terminated path and an out pointer that lives through the call.
        let known =
            unsafe { GetDiskFreeSpaceExW(&HSTRING::from(cache), Some(&mut free), None, None) };
        known.is_err() || free > self.spare.saturating_add(snapshot * copies)
    }
}
