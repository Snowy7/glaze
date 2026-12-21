//! Local read-only Steam and Epic Games provider, plus Epic's cached weekly free-games feed.
//!
//! Never reads tokens, session files, or friends lists. Never launches a game or client on its
//! own; play actions only run on explicit user clicks. Updates arrive via Windows registry and
//! directory change notifications (no polling timers).

pub mod epic;
pub mod steam;
pub mod vdf;
mod watch;

use super::{Action, Availability, Data, Publish};
use anyhow::Result;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tokio::sync::{Notify, mpsc};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Steam,
    Epic,
}

/// Where cover artwork comes from: a local file in Steam's cache or an HTTPS URL for Epic's
/// weekly free-games feed.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ArtSource {
    Local(PathBuf),
    Remote(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateProgress {
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub paused: bool,
    pub label: String,
}

impl UpdateProgress {
    pub fn fraction(&self) -> Option<f32> {
        (self.bytes_total > 0)
            .then(|| (self.bytes_done as f64 / self.bytes_total as f64).clamp(0.0, 1.0) as f32)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Game {
    pub platform: Platform,
    pub id: String,
    pub name: String,
    pub launch_url: String,
    /// Unix timestamp in seconds (0 if unknown / never played).
    pub last_played: u64,
    /// Total playtime in minutes (0 if unknown).
    pub playtime_minutes: u64,
    pub size_bytes: u64,
    pub running: bool,
    pub update: Option<UpdateProgress>,
    /// Portrait-preferred cover art (falls back to wide if portrait is missing).
    pub cover_art: Option<ArtSource>,
    /// Landscape-preferred art (falls back to portrait if wide is missing).
    pub wide_art: Option<ArtSource>,
    /// Small square icon file suitable for launcher rows (never full-size posters).
    pub icon_path: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FreeGame {
    pub id: String,
    pub title: String,
    /// UTC Unix timestamp in milliseconds when the free promotion ends.
    pub end_at_ms: i64,
    pub store_url: String,
    pub cover_art: Option<ArtSource>,
    pub wide_art: Option<ArtSource>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SteamLibrary {
    pub installed: bool,
    pub games: Vec<Game>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EpicLibrary {
    pub installed: bool,
    pub games: Vec<Game>,
    pub free_games: Vec<FreeGame>,
    pub free_fetched_at_ms: Option<i64>,
    pub free_expires_at_ms: Option<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub steam: SteamLibrary,
    pub epic: EpicLibrary,
    pub free_games_error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GamesAction {
    /// Fetch Epic's weekly free games if the disk cache is missing or expired.
    EnsureEpicFree,
    /// Force a fresh rescan of local libraries (and Epic free games if expired).
    Refresh,
}

/// Compact installed-game record exposed to the shell launcher without loading playtime logs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LauncherGame {
    pub platform: Platform,
    pub id: String,
    pub name: String,
    pub launch_url: String,
    pub icon: Option<PathBuf>,
}

struct LauncherCache {
    at: Instant,
    games: Vec<LauncherGame>,
}

/// Fast local-only scan of installed Steam & Epic games for the launcher. Skips `localconfig.vdf`
/// and network I/O, and reuses its result for 30 seconds so rapid launcher opens stay instant.
pub fn launcher_games() -> Vec<LauncherGame> {
    static CACHE: OnceLock<Mutex<Option<LauncherCache>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = cache.lock()
        && let Some(hit) = guard.as_ref()
        && hit.at.elapsed() < Duration::from_secs(30)
    {
        return hit.games.clone();
    }
    let mut out = Vec::new();
    let (steam_root, _) = steam::read_registry();
    if let Some(root) = steam_root {
        let scan = steam::scan_root(&root, None, false);
        for g in scan.library.games {
            out.push(LauncherGame {
                platform: Platform::Steam,
                id: g.id,
                name: g.name,
                launch_url: g.launch_url,
                icon: g.icon_path,
            });
        }
    }
    if let Some(dir) = epic::default_manifests_dir() {
        let epic_lib = epic::scan_manifests(&dir, false);
        for g in epic_lib.games {
            out.push(LauncherGame {
                platform: Platform::Epic,
                id: g.id,
                name: g.name,
                launch_url: g.launch_url,
                icon: g.icon_path,
            });
        }
    }
    if let Ok(mut guard) = cache.lock() {
        *guard = Some(LauncherCache {
            at: Instant::now(),
            games: out.clone(),
        });
    }
    out
}

/// Formats playtime minutes into a compact human string (`"155h"`, `"42m"`, `""` if zero).
pub fn format_playtime(minutes: u64) -> String {
    match minutes {
        0 => String::new(),
        1..60 => format!("{minutes}m"),
        m if m < 600 => {
            let hours = m / 60;
            let rem = m % 60;
            if rem >= 30 {
                format!("{hours}.5h")
            } else {
                format!("{hours}h")
            }
        }
        m => format!("{}h", m / 60),
    }
}

fn scan_local(free_cache: Option<&epic::FreeGamesCache>) -> (Snapshot, Vec<PathBuf>) {
    let (steam_root, running_id) = steam::read_registry();
    let mut watch_dirs = Vec::new();
    let steam_lib = match steam_root {
        Some(root) => {
            let scan = steam::scan_root(&root, running_id, true);
            watch_dirs.extend(scan.watch_dirs);
            scan.library
        }
        None => SteamLibrary::default(),
    };

    let epic_dir = epic::default_manifests_dir();
    let epic_installed = epic::launcher_installed(epic_dir.as_deref());
    let mut epic_lib = match epic_dir {
        Some(dir) => {
            if dir.is_dir() {
                watch_dirs.push(dir.clone());
            }
            epic::scan_manifests(&dir, epic_installed)
        }
        None => EpicLibrary {
            installed: epic_installed,
            ..Default::default()
        },
    };

    if let Some(cached) = free_cache {
        epic_lib.free_games = cached.games.clone();
        epic_lib.free_fetched_at_ms = Some(cached.fetched_at_ms);
        epic_lib.free_expires_at_ms = Some(cached.expires_at_ms);
    }

    (
        Snapshot {
            steam: steam_lib,
            epic: epic_lib,
            free_games_error: None,
        },
        watch_dirs,
    )
}

/// Event-driven games provider loop: scans local files on startup and whenever Windows registry
/// or directory change notifications fire. Fetches Epic's free-games feed only on explicit
/// `GamesAction::EnsureEpicFree` (when a visible Epic widget sees an expired/missing cache).
pub(crate) async fn run(
    publish: &Publish,
    commands: &mut mpsc::Receiver<Action>,
) -> Result<()> {
    let cache_path = epic::free_games_cache_path();
    let mut free_cache = cache_path
        .as_deref()
        .and_then(epic::load_free_games_cache);
    let mut free_error: Option<String> = None;

    let (mut snapshot, mut watch_dirs) = tokio::task::spawn_blocking({
        let cache = free_cache.clone();
        move || scan_local(cache.as_ref())
    })
    .await?;
    snapshot.free_games_error = free_error.clone();
    publish.set(Availability::Live, Some(Data::Games(snapshot)));
    publish.delivered();

    let changed = Arc::new(Notify::new());
    let mut watcher = watch::Watcher::start(watch_dirs.clone(), changed.clone());

    loop {
        tokio::select! {
            _ = changed.notified() => {
                let cache = free_cache.clone();
                let (mut next, next_dirs) = tokio::task::spawn_blocking(move || scan_local(cache.as_ref())).await?;
                next.free_games_error = free_error.clone();
                if next_dirs != watch_dirs {
                    watch_dirs = next_dirs;
                    watcher = watch::Watcher::start(watch_dirs.clone(), changed.clone());
                }
                publish.set(Availability::Live, Some(Data::Games(next)));
                publish.delivered();
            }
            cmd = commands.recv() => {
                let Some(cmd) = cmd else { break };
                let Action::Games(action) = cmd else { continue };
                match action {
                    GamesAction::EnsureEpicFree => {
                        let now_ms = Utc::now().timestamp_millis();
                        // Re-check disk cache first in case another process updated it.
                        if free_cache.as_ref().is_none_or(|c| !c.is_fresh(now_ms))
                            && let Some(path) = cache_path.as_deref()
                            && let Some(disk) = epic::load_free_games_cache(path)
                            && disk.is_fresh(now_ms)
                        {
                            free_cache = Some(disk);
                        }
                        if free_cache.as_ref().is_none_or(|c| !c.is_fresh(now_ms)) {
                            let path_owned = cache_path.clone();
                            let fetched = tokio::task::spawn_blocking(move || {
                                let fresh = epic::fetch_free_games(now_ms)?;
                                if let Some(path) = path_owned.as_deref() {
                                    let _ = epic::save_free_games_cache(path, &fresh);
                                }
                                Ok::<_, anyhow::Error>(fresh)
                            })
                            .await?;
                            match fetched {
                                Ok(fresh) => {
                                    free_cache = Some(fresh);
                                    free_error = None;
                                }
                                Err(e) => {
                                    log::debug!("epic free games fetch: {e:#}");
                                    free_error = Some("Couldn't reach Epic Games Store".into());
                                }
                            }
                        }
                        let cache = free_cache.clone();
                        let (mut next, _) = tokio::task::spawn_blocking(move || scan_local(cache.as_ref())).await?;
                        next.free_games_error = free_error.clone();
                        publish.set(Availability::Live, Some(Data::Games(next)));
                        publish.delivered();
                    }
                    GamesAction::Refresh => {
                        let cache = free_cache.clone();
                        let (mut next, next_dirs) = tokio::task::spawn_blocking(move || scan_local(cache.as_ref())).await?;
                        next.free_games_error = free_error.clone();
                        if next_dirs != watch_dirs {
                            watch_dirs = next_dirs;
                            watcher = watch::Watcher::start(watch_dirs.clone(), changed.clone());
                        }
                        publish.set(Availability::Live, Some(Data::Games(next)));
                        publish.delivered();
                    }
                }
            }
        }
    }
    drop(watcher);
    Ok(())
}

#[cfg(test)]
mod tests;
