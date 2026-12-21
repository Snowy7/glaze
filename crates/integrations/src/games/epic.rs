//! Read-only Epic Games local manifest reader (`*.item`) and public weekly free-games feed
//! with disk caching. Never reads sessions, tokens, or account files.

use super::{ArtSource, EpicLibrary, FreeGame, Game, Platform};
use crate::{calendar_http as http, launcher};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Datelike, Local, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

const FREE_GAMES_URL: &str = "https://store-site-backend-static-ipv4.ak.epicgames.com/freeGamesPromotions?locale=en-US&country=US&allowCountries=US";
const FREE_STORE_FALLBACK: &str = "https://store.epicgames.com/free-games";
const MAX_ITEM_BYTES: u64 = 512 * 1024;
const MAX_FEED_BYTES: usize = 2 * 1024 * 1024;
const CACHE_TTL_MS: i64 = 6 * 60 * 60 * 1000;
const MIN_CACHE_TTL_MS: i64 = 15 * 60 * 1000;

/// Default Epic Games manifests directory: `%ProgramData%\Epic\EpicGamesLauncher\Data\Manifests`.
pub fn default_manifests_dir() -> Option<PathBuf> {
    let root = std::env::var_os("ProgramData")
        .or_else(|| std::env::var_os("PROGRAMDATA"))?;
    Some(
        PathBuf::from(root)
            .join("Epic")
            .join("EpicGamesLauncher")
            .join("Data")
            .join("Manifests"),
    )
}

/// Checks whether Epic Games Launcher appears to be installed on this PC (read-only).
pub fn launcher_installed(manifests_dir: Option<&Path>) -> bool {
    if manifests_dir.is_some_and(Path::is_dir) {
        return true;
    }
    #[cfg(windows)]
    {
        use windows::Win32::System::Registry::{
            HKEY, HKEY_LOCAL_MACHINE, KEY_READ, RegCloseKey, RegOpenKeyExW,
        };
        use windows::core::PCWSTR;
        for subkey in [
            r"SOFTWARE\WOW6432Node\Epic Games\EpicGamesLauncher",
            r"SOFTWARE\Epic Games\EpicGamesLauncher",
        ] {
            let wide: Vec<u16> = subkey.encode_utf16().chain([0]).collect();
            let mut key = HKEY::default();
            // SAFETY: valid UTF-16 subkey; closed immediately on success.
            if unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, PCWSTR(wide.as_ptr()), Some(0), KEY_READ, &mut key) }
                .is_ok()
            {
                // SAFETY: opened just above.
                let _ = unsafe { RegCloseKey(key) };
                return true;
            }
        }
    }
    false
}

/// Scans an Epic manifests directory into an `EpicLibrary`. Corrupt `.item` files drop only
/// that single entry; DLC and incomplete installs are skipped.
pub fn scan_manifests(manifests_dir: &Path, installed: bool) -> EpicLibrary {
    let mut games = Vec::new();
    let mut seen = HashSet::new();
    if manifests_dir.is_dir()
        && let Ok(entries) = std::fs::read_dir(manifests_dir)
    {
        for entry in entries.flatten().take(512) {
            let path = entry.path();
            let is_item = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("item"));
            if !is_item {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_file() || meta.len() > MAX_ITEM_BYTES {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            match parse_item_manifest(&text) {
                Some(game) => {
                    if seen.insert(game.id.to_ascii_lowercase()) {
                        games.push(game);
                    }
                }
                None => {
                    log::debug!("epic: skipped manifest {}", path.display());
                }
            }
        }
    }
    games.sort_by_cached_key(|game| game.name.to_lowercase());
    EpicLibrary {
        installed: installed || manifests_dir.is_dir() || !games.is_empty(),
        games,
        free_games: Vec::new(),
        free_fetched_at_ms: None,
        free_expires_at_ms: None,
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct EpicItem {
    #[serde(default)]
    app_name: String,
    #[serde(default)]
    display_name: String,
    #[serde(default)]
    main_game_app_name: String,
    #[serde(default)]
    catalog_namespace: String,
    #[serde(default)]
    catalog_item_id: String,
    #[serde(default)]
    install_size: u64,
    #[serde(default, rename = "bIsIncompleteInstall")]
    is_incomplete_install: bool,
    #[serde(default, rename = "bIsApplication")]
    is_application: Option<bool>,
    #[serde(default)]
    app_categories: Vec<String>,
}

/// Parses a single Epic `.item` manifest JSON. Returns `None` for broken JSON, incomplete
/// installs, DLC/addons, or non-application entries.
pub fn parse_item_manifest(json: &str) -> Option<Game> {
    let item: EpicItem = serde_json::from_str(json).ok()?;
    if item.is_incomplete_install {
        return None;
    }
    if item.is_application == Some(false) {
        return None;
    }
    let app_name = item.app_name.trim();
    if app_name.is_empty() {
        return None;
    }
    // DLC manifests point `MainGameAppName` at their parent game's `AppName`.
    let main_game = item.main_game_app_name.trim();
    if !main_game.is_empty() && !main_game.eq_ignore_ascii_case(app_name) {
        return None;
    }
    if is_non_game_category(&item.app_categories) {
        return None;
    }
    let display = item.display_name.trim();
    let name = if display.is_empty() {
        app_name.to_owned()
    } else {
        display.to_owned()
    };
    let launch_url = build_launch_url(
        item.catalog_namespace.trim(),
        item.catalog_item_id.trim(),
        app_name,
    );
    Some(Game {
        platform: Platform::Epic,
        id: app_name.to_owned(),
        name,
        launch_url,
        last_played: 0,
        playtime_minutes: 0,
        size_bytes: item.install_size,
        running: false,
        update: None,
        cover_art: None,
        wide_art: None,
        icon_path: None,
    })
}

fn is_non_game_category(categories: &[String]) -> bool {
    if categories.is_empty() {
        return false;
    }
    let has_games = categories
        .iter()
        .any(|c| c.eq_ignore_ascii_case("games") || c.eq_ignore_ascii_case("games/edition/base"));
    let is_addon = categories.iter().any(|c| {
        let low = c.to_ascii_lowercase();
        low == "addons"
            || low.starts_with("addons/")
            || low == "dlc"
            || low.starts_with("dlc/")
            || low == "engines"
            || low.starts_with("engines/")
            || low == "plugins"
            || low.starts_with("plugins/")
    });
    is_addon && !has_games
}

fn build_launch_url(namespace: &str, catalog_item_id: &str, app_name: &str) -> String {
    if !namespace.is_empty() && !catalog_item_id.is_empty() {
        format!(
            "com.epicgames.launcher://apps/{}%3A{}%3A{}?action=launch&silent=true",
            launcher::encode(namespace),
            launcher::encode(catalog_item_id),
            launcher::encode(app_name),
        )
    } else {
        format!(
            "com.epicgames.launcher://apps/{}?action=launch&silent=true",
            launcher::encode(app_name),
        )
    }
}

// --- Public weekly free games feed & disk cache -------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FreeGamesCache {
    pub fetched_at_ms: i64,
    pub expires_at_ms: i64,
    pub games: Vec<FreeGame>,
}

impl FreeGamesCache {
    pub fn is_fresh(&self, now_ms: i64) -> bool {
        now_ms < self.expires_at_ms
    }
}

/// Disk cache path under `%LOCALAPPDATA%\glaze\cache\epic-free-games.json`.
pub fn free_games_cache_path() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    Some(PathBuf::from(base).join("glaze").join("cache").join("epic-free-games.json"))
}

pub fn load_free_games_cache(path: &Path) -> Option<FreeGamesCache> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn save_free_games_cache(path: &Path, cache: &FreeGamesCache) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let bytes = serde_json::to_vec_pretty(cache)?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, &bytes)?;
    // On Windows `rename` fails if the target exists; remove-then-rename or replace safely.
    if std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::remove_file(path);
        std::fs::rename(&tmp, path)?;
    }
    Ok(())
}

/// Fetches the public Epic Games Store weekly free games JSON (unauthenticated) and parses
/// currently-active free offers.
pub fn fetch_free_games(now_ms: i64) -> Result<FreeGamesCache> {
    let bytes = http::request("GET", FREE_GAMES_URL, &[("Accept", "application/json")], &[], MAX_FEED_BYTES)?;
    let text = std::str::from_utf8(&bytes).context("Epic free-games response is not UTF-8")?;
    let games = parse_free_games(text, now_ms)?;
    let expires_at_ms = compute_expiry(now_ms, &games);
    Ok(FreeGamesCache {
        fetched_at_ms: now_ms,
        expires_at_ms,
        games,
    })
}

pub fn compute_expiry(now_ms: i64, games: &[FreeGame]) -> i64 {
    let earliest_end = games
        .iter()
        .map(|g| g.end_at_ms)
        .filter(|&end| end > now_ms)
        .min();
    let default_expiry = now_ms.saturating_add(CACHE_TTL_MS);
    let target = earliest_end.map_or(default_expiry, |end| end.min(default_expiry));
    target.max(now_ms.saturating_add(MIN_CACHE_TTL_MS))
}

/// Parses Epic's `freeGamesPromotions` JSON payload for promotions currently active at `now_ms`.
pub fn parse_free_games(json: &str, now_ms: i64) -> Result<Vec<FreeGame>> {
    ensure!(json.len() <= MAX_FEED_BYTES, "free-games feed exceeds 2 MiB");
    let root: Value = serde_json::from_str(json).context("invalid Epic free-games JSON")?;
    let elements = root["data"]["Catalog"]["searchStore"]["elements"]
        .as_array()
        .context("missing Catalog.searchStore.elements")?;

    let mut out = Vec::new();
    let mut seen = HashSet::new();

    for el in elements {
        let Some(title) = el["title"].as_str().map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(end_at_ms) = active_free_offer_end(el, now_ms) else {
            continue;
        };
        let id = el["id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(title)
            .to_owned();
        if !seen.insert(id.clone()) {
            continue;
        }
        let (cover_art, wide_art) = extract_key_images(el);
        let store_url = extract_store_url(el);
        out.push(FreeGame {
            id,
            title: title.to_owned(),
            end_at_ms,
            store_url,
            cover_art,
            wide_art,
        });
    }
    out.sort_by_key(|g| (g.end_at_ms, g.title.to_lowercase()));
    Ok(out)
}

fn active_free_offer_end(el: &Value, now_ms: i64) -> Option<i64> {
    let groups = el["promotions"]["promotionalOffers"].as_array()?;
    let discount_price = el["price"]["totalPrice"]["discountPrice"].as_i64();
    for group in groups {
        let Some(offers) = group["promotionalOffers"].as_array() else {
            continue;
        };
        for offer in offers {
            let start = offer["startDate"].as_str().and_then(parse_rfc3339_ms)?;
            let end = offer["endDate"].as_str().and_then(parse_rfc3339_ms)?;
            if now_ms < start || now_ms >= end {
                continue;
            }
            let pct = offer["discountSetting"]["discountPercentage"].as_i64();
            // Epic represents 100% off as `discountPercentage == 0` (0% of price remaining).
            let is_free = pct == Some(0) || discount_price == Some(0);
            if is_free {
                return Some(end);
            }
        }
    }
    None
}

fn parse_rfc3339_ms(s: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|dt| dt.with_timezone(&Utc).timestamp_millis())
}

fn extract_key_images(el: &Value) -> (Option<ArtSource>, Option<ArtSource>) {
    let Some(images) = el["keyImages"].as_array() else {
        return (None, None);
    };
    let find = |types: &[&str]| -> Option<ArtSource> {
        for wanted in types {
            for img in images {
                if img["type"].as_str().is_some_and(|t| t.eq_ignore_ascii_case(wanted))
                    && let Some(url) = img["url"].as_str().filter(|u| is_safe_https_url(u))
                {
                    return Some(ArtSource::Remote(url.to_owned()));
                }
            }
        }
        None
    };
    let wide = find(&[
        "OfferImageWide",
        "DieselStoreFrontWide",
        "FeaturedMedia",
        "Thumbnail",
    ]);
    let tall = find(&[
        "OfferImageTall",
        "DieselStoreFrontTall",
        "Thumbnail",
        "OfferImageWide",
    ]);
    let cover = tall.clone().or_else(|| wide.clone());
    let hero = wide.or(tall);
    (cover, hero)
}

fn mapping_slug(arr: Option<&Vec<Value>>) -> Option<&str> {
    let arr = arr?;
    arr.iter()
        .find(|m| m["pageType"].as_str() == Some("productHome"))
        .or_else(|| arr.first())
        .and_then(|m| m["pageSlug"].as_str())
}

fn extract_store_url(el: &Value) -> String {
    let raw_slug = mapping_slug(el["catalogNs"]["mappings"].as_array())
        .or_else(|| mapping_slug(el["offerMappings"].as_array()))
        .or_else(|| el["productSlug"].as_str())
        .or_else(|| el["urlSlug"].as_str());
    if let Some(slug) = raw_slug {
        let slug = slug.trim().trim_end_matches("/home").trim_matches('/');
        if !slug.is_empty()
            && slug.len() <= 160
            && !slug.contains("..")
            && slug
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_/".contains(c))
        {
            return format!("https://store.epicgames.com/p/{slug}");
        }
    }
    FREE_STORE_FALLBACK.to_owned()
}

fn is_safe_https_url(url: &str) -> bool {
    url.starts_with("https://")
        && url.len() <= 1024
        && !url.contains(['\r', '\n', ' '])
}

/// Formats an Epic promotion end timestamp (UTC epoch ms) as local `"Free until Dec 24"`.
pub fn format_free_end(end_at_ms: i64) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let Some(utc) = Utc.timestamp_millis_opt(end_at_ms).single() else {
        return "Free this week".into();
    };
    let local = utc.with_timezone(&Local);
    let month = MONTHS
        .get(local.month().saturating_sub(1) as usize)
        .copied()
        .unwrap_or("");
    format!("Free until {month} {}", local.day())
}

/// Fetches (and caches on disk under `%LOCALAPPDATA%\glaze\cache\games-art\`) bounded HTTPS
/// cover art bytes for Epic free-games entries. Call only on a worker thread.
pub fn fetch_cached_art(url: &str, max_bytes: usize) -> Option<Vec<u8>> {
    if !is_safe_https_url(url) {
        return None;
    }
    let cache_file = art_cache_path(url);
    if let Some(path) = cache_file.as_deref()
        && let Ok(meta) = std::fs::metadata(path)
        && meta.is_file()
        && meta.len() > 0
        && meta.len() <= max_bytes as u64
        && let Ok(bytes) = std::fs::read(path)
    {
        return Some(bytes);
    }
    let bytes = http::request("GET", url, &[], &[], max_bytes).ok()?;
    if let Some(path) = cache_file.as_deref() {
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(path, &bytes);
    }
    Some(bytes)
}

fn art_cache_path(url: &str) -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    let mut hasher = Sha256::new();
    hasher.update(url.as_bytes());
    let digest = hasher.finalize();
    let hex: String = digest.iter().take(16).map(|b| format!("{b:02x}")).collect();
    Some(
        PathBuf::from(base)
            .join("glaze")
            .join("cache")
            .join("games-art")
            .join(format!("{hex}.img")),
    )
}
