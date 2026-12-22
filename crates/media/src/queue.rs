//! Playback queue: natural folder order, shuffle order, repeat modes, drag reordering,
//! and removal without interrupting the currently playing item.
use crate::probe::{self, Kind};
use glaze_app::glaze_ui::Image;
use std::{
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::Arc,
};

/// Queue repeat mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    One,
}

impl RepeatMode {
    pub fn cycle(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }
    pub fn tooltip(self) -> &'static str {
        match self {
            Self::Off => "Repeat: Off",
            Self::All => "Repeat: Queue",
            Self::One => "Repeat: One",
        }
    }
}

/// One media item in the queue.
#[derive(Debug, Clone)]
pub struct Track {
    pub path: PathBuf,
    pub kind: Kind,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration: Option<f64>,
    pub cover: Option<Arc<Image>>,
    pub cover_bytes: Option<Vec<u8>>,
    pub format_detail: Option<String>,
    pub dimensions: Option<(u32, u32)>,
    pub rotation: u16,
    pub hdr: bool,
}

impl Track {
    /// Creates a track from a file path with an immediate display title before metadata loads.
    pub fn from_path(path: PathBuf) -> Self {
        let kind = probe::classify(&path).unwrap_or(Kind::Video);
        let title = path
            .file_stem()
            .or_else(|| path.file_name())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        Self {
            path,
            kind,
            title,
            artist: String::new(),
            album: String::new(),
            duration: None,
            cover: None,
            cover_bytes: None,
            format_detail: None,
            dimensions: None,
            rotation: 0,
            hdr: false,
        }
    }

    pub fn file_name(&self) -> String {
        self.path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.title.clone())
    }

    /// Quiet secondary line under a track title: artist · album, or its folder name.
    pub fn subtitle(&self) -> String {
        match (self.artist.is_empty(), self.album.is_empty()) {
            (false, false) => format!("{} · {}", self.artist, self.album),
            (false, true) => self.artist.clone(),
            (true, false) => self.album.clone(),
            (true, true) => self
                .path
                .parent()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
        }
    }
}

/// Result of removing an item from the queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoveOutcome {
    /// The currently playing track stays active (its index was adjusted if needed).
    KeepPlaying,
    /// The removed item was playing; switch playback to the new `current` index.
    SwitchTo(usize),
    /// The queue is now empty.
    Empty,
}

#[derive(Debug, Default)]
pub struct Queue {
    pub items: Vec<Track>,
    pub current: usize,
    pub repeat: RepeatMode,
    pub shuffle: bool,
    /// Playback sequence of item indices when `shuffle` is enabled.
    order: Vec<usize>,
    seed: u64,
}

impl Queue {
    pub fn new() -> Self {
        Self {
            seed: 0x9E37_79B9_7F4A_7C15,
            ..Self::default()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn current_track(&self) -> Option<&Track> {
        self.items.get(self.current)
    }

    pub fn current_track_mut(&mut self) -> Option<&mut Track> {
        self.items.get_mut(self.current)
    }

    /// Replaces the queue with `items` and selects `start`.
    pub fn replace(&mut self, items: Vec<Track>, start: usize) {
        self.items = items;
        self.current = start.min(self.items.len().saturating_sub(1));
        self.rebuild_order();
    }

    /// Appends `more` tracks without interrupting the active track. Returns the first added index.
    pub fn append(&mut self, more: Vec<Track>) -> usize {
        let first = self.items.len();
        self.items.extend(more);
        if self.shuffle {
            self.rebuild_order();
        }
        first
    }

    /// Pin a requested song immediately after the current one, including during shuffle.
    pub fn play_next(&mut self, track: Track) {
        if self.shuffle && !self.is_empty() {
            let index = self.items.len();
            self.items.push(track);
            if let Some(i) = self.order.iter().position(|&x| x == self.current) {
                self.order.insert(i + 1, index);
                return;
            }
            self.rebuild_order();
        } else {
            self.insert(self.current + 1, vec![track]);
        }
    }

    pub fn insert(&mut self, index: usize, tracks: Vec<Track>) {
        let at = index.min(self.len());
        if !self.is_empty() && at <= self.current {
            self.current += tracks.len();
        }
        self.items.splice(at..at, tracks);
        self.rebuild_order();
    }

    /// Replaces a single-file queue with its folder siblings while keeping the current track's
    /// loaded metadata and active index intact.
    pub fn merge_siblings(&mut self, mut siblings: Vec<Track>) {
        if self.items.len() != 1 {
            return;
        }
        let Some(active) = self.items.first().cloned() else {
            return;
        };
        let Some(pos) = siblings
            .iter()
            .position(|t| same_path(&t.path, &active.path))
        else {
            return;
        };
        siblings[pos] = active;
        self.items = siblings;
        self.current = pos;
        self.rebuild_order();
    }

    pub fn toggle_shuffle(&mut self) {
        self.shuffle = !self.shuffle;
        self.rebuild_order();
    }

    pub fn cycle_repeat(&mut self) {
        self.repeat = self.repeat.cycle();
    }

    /// Moves track at `from` to `to`, keeping `current` pointing at the same playing track.
    pub fn move_item(&mut self, from: usize, to: usize) -> bool {
        if from >= self.items.len() || to >= self.items.len() || from == to {
            return false;
        }
        let item = self.items.remove(from);
        self.items.insert(to, item);
        self.current = if self.current == from {
            to
        } else if from < self.current && to >= self.current {
            self.current - 1
        } else if from > self.current && to <= self.current {
            self.current + 1
        } else {
            self.current
        };
        self.rebuild_order();
        true
    }

    /// Removes the track at `index` and reports whether playback needs to switch.
    pub fn remove(&mut self, index: usize) -> RemoveOutcome {
        if index >= self.items.len() {
            return RemoveOutcome::KeepPlaying;
        }
        self.items.remove(index);
        if self.items.is_empty() {
            self.current = 0;
            self.order.clear();
            return RemoveOutcome::Empty;
        }
        let outcome = if index == self.current {
            self.current = self.current.min(self.items.len() - 1);
            RemoveOutcome::SwitchTo(self.current)
        } else {
            if index < self.current {
                self.current -= 1;
            }
            RemoveOutcome::KeepPlaying
        };
        self.rebuild_order();
        outcome
    }

    /// Next track index. When `manual` is false (auto-advance on track end), Repeat One replays
    /// the current track; manual Next advances to the next track.
    pub fn next_index(&self, manual: bool) -> Option<usize> {
        if self.items.is_empty() {
            return None;
        }
        if !manual && self.repeat == RepeatMode::One {
            return Some(self.current);
        }
        if self.shuffle && self.order.len() == self.items.len() {
            let pos = self.order.iter().position(|&i| i == self.current)?;
            if pos + 1 < self.order.len() {
                return Some(self.order[pos + 1]);
            }
            return (self.repeat == RepeatMode::All || (manual && self.repeat == RepeatMode::One))
                .then(|| self.order[0]);
        }
        if self.current + 1 < self.items.len() {
            Some(self.current + 1)
        } else if self.repeat == RepeatMode::All {
            Some(0)
        } else {
            None
        }
    }

    /// Previous track index.
    pub fn prev_index(&self) -> Option<usize> {
        if self.items.is_empty() {
            return None;
        }
        if self.shuffle && self.order.len() == self.items.len() {
            let pos = self.order.iter().position(|&i| i == self.current)?;
            if pos > 0 {
                return Some(self.order[pos - 1]);
            }
            return (self.repeat == RepeatMode::All).then(|| *self.order.last().unwrap());
        }
        if self.current > 0 {
            Some(self.current - 1)
        } else if self.repeat == RepeatMode::All {
            Some(self.items.len() - 1)
        } else {
            None
        }
    }

    pub fn has_next(&self) -> bool {
        self.next_index(true).is_some()
    }

    pub fn has_prev(&self) -> bool {
        self.prev_index().is_some()
    }

    /// Rebuilds the shuffled sequence with `current` first so toggling shuffle never jumps.
    fn rebuild_order(&mut self) {
        self.order.clear();
        if !self.shuffle || self.items.is_empty() {
            return;
        }
        let mut rest: Vec<usize> = (0..self.items.len())
            .filter(|&i| i != self.current)
            .collect();
        // Deterministic xorshift64* Fisher-Yates shuffle.
        for i in (1..rest.len()).rev() {
            self.seed ^= self.seed >> 12;
            self.seed ^= self.seed << 25;
            self.seed ^= self.seed >> 27;
            let r = self.seed.wrapping_mul(0x2545_F491_4F6C_DD1D);
            let j = (r as usize) % (i + 1);
            rest.swap(i, j);
        }
        self.order.push(self.current);
        self.order.extend(rest);
    }
}

/// Scans `file`'s folder for supported media files in natural order (non-recursive).
pub fn scan_siblings(file: &Path) -> Vec<Track> {
    const HIDDEN_OR_SYSTEM: u32 = 0x2 | 0x4;
    const LIMIT: usize = 1000;
    let Some(folder) = file.parent() else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in entries.flatten() {
        let (Ok(ft), Ok(meta)) = (entry.file_type(), entry.metadata()) else {
            continue;
        };
        if ft.is_dir() || ft.is_symlink() || meta.file_attributes() & HIDDEN_OR_SYSTEM != 0 {
            continue;
        }
        let path = entry.path();
        if probe::is_media(&path) {
            found.push(Track::from_path(path));
            if found.len() >= LIMIT {
                break;
            }
        }
    }
    found.sort_by_cached_key(|t| natural_key(&t.file_name()));
    found
}

/// Expands a list of dropped or passed paths (files and folders) into playable tracks.
pub fn expand_paths(paths: &[PathBuf]) -> Vec<Track> {
    let mut tracks = Vec::new();
    for path in paths {
        if path.is_dir() {
            let Ok(entries) = std::fs::read_dir(path) else {
                continue;
            };
            let mut dir_tracks: Vec<Track> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_file() && (probe::is_media(p) || playlist(p)))
                .flat_map(|p| if playlist(&p) { read_list(&p) } else { vec![p] })
                .map(Track::from_path)
                .collect();
            dir_tracks.sort_by_cached_key(|t| natural_key(&t.file_name()));
            tracks.extend(dir_tracks);
        } else if playlist(path) {
            tracks.extend(read_list(path).into_iter().map(Track::from_path));
        } else if probe::is_media(path) {
            tracks.push(Track::from_path(path.clone()));
        }
    }
    tracks
}

/// Natural sort key: `"Episode 9.mp4"` before `"Episode 10.mp4"`.
pub fn natural_key(name: &str) -> Vec<(u64, String)> {
    let mut parts = Vec::new();
    let mut rest = name;
    while !rest.is_empty() {
        let words = rest
            .find(|c: char| c.is_ascii_digit())
            .unwrap_or(rest.len());
        let digits = rest[words..]
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len() - words);
        let number = rest[words..words + digits].parse().unwrap_or(0);
        parts.push((0, rest[..words].to_lowercase()));
        if digits > 0 {
            parts.push((number, String::new()));
        }
        rest = &rest[words + digits..];
    }
    parts
}

/// Case-insensitive Windows path comparison.
pub fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy()
        .eq_ignore_ascii_case(&b.to_string_lossy())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(name: &str) -> Track {
        Track::from_path(PathBuf::from(name))
    }

    #[test]
    fn natural_order_sorts_numbers_as_people_count() {
        let mut names = ["Ep 10.mp4", "ep 2.mp4", "Ep 1.mp4", "ep 11.mp4", "Ep 9.mp4"];
        names.sort_by_cached_key(|n| natural_key(n));
        assert_eq!(
            names,
            ["Ep 1.mp4", "ep 2.mp4", "Ep 9.mp4", "Ep 10.mp4", "ep 11.mp4"]
        );
    }

    #[test]
    fn drag_reorder_keeps_active_track_playing() {
        let mut q = Queue::new();
        q.replace(
            vec![
                track("a.mp4"),
                track("b.mp4"),
                track("c.mp4"),
                track("d.mp4"),
            ],
            1,
        );
        assert_eq!(q.current_track().unwrap().title, "b");

        // Move active item to the end.
        assert!(q.move_item(1, 3));
        assert_eq!(q.current, 3);
        assert_eq!(q.current_track().unwrap().title, "b");

        // Move item above active to after active? Move index 0 to index 2.
        assert!(q.move_item(0, 2));
        assert_eq!(q.current, 3);
        assert_eq!(q.current_track().unwrap().title, "b");

        // Move last item (active) to 0.
        assert!(q.move_item(3, 0));
        assert_eq!(q.current, 0);
        assert_eq!(q.current_track().unwrap().title, "b");
    }

    #[test]
    fn remove_updates_current_and_signals_switch_when_needed() {
        let mut q = Queue::new();
        q.replace(vec![track("a.mp3"), track("b.mp3"), track("c.mp3")], 1);
        assert_eq!(q.remove(0), RemoveOutcome::KeepPlaying);
        assert_eq!(q.current, 0);
        assert_eq!(q.current_track().unwrap().title, "b");

        assert_eq!(q.remove(0), RemoveOutcome::SwitchTo(0));
        assert_eq!(q.current_track().unwrap().title, "c");

        assert_eq!(q.remove(0), RemoveOutcome::Empty);
        assert!(q.is_empty());
    }

    #[test]
    fn repeat_and_shuffle_advance_predictably() {
        let mut q = Queue::new();
        q.replace(vec![track("1.mp3"), track("2.mp3"), track("3.mp3")], 2);
        assert_eq!(q.next_index(false), None);
        q.repeat = RepeatMode::All;
        assert_eq!(q.next_index(false), Some(0));
        q.repeat = RepeatMode::One;
        assert_eq!(q.next_index(false), Some(2));
        assert_eq!(q.next_index(true), None);

        q.repeat = RepeatMode::Off;
        q.current = 0;
        q.toggle_shuffle();
        assert_eq!(q.order[0], 0);
        assert_eq!(q.order.len(), 3);
        let next = q.next_index(false).unwrap();
        assert_ne!(next, 0);
    }
}

pub fn playlist(p: &Path) -> bool {
    p.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("m3u8") || e.eq_ignore_ascii_case("m3u"))
}
pub fn read_list(path: &Path) -> Vec<PathBuf> {
    use std::io::{BufRead, BufReader, Read};
    let Ok(f) = std::fs::File::open(path) else {
        return vec![];
    };
    BufReader::new(f.take(16 * 1024 * 1024))
        .lines()
        .map_while(Result::ok)
        .filter_map(|line| {
            let name = line.trim_start_matches('\u{feff}').trim();
            if name.starts_with('#')
                || name.is_empty()
                || name.contains("://")
                || name.starts_with(r"\\")
                || name.starts_with("//")
            {
                return None;
            }
            let file = path.parent()?.join(name);
            probe::is_media(&file).then_some(file)
        })
        .take(100_000)
        .collect()
}
pub fn write_list(path: &Path, tracks: &[PathBuf]) -> std::io::Result<()> {
    use std::io::Write;
    let mut writer = std::io::BufWriter::new(std::fs::File::create_new(path)?);
    writeln!(writer, "#EXTM3U")?;
    for track in tracks {
        let local = path
            .parent()
            .and_then(|dir| track.strip_prefix(dir).ok())
            .unwrap_or(track);
        if local.to_string_lossy().starts_with('#') {
            write!(writer, ".\\")?;
        }
        writeln!(writer, "{}", local.display())?;
    }
    writer.flush()
}
#[test]
fn playlist_round_trip() -> std::io::Result<()> {
    let dir = std::env::temp_dir();
    let p = dir.join(format!("Night-{}.m3u8", std::process::id()));
    let paths = [dir.join("a.flac"), dir.join("#2 – سهرة.mp3")];
    write_list(&p, &paths)?;
    assert!(write_list(&p, &paths).is_err());
    assert_eq!(read_list(&p), paths);
    Ok(())
}

#[test]
fn queue_insertion_and_shuffled_next_keep_the_current_track() {
    let mut q = Queue::new();
    q.replace(
        ["a", "b", "c"].map(|p| Track::from_path(p.into())).into(),
        1,
    );
    q.insert(1, vec![Track::from_path("extra".into())]);
    assert_eq!(q.current_track().unwrap().title, "b");
    q.toggle_shuffle();
    q.play_next(Track::from_path("requested".into()));
    assert_eq!(q.items[q.next_index(false).unwrap()].title, "requested");
}
