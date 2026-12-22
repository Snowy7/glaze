//! Recent files and saved resume positions (>10 min videos), stored in Glaze's config folder.
//! Never writes to or renames any media file.
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

/// Only videos strictly longer than 10 minutes remember their playback position.
pub const RESUME_MIN_DURATION: f64 = 600.0;
const MAX_RECENT: usize = 20;
const MIN_RESUME_SECS: f64 = 10.0;
const END_CLEAR_MARGIN_SECS: f64 = 30.0;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RecentEntry {
    pub path: PathBuf,
    pub title: String,
    #[serde(default)]
    pub artist: String,
    pub is_video: bool,
    #[serde(default)]
    pub duration: Option<f64>,
    #[serde(default)]
    pub opened_at: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Store {
    #[serde(default)]
    pub recent: Vec<RecentEntry>,
    #[serde(default)]
    pub positions: HashMap<String, f64>,
    #[serde(default = "default_volume")]
    pub volume: f32,
    #[serde(default)]
    pub muted: bool,
    #[serde(default)]
    pub prefs: crate::panel::Prefs,
    #[serde(default)]
    pub folders: Option<Vec<PathBuf>>,
    #[serde(default)]
    pub fade: u8,
    #[serde(default)]
    pub mini: crate::mini::Place,
}

fn default_volume() -> f32 {
    0.8
}

impl Default for Store {
    fn default() -> Self {
        Self {
            recent: Vec::new(),
            positions: HashMap::new(),
            volume: default_volume(),
            muted: false,
            prefs: Default::default(),
            folders: None,
            fade: 0,
            mini: Default::default(),
        }
    }
}

impl Store {
    /// Path inside the active Glaze profile (`APPDATA\glaze\media-state.json`).
    pub fn default_path() -> Option<PathBuf> {
        glaze_config::dir().ok().map(|d| d.join("media-state.json"))
    }

    pub fn load() -> Self {
        Self::default_path()
            .and_then(|p| Self::load_from(&p).ok())
            .unwrap_or_default()
    }

    pub fn load_from(path: &Path) -> Result<Self> {
        let text = fs::read_to_string(path)?;
        let mut store: Self = serde_json::from_str(&text)?;
        store.volume = store.volume.clamp(0.0, 1.0);
        store.recent.truncate(MAX_RECENT);
        Ok(store)
    }

    pub fn save(&self) {
        if let Some(path) = Self::default_path()
            && let Err(error) = self.save_to(&path)
        {
            log::warn!("saving media state: {error:#}");
        }
    }

    /// Atomic write: temp file beside the destination, then rename.
    pub fn save_to(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension(format!("tmp-{}", std::process::id()));
        let json = serde_json::to_string_pretty(self)?;
        fs::write(&tmp, json)?;
        if let Err(err) = fs::rename(&tmp, path) {
            let _ = fs::remove_file(&tmp);
            return Err(err.into());
        }
        Ok(())
    }

    /// Adds or bumps `path` to the top of the recent list.
    pub fn record_open(
        &mut self,
        path: &Path,
        title: String,
        artist: String,
        is_video: bool,
        duration: Option<f64>,
    ) {
        let key = normalize_key(path);
        self.recent.retain(|r| normalize_key(&r.path) != key);
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        self.recent.insert(
            0,
            RecentEntry {
                path: path.to_owned(),
                title,
                artist,
                is_video,
                duration,
                opened_at: now,
            },
        );
        self.recent.truncate(MAX_RECENT);
    }

    /// Updates title/artist/duration on an existing recent entry once metadata finishes loading.
    pub fn update_recent_meta(
        &mut self,
        path: &Path,
        title: &str,
        artist: &str,
        duration: Option<f64>,
    ) {
        let key = normalize_key(path);
        if let Some(entry) = self
            .recent
            .iter_mut()
            .find(|r| normalize_key(&r.path) == key)
        {
            if !title.is_empty() {
                entry.title = title.to_owned();
            }
            entry.artist = artist.to_owned();
            if duration.is_some() {
                entry.duration = duration;
            }
        }
    }

    pub fn remove_recent(&mut self, path: &Path) {
        let key = normalize_key(path);
        self.recent.retain(|r| normalize_key(&r.path) != key);
        self.positions.remove(&key);
    }

    pub fn clear_recent(&mut self) {
        self.recent.clear();
        self.positions.clear();
    }

    /// Remembers playback position for videos over 10 minutes, or clears it near the start/end.
    pub fn remember_position(&mut self, path: &Path, is_video: bool, position: f64, duration: f64) {
        if !is_video || !position.is_finite() || !duration.is_finite() {
            return;
        }
        let key = normalize_key(path);
        if duration <= RESUME_MIN_DURATION {
            self.positions.remove(&key);
            return;
        }
        let near_start = position < MIN_RESUME_SECS;
        let near_end =
            (duration - position) < END_CLEAR_MARGIN_SECS || (position / duration) > 0.97;
        if near_start || near_end {
            self.positions.remove(&key);
        } else {
            self.positions.insert(key, position);
            // Keep the map bounded.
            if self.positions.len() > 200 {
                let keep: std::collections::HashSet<String> =
                    self.recent.iter().map(|r| normalize_key(&r.path)).collect();
                self.positions.retain(|k, _| keep.contains(k));
            }
        }
    }

    pub fn saved_position(&self, path: &Path) -> Option<f64> {
        self.positions.get(&normalize_key(path)).copied()
    }
}

fn normalize_key(path: &Path) -> String {
    path.to_string_lossy().to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remembers_position_only_for_videos_over_ten_minutes() {
        let mut store = Store::default();
        let short = Path::new(r"C:\Videos\clip.mp4");
        let movie = Path::new(r"C:\Videos\film.mp4");
        let song = Path::new(r"C:\Music\symphony.flac");

        store.remember_position(short, true, 120.0, 599.0);
        assert_eq!(store.saved_position(short), None);

        store.remember_position(song, false, 300.0, 1200.0);
        assert_eq!(store.saved_position(song), None);

        store.remember_position(movie, true, 420.0, 3600.0);
        assert_eq!(store.saved_position(movie), Some(420.0));

        // Near the end clears resume position so next open starts from 0.
        store.remember_position(movie, true, 3580.0, 3600.0);
        assert_eq!(store.saved_position(movie), None);
    }

    #[test]
    fn persists_and_reloads_atomically() -> Result<()> {
        let dir = std::env::temp_dir().join(format!("glaze-media-store-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let file = dir.join("media-state.json");

        let mut store = Store::default();
        store.record_open(
            Path::new(r"C:\Videos\Demo.mp4"),
            "Demo".into(),
            String::new(),
            true,
            Some(900.0),
        );
        store.remember_position(Path::new(r"C:\Videos\Demo.mp4"), true, 245.5, 900.0);
        store.volume = 0.65;
        store.save_to(&file)?;

        let loaded = Store::load_from(&file)?;
        assert_eq!(loaded.recent.len(), 1);
        assert_eq!(loaded.recent[0].title, "Demo");
        assert_eq!(
            loaded.saved_position(Path::new(r"c:\videos\demo.mp4")),
            Some(245.5)
        );
        assert!((loaded.volume - 0.65).abs() < 1e-5);

        fs::remove_dir_all(&dir)?;
        Ok(())
    }
}

/// Coalesce changes while a slow profile drive is busy. Flush the final resume point at exit.
pub struct Writer {
    pending: std::sync::Arc<std::sync::Mutex<Option<Store>>>,
    wake: Option<std::sync::mpsc::SyncSender<()>>,
    task: Option<std::thread::JoinHandle<()>>,
}
impl Writer {
    pub fn new() -> Self {
        let (wake, rx) = std::sync::mpsc::sync_channel(1);
        let pending = std::sync::Arc::new(std::sync::Mutex::new(None::<Store>));
        let shared = pending.clone();
        let task = std::thread::spawn(move || {
            while rx.recv().is_ok() {
                let snapshot = shared.lock().unwrap().take();
                if let Some(store) = snapshot {
                    store.save();
                }
            }
        });
        Self {
            pending,
            wake: Some(wake),
            task: Some(task),
        }
    }
    pub fn save(&self, store: &Store) {
        *self.pending.lock().unwrap() = Some(store.clone());
        if let Some(wake) = &self.wake {
            let _ = wake.try_send(());
        }
    }
}
impl Drop for Writer {
    fn drop(&mut self) {
        self.wake.take();
        if let Some(task) = self.task.take() {
            let _ = task.join();
        }
    }
}
