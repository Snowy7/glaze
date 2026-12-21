//! Read-only Steam discovery: registry install path & running app, `libraryfolders.vdf`,
//! `appmanifest_*.acf`, `userdata/*/config/localconfig.vdf` (playtime & last played only),
//! and `appcache/librarycache` art in flat, per-app, and per-app-hash layouts.

use super::{ArtSource, Game, Platform, SteamLibrary, UpdateProgress, vdf};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Steamworks Common Redistributables is installed alongside almost every library as shared
/// runtime files rather than a playable game.
const SKIP_APP_IDS: &[&str] = &["228980"];
const STEAM_ID64_BASE: u64 = 76_561_197_960_265_728;

// Steam EAppState bit flags from appmanifest_*.acf `StateFlags`.
const STATE_UPDATE_REQUIRED: u32 = 2;
const STATE_UNINSTALLING: u32 = 16;
const STATE_UPDATE_RUNNING: u32 = 1024;
const STATE_UPDATE_PAUSED: u32 = 2048;
const STATE_UPDATE_STARTED: u32 = 4096;
const STATE_VALIDATING: u32 = 131_072;
const STATE_PREALLOCATING: u32 = 524_288;
const STATE_DOWNLOADING: u32 = 1_048_576;
const STATE_STAGING: u32 = 2_097_152;
const STATE_COMMITTING: u32 = 4_194_304;

/// Directories to watch for Steam library/playtime changes.
#[derive(Clone, Debug, Default)]
pub struct SteamScan {
    pub library: SteamLibrary,
    pub watch_dirs: Vec<PathBuf>,
}

/// Reads Steam's install path and `RunningAppID` from the Windows registry (read-only).
pub fn read_registry() -> (Option<PathBuf>, Option<u32>) {
    #[cfg(windows)]
    {
        use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
        let path = read_reg_string(HKEY_CURRENT_USER, r"Software\Valve\Steam", "SteamPath")
            .or_else(|| {
                read_reg_string(
                    HKEY_LOCAL_MACHINE,
                    r"SOFTWARE\WOW6432Node\Valve\Steam",
                    "InstallPath",
                )
            })
            .or_else(|| read_reg_string(HKEY_LOCAL_MACHINE, r"SOFTWARE\Valve\Steam", "InstallPath"))
            .filter(|s| !s.trim().is_empty())
            .map(normalize_path);
        let running = read_reg_dword(HKEY_CURRENT_USER, r"Software\Valve\Steam", "RunningAppID")
            .filter(|&id| id != 0);
        (path, running)
    }
    #[cfg(not(windows))]
    {
        (None, None)
    }
}

/// Scans a Steam installation from disk without touching the registry or network.
pub fn scan_root(steam_root: &Path, running_app_id: Option<u32>, include_playtime: bool) -> SteamScan {
    if !steam_root.is_dir() {
        return SteamScan::default();
    }
    let libraries = discover_library_roots(steam_root);
    let mut watch_dirs = Vec::new();
    let mut seen_watch = HashSet::new();
    let mut push_watch = |dir: PathBuf| {
        if dir.is_dir() && seen_watch.insert(dir.to_string_lossy().to_lowercase()) {
            watch_dirs.push(dir);
        }
    };

    let mut per_account: HashMap<u64, HashMap<String, vdf::AppPlayInfo>> = HashMap::new();
    if include_playtime {
        let userdata = steam_root.join("userdata");
        if let Ok(entries) = std::fs::read_dir(&userdata) {
            for entry in entries.flatten().take(32) {
                let path = entry.path();
                if !path.is_dir() {
                    continue;
                }
                let Some(account_id) = entry
                    .file_name()
                    .to_str()
                    .and_then(|s| s.parse::<u64>().ok())
                else {
                    continue;
                };
                let config_dir = path.join("config");
                push_watch(config_dir.clone());
                let localconfig = config_dir.join("localconfig.vdf");
                if let Ok(text) = std::fs::read_to_string(&localconfig) {
                    match vdf::parse_localconfig_apps(&text) {
                        Ok(apps) => {
                            per_account.insert(account_id, apps.into_iter().collect());
                        }
                        Err(e) => {
                            log::debug!("steam: skipping unreadable {}: {e:#}", localconfig.display());
                        }
                    }
                }
            }
        }
    }

    let librarycache = steam_root.join("appcache").join("librarycache");
    let mut games = Vec::new();
    let mut seen_ids = HashSet::new();

    for lib_root in &libraries {
        let steamapps = lib_root.join("steamapps");
        push_watch(steamapps.clone());
        let Ok(entries) = std::fs::read_dir(&steamapps) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let lower = file_name.to_ascii_lowercase();
            if !(lower.starts_with("appmanifest_") && lower.ends_with(".acf")) {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_file() || meta.len() > 2 * 1024 * 1024 {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let Some(parsed) = parse_manifest(&text) else {
                log::debug!("steam: skipping broken manifest {}", path.display());
                continue;
            };
            if !seen_ids.insert(parsed.appid.clone()) {
                continue;
            }
            let play = lookup_play_info(&per_account, &parsed.appid, parsed.last_owner);
            let last_played = parsed.last_played.max(play.last_played);
            let (cover_art, wide_art, icon_path) = find_art(&librarycache, &parsed.appid);
            let running = running_app_id
                .is_some_and(|id| parsed.appid.parse::<u32>().ok() == Some(id));
            games.push(Game {
                platform: Platform::Steam,
                launch_url: format!("steam://rungameid/{}", parsed.appid),
                id: parsed.appid,
                name: parsed.name,
                last_played,
                playtime_minutes: play.playtime_minutes,
                size_bytes: parsed.size_on_disk,
                running,
                update: parsed.update,
                cover_art: cover_art.map(ArtSource::Local),
                wide_art: wide_art.map(ArtSource::Local),
                icon_path,
            });
        }
    }

    sort_games(&mut games);
    SteamScan {
        library: SteamLibrary {
            installed: true,
            games,
        },
        watch_dirs,
    }
}

/// Discovers all Steam library roots from `libraryfolders.vdf`, always including `steam_root`.
pub fn discover_library_roots(steam_root: &Path) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let mut seen = HashSet::new();
    let mut add = |p: PathBuf| {
        let key = p.to_string_lossy().to_lowercase();
        if seen.insert(key) {
            roots.push(p);
        }
    };
    add(steam_root.to_path_buf());

    let vdf_path = steam_root.join("steamapps").join("libraryfolders.vdf");
    let Ok(text) = std::fs::read_to_string(&vdf_path) else {
        return roots;
    };
    let Ok(root) = vdf::parse(&text) else {
        log::debug!("steam: unreadable {}", vdf_path.display());
        return roots;
    };
    let Some(section) = root
        .get("libraryfolders")
        .or_else(|| root.get("LibraryFolders"))
        .and_then(vdf::Node::as_section)
    else {
        return roots;
    };
    for (key, node) in section {
        if !key.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        // Modern VDF: `"1" { "path" "D:\\SteamLibrary" ... }`
        // Legacy VDF: `"1" "D:\\SteamLibrary"`
        let path_str = node
            .get("path")
            .and_then(vdf::Node::as_str)
            .or_else(|| node.as_str());
        if let Some(raw) = path_str.filter(|s| !s.trim().is_empty()) {
            add(normalize_path(raw));
        }
    }
    roots
}

struct ParsedManifest {
    appid: String,
    name: String,
    last_played: u64,
    size_on_disk: u64,
    last_owner: Option<u64>,
    update: Option<UpdateProgress>,
}

/// Parses one `appmanifest_*.acf` file. Returns `None` for broken, non-game, or uninstalling apps.
fn parse_manifest(text: &str) -> Option<ParsedManifest> {
    let root = vdf::parse(text).ok()?;
    let state = root.get("AppState")?;
    let appid = state.get("appid")?.as_str()?.trim().to_owned();
    if appid.is_empty()
        || !appid.bytes().all(|b| b.is_ascii_digit())
        || SKIP_APP_IDS.contains(&appid.as_str())
    {
        return None;
    }
    let name = state.get("name")?.as_str()?.trim().to_owned();
    if name.is_empty() {
        return None;
    }
    let flags = state.get("StateFlags").and_then(vdf::Node::as_u32).unwrap_or(0);
    if flags & STATE_UNINSTALLING != 0 {
        return None;
    }
    let last_played = state
        .get("LastPlayed")
        .and_then(vdf::Node::as_u64)
        .unwrap_or(0);
    let size_on_disk = state
        .get("SizeOnDisk")
        .and_then(vdf::Node::as_u64)
        .unwrap_or(0);
    let last_owner = state
        .get("LastOwner")
        .and_then(vdf::Node::as_u64)
        .and_then(|steam64| steam64.checked_sub(STEAM_ID64_BASE));
    let bytes_to_download = state
        .get("BytesToDownload")
        .and_then(vdf::Node::as_u64)
        .unwrap_or(0);
    let bytes_downloaded = state
        .get("BytesDownloaded")
        .and_then(vdf::Node::as_u64)
        .unwrap_or(0);
    let bytes_to_stage = state
        .get("BytesToStage")
        .and_then(vdf::Node::as_u64)
        .unwrap_or(0);
    let bytes_staged = state
        .get("BytesStaged")
        .and_then(vdf::Node::as_u64)
        .unwrap_or(0);

    let update = update_progress(
        flags,
        bytes_downloaded,
        bytes_to_download,
        bytes_staged,
        bytes_to_stage,
    );

    Some(ParsedManifest {
        appid,
        name,
        last_played,
        size_on_disk,
        last_owner,
        update,
    })
}

fn update_progress(
    flags: u32,
    bytes_downloaded: u64,
    bytes_to_download: u64,
    bytes_staged: u64,
    bytes_to_stage: u64,
) -> Option<UpdateProgress> {
    const ACTIVE_MASK: u32 = STATE_UPDATE_RUNNING
        | STATE_UPDATE_STARTED
        | STATE_VALIDATING
        | STATE_PREALLOCATING
        | STATE_DOWNLOADING
        | STATE_STAGING
        | STATE_COMMITTING;

    let active = (flags & ACTIVE_MASK) != 0;
    let paused = (flags & STATE_UPDATE_PAUSED) != 0 && !active;
    let queued = (flags & STATE_UPDATE_REQUIRED) != 0
        && !active
        && !paused
        && bytes_to_download > 0
        && bytes_downloaded < bytes_to_download;

    if !active && !paused && !queued {
        return None;
    }

    let (done, total) = if (flags & STATE_STAGING) != 0 && bytes_to_stage > 0 {
        (bytes_staged.min(bytes_to_stage), bytes_to_stage)
    } else if bytes_to_download > 0 {
        (bytes_downloaded.min(bytes_to_download), bytes_to_download)
    } else if bytes_to_stage > 0 {
        (bytes_staged.min(bytes_to_stage), bytes_to_stage)
    } else {
        (0, 0)
    };

    let percent = (total > 0).then(|| ((done as f64 / total as f64) * 100.0).round().clamp(0.0, 100.0) as u8);
    let label = if paused {
        match percent {
            Some(p) => format!("Paused · {p}%"),
            None => "Update paused".into(),
        }
    } else if queued {
        "Update queued".into()
    } else if (flags & STATE_VALIDATING) != 0 {
        match percent {
            Some(p) => format!("Validating · {p}%"),
            None => "Validating".into(),
        }
    } else {
        match percent {
            Some(p) => format!("Updating · {p}%"),
            None => "Updating".into(),
        }
    };

    Some(UpdateProgress {
        bytes_done: done,
        bytes_total: total,
        paused,
        label,
    })
}

fn lookup_play_info(
    per_account: &HashMap<u64, HashMap<String, vdf::AppPlayInfo>>,
    appid: &str,
    last_owner: Option<u64>,
) -> vdf::AppPlayInfo {
    if let Some(owner) = last_owner
        && let Some(info) = per_account.get(&owner).and_then(|m| m.get(appid))
    {
        return *info;
    }
    let mut best = vdf::AppPlayInfo::default();
    for map in per_account.values() {
        if let Some(&info) = map.get(appid)
            && (info.last_played > best.last_played
                || (info.last_played == best.last_played
                    && info.playtime_minutes > best.playtime_minutes))
        {
            best = info;
        }
    }
    best
}

/// Finds `(portrait_cover, wide_header, small_icon)` inside `appcache/librarycache`, handling
/// per-app folders (`<appid>/...`), per-app hash subfolders (`<appid>/<hash>/...`), and legacy
/// flat files (`<appid>_...`).
pub fn find_art(librarycache: &Path, appid: &str) -> (Option<PathBuf>, Option<PathBuf>, Option<PathBuf>) {
    const PORTRAIT: &[&str] = &[
        "library_600x900.jpg",
        "library_600x900.png",
        "library_capsule.jpg",
        "library_capsule.png",
        "library_600x900_2x.jpg",
        "library_capsule_2x.jpg",
    ];
    const WIDE: &[&str] = &[
        "header.jpg",
        "header.png",
        "library_header.jpg",
        "library_header.png",
        "library_hero.jpg",
        "library_hero.png",
        "header_2x.jpg",
        "library_header_2x.jpg",
    ];

    if !librarycache.is_dir() {
        return (None, None, None);
    }

    let app_dir = librarycache.join(appid);
    let mut subdirs = Vec::new();
    let mut icon_path = None;
    if app_dir.is_dir()
        && let Ok(entries) = std::fs::read_dir(&app_dir)
    {
        for entry in entries.flatten().take(32) {
            let path = entry.path();
            if path.is_dir() {
                subdirs.push(path);
            } else if icon_path.is_none()
                && is_small_icon_file(&path)
            {
                icon_path = Some(path);
            }
        }
    }

    let find_in = |names: &[&str]| -> Option<PathBuf> {
        // 1. Direct per-app folder: <lc>/<appid>/<name>
        if app_dir.is_dir() {
            for name in names {
                let candidate = app_dir.join(name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
            // 2. Hash subfolder inside per-app folder: <lc>/<appid>/<hash>/<name>
            for name in names {
                for sub in &subdirs {
                    let candidate = sub.join(name);
                    if candidate.is_file() {
                        return Some(candidate);
                    }
                }
            }
        }
        // 3. Legacy flat layout: <lc>/<appid>_<name>
        for name in names {
            let candidate = librarycache.join(format!("{appid}_{name}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        None
    };

    let portrait = find_in(PORTRAIT);
    let wide = find_in(WIDE);
    if icon_path.is_none() {
        for name in [format!("{appid}_icon.jpg"), format!("{appid}_icon.png")] {
            let candidate = librarycache.join(name);
            if candidate.is_file() && candidate.metadata().is_ok_and(|m| m.len() <= 128 * 1024) {
                icon_path = Some(candidate);
                break;
            }
        }
    }

    let cover = portrait.clone().or_else(|| wide.clone());
    let hero = wide.or(portrait);
    (cover, hero, icon_path)
}

/// Steam stores a small square client icon at `<appid>/<40-hex>.jpg` (or `icon.jpg`).
/// Keep the size cap strict so the launcher never loads full-resolution posters as icons.
fn is_small_icon_file(path: &Path) -> bool {
    let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
        return false;
    };
    let Some(ext) = path.extension().and_then(|s| s.to_str()) else {
        return false;
    };
    if !matches!(ext.to_ascii_lowercase().as_str(), "jpg" | "jpeg" | "png") {
        return false;
    }
    let looks_like_icon = stem.eq_ignore_ascii_case("icon")
        || (stem.len() == 40 && stem.bytes().all(|b| b.is_ascii_hexdigit()));
    looks_like_icon && path.metadata().is_ok_and(|m| m.is_file() && m.len() <= 128 * 1024)
}

pub fn sort_games(games: &mut [Game]) {
    games.sort_by(|a, b| {
        b.running
            .cmp(&a.running)
            .then_with(|| b.last_played.cmp(&a.last_played))
            .then_with(|| b.playtime_minutes.cmp(&a.playtime_minutes))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
}

fn normalize_path(raw: impl AsRef<str>) -> PathBuf {
    let s = raw.as_ref().trim().replace('/', "\\");
    PathBuf::from(s)
}

#[cfg(windows)]
fn read_reg_string(root: windows::Win32::System::Registry::HKEY, subkey: &str, name: &str) -> Option<String> {
    use windows::Win32::System::Registry::{
        HKEY, KEY_READ, REG_EXPAND_SZ, REG_SZ, REG_VALUE_TYPE, RegCloseKey, RegOpenKeyExW,
        RegQueryValueExW,
    };
    use windows::core::PCWSTR;

    let subkey_w: Vec<u16> = subkey.encode_utf16().chain([0]).collect();
    let name_w: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let mut key = HKEY::default();
    // SAFETY: valid null-terminated UTF-16 strings and output HKEY; closed below.
    let status = unsafe { RegOpenKeyExW(root, PCWSTR(subkey_w.as_ptr()), Some(0), KEY_READ, &mut key) };
    if status.is_err() {
        return None;
    }
    struct Guard(HKEY);
    impl Drop for Guard {
        fn drop(&mut self) {
            // SAFETY: closes the opened key once.
            let _ = unsafe { RegCloseKey(self.0) };
        }
    }
    let _guard = Guard(key);

    let mut value_type = REG_VALUE_TYPE::default();
    let mut byte_len = 0u32;
    // SAFETY: queries required buffer size into valid locals.
    if unsafe {
        RegQueryValueExW(
            key,
            PCWSTR(name_w.as_ptr()),
            None,
            Some(&mut value_type),
            None,
            Some(&mut byte_len),
        )
    }
    .is_err()
        || byte_len == 0
        || byte_len > 64 * 1024
        || (value_type != REG_SZ && value_type != REG_EXPAND_SZ)
    {
        return None;
    }
    let mut buf = vec![0u16; (byte_len as usize).div_ceil(2)];
    let mut actual = (buf.len() * 2) as u32;
    // SAFETY: buffer is sized to `actual` bytes.
    if unsafe {
        RegQueryValueExW(
            key,
            PCWSTR(name_w.as_ptr()),
            None,
            Some(&mut value_type),
            Some(buf.as_mut_ptr().cast()),
            Some(&mut actual),
        )
    }
    .is_err()
    {
        return None;
    }
    let u16_len = (actual as usize / 2).min(buf.len());
    let slice = &buf[..u16_len];
    let trimmed = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    Some(String::from_utf16_lossy(&slice[..trimmed]))
}

#[cfg(windows)]
fn read_reg_dword(root: windows::Win32::System::Registry::HKEY, subkey: &str, name: &str) -> Option<u32> {
    use windows::Win32::System::Registry::{
        HKEY, KEY_READ, REG_DWORD, REG_VALUE_TYPE, RegCloseKey, RegOpenKeyExW, RegQueryValueExW,
    };
    use windows::core::PCWSTR;

    let subkey_w: Vec<u16> = subkey.encode_utf16().chain([0]).collect();
    let name_w: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let mut key = HKEY::default();
    // SAFETY: valid null-terminated UTF-16 strings and output HKEY; closed below.
    if unsafe { RegOpenKeyExW(root, PCWSTR(subkey_w.as_ptr()), Some(0), KEY_READ, &mut key) }.is_err() {
        return None;
    }
    let mut value = 0u32;
    let mut value_type = REG_VALUE_TYPE::default();
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: reads 4 bytes into `value`.
    let ok = unsafe {
        RegQueryValueExW(
            key,
            PCWSTR(name_w.as_ptr()),
            None,
            Some(&mut value_type),
            Some((&mut value as *mut u32).cast()),
            Some(&mut size),
        )
        .is_ok()
    };
    // SAFETY: closes the opened key once.
    let _ = unsafe { RegCloseKey(key) };
    (ok && value_type == REG_DWORD && size == 4).then_some(value)
}
