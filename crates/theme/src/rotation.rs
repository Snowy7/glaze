//! Which wallpaper comes next when they change by themselves (`config.rotation`). Core keeps the
//! schedule; its tray, the desktop menu and Studio ask for the next one now.

#[cfg(feature = "get")]
use std::hash::{BuildHasher, RandomState};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use glaze_config::{Config, RotateFrom, Rotation};
use serde::{Deserialize, Serialize};

/// What outlives a restart: when the wallpaper last changed, and which were shown in this round.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    theme: String,
    /// Seconds since 1970.
    changed: u64,
    shown: Vec<String>,
}

impl Record {
    fn path() -> Result<PathBuf> {
        let local = std::env::var_os("LOCALAPPDATA").context("LOCALAPPDATA is not set")?;
        Ok(Path::new(&local).join("glaze").join("rotation.json"))
    }

    /// The saved record. Losing it only starts a new round.
    pub fn load() -> Self {
        Self::path()
            .and_then(|path| Ok(std::fs::read(path)?))
            .and_then(|json| Ok(serde_json::from_slice(&json)?))
            .unwrap_or_default()
    }

    pub fn save(&self) -> Result<()> {
        let path = Self::path()?;
        std::fs::create_dir_all(path.parent().context("no folder")?)?;
        std::fs::write(path, serde_json::to_vec(self)?)?;
        Ok(())
    }

    /// Takes in the wallpaper that is on now, whoever chose it. True when it is another one, whose
    /// time starts over.
    pub fn follow(&mut self, theme: &str, now: SystemTime) -> bool {
        if self.theme == theme {
            return false;
        }
        self.theme = theme.to_owned();
        self.changed = seconds(now);
        self.shown.retain(|shown| shown != theme);
        self.shown.push(theme.to_owned());
        true
    }

    /// How long the current wallpaper stays, or `None` when they don't change by themselves.
    pub fn left(&self, rotation: &Rotation, now: SystemTime) -> Option<Duration> {
        let every = u64::from(rotation.every) * 60;
        // A clock set back must not keep one wallpaper for years.
        let due = self.changed.min(seconds(now)) + every;
        (every > 0).then(|| Duration::from_secs(due.saturating_sub(seconds(now))))
    }

    /// The next of `choices`, or `None` when there is no other. `random` decides a shuffled round.
    fn next<'a>(&mut self, choices: &'a [String], shuffle: bool, random: u64) -> Option<&'a String> {
        let others: Vec<_> = choices.iter().filter(|name| **name != self.theme).collect();
        if !shuffle {
            let after = choices.iter().position(|name| *name == self.theme).map_or(0, |i| i + 1);
            return choices[after..].first().or(others.first().copied());
        }
        let mut fresh: Vec<_> = others.iter().filter(|name| !self.shown.contains(name)).collect();
        if fresh.is_empty() {
            self.shown = vec![self.theme.clone()];
            fresh = others.iter().collect();
        }
        let pick = (random % fresh.len().max(1) as u64) as usize;
        fresh.get(pick).map(|name| **name)
    }
}

fn seconds(at: SystemTime) -> u64 {
    at.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}

/// The wallpapers to go through, by name, as `config.theme` writes them.
pub fn choices(from: RotateFrom) -> Vec<String> {
    let found = |name: &String| {
        crate::locate(Some(name)).and_then(crate::LoadedTheme::load).is_ok()
    };
    if from == RotateFrom::Favorites {
        let favorites: Vec<_> = favorites().into_iter().filter(found).collect();
        if favorites.len() > 1 {
            return favorites;
        }
    }
    let mut all: Vec<String> = crate::theme_roots().iter().flat_map(|root| gallery(root)).collect();
    all.sort_by_key(|name| name.to_lowercase());
    all.dedup();
    all
}

/// The hearts in Studio, from its own settings.
fn favorites() -> Vec<String> {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Studio {
        favourite_wallpapers: Vec<String>,
    }
    glaze_config::dir()
        .ok()
        .and_then(|dir| std::fs::read(dir.join("studio.json")).ok())
        .and_then(|json| serde_json::from_slice::<Studio>(&json).ok())
        .unwrap_or_default()
        .favourite_wallpapers
}

/// The wallpapers one folder offers: those that load and aren't kept out of the gallery.
fn gallery(root: &Path) -> Vec<String> {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Entry {
        id: String,
        hidden: bool,
    }
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct Catalog {
        themes: Vec<Entry>,
    }
    let catalog: Catalog = std::fs::read(root.join("catalog.json"))
        .ok()
        .and_then(|json| serde_json::from_slice(&json).ok())
        .unwrap_or_default();
    let folders = std::fs::read_dir(root).into_iter().flatten().flatten();
    folders
        .filter(|entry| entry.path().join(crate::MANIFEST).is_file())
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| !name.starts_with('.'))
        .filter(|name| !catalog.themes.iter().any(|theme| theme.id == *name && theme.hidden))
        .filter(|name| crate::LoadedTheme::load(root.join(name)).is_ok_and(|t| !t.theme.hidden))
        .collect()
}

/// The wallpaper to change to now, as `config.theme` writes it. This can take a while: files of
/// it that Setup left out are fetched first, so the desktop goes from one whole picture to
/// another. Without a connection it is one that is here already.
#[cfg(feature = "get")]
pub fn pick(config: &Config) -> Option<String> {
    let mut record = Record::load();
    record.follow(&config.theme, SystemTime::now());
    let random = RandomState::new().hash_one(seconds(SystemTime::now()));
    let mut choices = choices(config.rotation.from);
    let folder = |name: &str| crate::locate(Some(name)).unwrap_or_default();
    let mut next = record.next(&choices, config.rotation.shuffle, random).cloned();
    if next.as_ref().is_some_and(|name| crate::media::get(&folder(name), || true).is_err()) {
        choices.retain(|name| crate::media::missing(&folder(name)).is_empty());
        next = record.next(&choices, config.rotation.shuffle, random).cloned();
    }
    // `next` may have started a new round. Without the record the next change only starts another.
    let _ = record.save();
    next
}

/// Puts the next wallpaper on the desktop. False when there is no other to show.
#[cfg(feature = "get")]
pub fn change() -> Result<bool> {
    let mut config = Config::load()?;
    let Some(next) = pick(&config) else {
        return Ok(false);
    };
    config.theme = next;
    config.wallpaper_enabled = true;
    config.save()?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn a_shuffled_round_shows_each_once_and_the_next_round_starts_with_another() {
        let choices = names(&["a", "b", "c", "d"]);
        let mut record = Record::default();
        let now = SystemTime::now();
        record.follow("b", now);
        let mut last = "b".to_owned();
        for round in 0..50 {
            let mut seen = if round == 0 { vec![last.clone()] } else { Vec::new() };
            while seen.len() < if round == 0 { 4 } else { 3 } {
                let next = record.next(&choices, true, round * 7 + seen.len() as u64).unwrap().clone();
                assert_ne!(next, last, "never the same twice in a row");
                assert!(!seen.contains(&next), "{next} came back early in {seen:?}");
                record.follow(&next, now);
                seen.push(next.clone());
                last = next;
            }
        }
    }

    #[test]
    fn in_order_it_goes_by_name_and_around() {
        let choices = names(&["a", "b", "c"]);
        let mut record = Record::default();
        let mut next = |theme: &str| {
            record.follow(theme, SystemTime::now());
            record.next(&choices, false, 0).cloned().unwrap()
        };
        assert_eq!([next("a"), next("b"), next("c")], ["b", "c", "a"]);
        assert_eq!(next("one of yours"), "a", "from outside the list it starts at the top");
    }

    #[test]
    fn with_nothing_else_to_show_it_stays() {
        let mut record = Record::default();
        record.follow("a", SystemTime::now());
        for shuffle in [true, false] {
            assert_eq!(record.next(&names(&["a"]), shuffle, 3), None);
            assert_eq!(record.next(&[], shuffle, 3), None);
        }
    }

    #[test]
    fn choosing_a_wallpaper_yourself_starts_its_time_over() {
        let hour = Duration::from_secs(3600);
        let rotation = Rotation { every: 60, ..Default::default() };
        let start = UNIX_EPOCH + hour * 1_000;
        let mut record = Record::default();
        assert!(record.follow("a", start));
        assert_eq!(record.left(&rotation, start), Some(hour));
        assert_eq!(record.left(&rotation, start + hour * 5), Some(Duration::ZERO), "overdue after sleep");
        assert!(!record.follow("a", start + hour / 2), "a saved setting is not a new wallpaper");
        assert_eq!(record.left(&rotation, start + hour / 2), Some(hour / 2));
        assert!(record.follow("b", start + hour / 2));
        assert_eq!(record.left(&rotation, start + hour / 2), Some(hour));
        assert_eq!(record.left(&rotation, start - hour * 9), Some(hour), "the clock was set back");
        assert_eq!(record.left(&Rotation::default(), start), None);
    }
}
