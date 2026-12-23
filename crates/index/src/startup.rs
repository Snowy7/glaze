//! Per-volume offline recovery policy. Checkpoints/live writes never refresh scan age.
//! A saved journal cursor lets startup replay the volume's change journal instead of
//! rescanning it; volumes without one keep the age-based full catch-up.
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Result;
use glaze_config::IndexConfig;
use serde::{Deserialize, Serialize};

use crate::journal::Cursor;
use crate::store::{DIRECTORY, NONE, Store};

#[derive(Default, Serialize, Deserialize)]
struct Volume {
    verified: u64,
    generation: u64,
    /// Direct child directory timestamps, not recursive change tokens.
    directories: BTreeMap<String, u32>,
    /// Every change before this cursor is in the snapshot/overlay of `generation` or later.
    /// Optional, so older builds ignore it and keep their full catch-up.
    #[serde(default)]
    journal: Option<Cursor>,
}

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Freshness {
    version: u32,
    exclude: Vec<String>,
    include: Vec<String>,
    volumes: BTreeMap<PathBuf, Volume>,
}

pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

impl Freshness {
    pub(crate) fn load(cache: &Path, config: &IndexConfig) -> Self {
        let saved = std::fs::read(cache.join("freshness.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Self>(&bytes).ok());
        saved
            .filter(|saved| {
                saved.version == 1
                    && saved.exclude == config.exclude
                    && saved.include == config.include
            })
            .unwrap_or_else(|| Self {
                version: 1,
                exclude: config.exclude.clone(),
                include: config.include.clone(),
                ..Self::default()
            })
    }

    pub(crate) fn due(&self, root: &Path, generation: u64, now: u64, after: u64) -> bool {
        self.volumes.get(root).is_none_or(|volume| {
            generation < volume.generation
                || now < volume.verified
                || now - volume.verified >= after
        })
    }

    /// Recent volumes wait until their age limit, so offline drift cannot remain forever
    /// merely because this login keeps the service running for several days.
    pub(crate) fn remaining(&self, root: &Path, generation: u64, now: u64, after: u64) -> u64 {
        if self.due(root, generation, now, after) {
            return 0;
        }
        self.volumes[root]
            .verified
            .saturating_add(after)
            .saturating_sub(now)
    }

    /// Enumerates only the volume root. A matching timestamp cannot certify descendants:
    /// Windows does not propagate nested changes or in-place file writes to ancestors.
    pub(crate) fn changed_top_level(&self, root: &Path) -> Result<Vec<PathBuf>> {
        let entries = crate::scan::enumerate(root, crate::scan::Fetch::Basic)?;
        let previous = self.volumes.get(root);
        Ok(entries
            .into_iter()
            .filter(|entry| entry.attributes & DIRECTORY != 0)
            .filter(|entry| {
                previous.and_then(|volume| volume.directories.get(&entry.name))
                    != Some(&entry.modified)
            })
            .map(|entry| root.join(entry.name))
            .collect())
    }

    /// The journal cursor to replay from, unless the loaded snapshot is older than the
    /// state that cursor described (lost overlay or restored snapshot).
    pub(crate) fn journal(&self, root: &Path, generation: u64) -> Option<Cursor> {
        self.volumes
            .get(root)
            .filter(|volume| generation >= volume.generation)
            .and_then(|volume| volume.journal)
    }

    /// Moves a journal-verified volume's cursor forward after a durable checkpoint.
    /// Volumes without a cursor stay on the age-based policy.
    pub(crate) fn advance(&mut self, root: &Path, cursor: Cursor, generation: u64) -> bool {
        match self.volumes.get_mut(root) {
            Some(volume) if volume.journal.is_some() => {
                volume.journal = Some(cursor);
                volume.generation = generation;
                true
            }
            _ => false,
        }
    }

    pub(crate) fn complete(
        &mut self,
        root: &Path,
        store: &Store,
        verified: u64,
        journal: Option<Cursor>,
    ) {
        let Some(id) = store.find(&root.to_string_lossy()) else {
            return;
        };
        let mut directories = BTreeMap::new();
        let mut child = store.record(id).first;
        while child != NONE {
            let record = store.record(child);
            if record.live() && record.attributes & DIRECTORY != 0 {
                directories.insert(store.name(record).to_owned(), record.modified);
            }
            child = record.next;
        }
        self.volumes.insert(
            root.to_owned(),
            Volume {
                verified,
                generation: store.generation(),
                directories,
                journal,
            },
        );
    }

    pub(crate) fn save(&self, cache: &Path) -> Result<()> {
        use std::io::Write;
        let temporary = cache.join("freshness.json.tmp");
        let mut file = std::fs::File::create(&temporary)?;
        file.write_all(&serde_json::to_vec(self)?)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(temporary, cache.join("freshness.json"))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn freshness_is_per_volume_and_unknown_future_or_older_generations_are_stale() {
        let mut saved = Freshness::default();
        saved.volumes.insert(
            PathBuf::from("C:/"),
            Volume {
                verified: 100,
                generation: 10,
                ..Default::default()
            },
        );
        let root = Path::new("C:/");
        assert!(!saved.due(root, 11, 109, 10));
        assert!(saved.due(root, 11, 110, 10));
        assert!(saved.due(Path::new("D:/"), 11, 109, 10));
        assert!(saved.due(root, 9, 109, 10));
        assert!(saved.due(root, 11, 99, 10));
        assert!(saved.due(root, 11, 100, 0));
        assert_eq!(saved.remaining(root, 11, 109, 10), 1);
        assert_eq!(saved.remaining(root, 11, 110, 10), 0);
    }

    #[test]
    fn persisted_age_survives_checkpoints_and_policy_edits_but_rules_invalidate_it() {
        let cache = std::env::temp_dir().join(format!("glaze-freshness-{}", std::process::id()));
        std::fs::create_dir_all(&cache).unwrap();
        let config = IndexConfig::default();
        let root = Path::new("C:/");
        let mut saved = Freshness::load(&cache, &config);
        let mut store = Store::new();
        store.insert(0, "C:", DIRECTORY, 0, 0);
        saved.complete(root, &store, 100, None);
        saved.save(&cache).unwrap();
        // Advancing the snapshot generation does not extend this volume's verified time.
        assert!(!Freshness::load(&cache, &config).due(root, 200, 101, 10));
        assert!(Freshness::load(&cache, &config).due(root, 200, 110, 10));
        let mut changed = config.clone();
        changed.startup_rescan_delay = 0;
        assert!(!Freshness::load(&cache, &changed).due(root, 200, 101, 10));
        changed.exclude.push("D:/private/**".into());
        assert!(Freshness::load(&cache, &changed).due(root, 200, 101, 10));
        std::fs::write(cache.join("freshness.json"), b"broken").unwrap();
        assert!(Freshness::load(&cache, &config).due(root, 200, 101, 10));
        std::fs::remove_dir_all(cache).unwrap();
    }

    #[test]
    fn journal_cursor_needs_a_current_snapshot_and_survives_old_readers() {
        let root = Path::new("C:/");
        let mut store = Store::new();
        store.insert(0, "C:", DIRECTORY, 0, 0);
        let generation = store.generation();
        let first = Cursor {
            journal: 7,
            next: 100,
        };
        let mut saved = Freshness::default();
        assert!(!saved.advance(root, first, generation));
        saved.complete(root, &store, 100, Some(first));
        assert_eq!(saved.journal(root, generation), Some(first));
        // An older snapshot than the one the cursor describes must not replay from it.
        let later = Cursor {
            journal: 7,
            next: 200,
        };
        assert!(saved.advance(root, later, generation + 1));
        assert_eq!(saved.journal(root, generation), None);
        assert_eq!(saved.journal(root, generation + 1), Some(later));
        // A file written by a build without cursors still loads, with no cursor.
        let legacy = r#"{"version":1,"exclude":[],"include":[],"volumes":{"C:/":{"verified":1,"generation":0,"directories":{}}}}"#;
        let legacy: Freshness = serde_json::from_str(legacy).unwrap();
        assert_eq!(legacy.journal(root, 0), None);
        saved.complete(root, &store, 100, None);
        assert_eq!(saved.journal(root, generation + 1), None);
    }
}
