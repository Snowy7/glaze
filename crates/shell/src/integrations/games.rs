//! Games widget sync, off-thread art decoding with a small bounded cache, Epic free-games
//! visibility triggers, and explicit game/store launch actions.

use crate::widgets::model::{Model as WidgetModel, Widget};
use glaze_integrations::games::{ArtSource, Game, GamesAction, Platform, Snapshot};
use glaze_integrations::{Action, Data};
use glaze_ui::{HitId, Image, Rect};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub const GET_LAUNCHER: HitId = 7300;
pub const REFRESH_FREE: HitId = 7301;
pub const OPEN_STORE: HitId = 7302;
pub const LAUNCH_GAME: HitId = 7400;
pub const FREE_GAME: HitId = 7800;

const STEAM_DOWNLOAD_URL: &str = "https://store.steampowered.com/about/";
const EPIC_DOWNLOAD_URL: &str = "https://store.epicgames.com/download";
const EPIC_FREE_STORE_URL: &str = "https://store.epicgames.com/free-games";

const MAX_ART_CACHE: usize = 24;
const MAX_LOCAL_IMAGE_BYTES: u64 = 8 * 1024 * 1024;
const MAX_REMOTE_IMAGE_BYTES: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ArtKey {
    pub source: ArtSource,
    pub w: u32,
    pub h: u32,
}

impl ArtKey {
    pub fn quantized(source: ArtSource, w: f32, h: f32) -> Self {
        let q = |v: f32| -> u32 {
            let px = v.round().clamp(32.0, 640.0) as u32;
            px.div_ceil(16) * 16
        };
        Self {
            source,
            w: q(w),
            h: q(h),
        }
    }
}

#[derive(Default)]
pub struct Model {
    cache: HashMap<ArtKey, (u64, Arc<Image>)>,
    /// Test-only / fixture art keyed directly by `ArtSource`, independent of size.
    override_art: HashMap<ArtSource, Arc<Image>>,
    failed: HashSet<ArtSource>,
    in_flight: HashSet<ArtKey>,
    decode_task: Option<super::Task<Vec<(ArtKey, Option<Arc<Image>>)>>>,
    launch_task: Option<super::Task<()>>,
    tick: u64,
    revision: Option<u64>,
    free_requested_for_expiry: Option<Option<i64>>,
}

impl Model {
    /// Looks up cached decoded artwork for `(source, drawn_w, drawn_h)`. Falls back to another
    /// already-cached size for the same source while a resize decode finishes off-thread.
    pub fn art(&self, source: &ArtSource, w: f32, h: f32) -> Option<Arc<Image>> {
        if let Some(img) = self.override_art.get(source) {
            return Some(img.clone());
        }
        let key = ArtKey::quantized(source.clone(), w, h);
        if let Some((_, img)) = self.cache.get(&key) {
            return Some(img.clone());
        }
        self.cache
            .iter()
            .find(|(k, _)| k.source == *source)
            .map(|(_, (_, img))| img.clone())
    }

    #[cfg(test)]
    pub fn set_test_art(&mut self, source: ArtSource, image: Arc<Image>) {
        self.override_art.insert(source, image);
    }

    pub(super) fn invalidate(&mut self) {
        self.revision = None;
        self.failed.clear();
        self.free_requested_for_expiry = None;
    }

    fn clear_runtime(&mut self) {
        self.cache.clear();
        self.in_flight.clear();
        self.decode_task = None;
        self.free_requested_for_expiry = None;
    }

    fn insert_decoded(&mut self, key: ArtKey, image: Option<Arc<Image>>) {
        self.in_flight.remove(&key);
        match image {
            Some(img) => {
                self.tick = self.tick.wrapping_add(1);
                self.cache.insert(key, (self.tick, img));
                while self.cache.len() > MAX_ART_CACHE {
                    if let Some(oldest) = self
                        .cache
                        .iter()
                        .min_by_key(|(_, (t, _))| *t)
                        .map(|(k, _)| k.clone())
                    {
                        self.cache.remove(&oldest);
                    } else {
                        break;
                    }
                }
            }
            None => {
                self.failed.insert(key.source);
            }
        }
    }
}

/// Syncs a visible Steam or Epic widget with the shared `Provider::Games` snapshot:
/// triggers Epic free-games fetch only when visible and expired, and decodes visible cover art
/// off the UI thread at its drawn size.
pub fn sync(widget: &mut WidgetModel, active: bool, rect: Rect, scale: f32) {
    if !active {
        widget.integration.games.clear_runtime();
        return;
    }

    if let Some(result) = widget
        .integration
        .games
        .launch_task
        .as_ref()
        .and_then(super::Task::take)
    {
        widget.integration.games.launch_task = None;
        widget.integration.notice = result.err();
        widget.dirty = true;
    }

    if let Some(result) = widget
        .integration
        .games
        .decode_task
        .as_ref()
        .and_then(super::Task::take)
    {
        widget.integration.games.decode_task = None;
        match result {
            Ok(items) => {
                let mut changed = false;
                for (key, img) in items {
                    changed |= img.is_some();
                    widget.integration.games.insert_decoded(key, img);
                }
                if changed {
                    widget.dirty = true;
                }
            }
            Err(_) => {
                widget.integration.games.in_flight.clear();
            }
        }
    }

    let snapshot_rev = widget.integration.snapshot.revision;
    if widget.integration.games.revision != Some(snapshot_rev) {
        widget.integration.games.revision = Some(snapshot_rev);
        widget.integration.games.failed.clear();
    }

    let Some(Data::Games(snapshot)) = widget.integration.snapshot.data.as_ref() else {
        return;
    };

    // Fetch Epic's public weekly free-games feed ONLY while an Epic widget is visible, showing
    // free games, and its disk cache is missing or expired.
    if widget.kind == Widget::Epic {
        let showing_free = widget.str("variant", "library") == "free"
            || (snapshot.epic.installed && snapshot.epic.games.is_empty());
        if showing_free {
            let now_ms = crate::widgets::time::epoch_ms();
            let expired = snapshot
                .epic
                .free_expires_at_ms
                .is_none_or(|exp| now_ms >= exp);
            let marker = Some(snapshot.epic.free_expires_at_ms);
            if expired && widget.integration.games.free_requested_for_expiry != marker {
                widget.integration.games.free_requested_for_expiry = marker;
                if let Some(lease) = &widget.integration.lease {
                    let _ = lease.action(Action::Games(GamesAction::EnsureEpicFree));
                }
            }
        }
    }

    // Request off-thread decode for any visible cover art not yet in our small bounded cache.
    if widget.integration.games.decode_task.is_none()
        && rect.width() > 1.0
        && rect.height() > 1.0
    {
        let wanted = crate::widgets::views::games::needed_art(widget, snapshot, rect, scale);
        let pending: Vec<ArtKey> = wanted
            .into_iter()
            .filter(|k| {
                !widget.integration.games.override_art.contains_key(&k.source)
                    && !widget.integration.games.cache.contains_key(k)
                    && !widget.integration.games.failed.contains(&k.source)
                    && !widget.integration.games.in_flight.contains(k)
            })
            .take(12)
            .collect();
        if !pending.is_empty() {
            for k in &pending {
                widget.integration.games.in_flight.insert(k.clone());
            }
            widget.integration.games.decode_task = Some(super::Task::spawn(move || {
                Ok(decode_batch(pending))
            }));
        }
    }
}

/// Handles explicit user clicks on Steam and Epic widgets. Never launches automatically.
pub fn action(widget: &mut WidgetModel, hit: HitId) -> bool {
    let platform = match widget.kind {
        Widget::Steam => Platform::Steam,
        Widget::Epic => Platform::Epic,
        _ => return false,
    };

    if hit == GET_LAUNCHER {
        let url = match platform {
            Platform::Steam => STEAM_DOWNLOAD_URL,
            Platform::Epic => EPIC_DOWNLOAD_URL,
        };
        launch_url(widget, url.to_owned());
        return true;
    }

    if hit == OPEN_STORE {
        launch_url(widget, EPIC_FREE_STORE_URL.to_owned());
        return true;
    }

    if hit == REFRESH_FREE {
        widget.integration.games.free_requested_for_expiry = None;
        if let Some(lease) = &widget.integration.lease {
            let _ = lease.action(Action::Games(GamesAction::EnsureEpicFree));
        }
        return true;
    }

    let Some(Data::Games(snapshot)) = widget.integration.snapshot.data.as_ref() else {
        return false;
    };

    if hit >= FREE_GAME {
        let index = (hit - FREE_GAME) as usize;
        if let Some(free) = snapshot.epic.free_games.get(index)
            && is_allowed_store_url(&free.store_url)
        {
            launch_url(widget, free.store_url.clone());
            return true;
        }
        return false;
    }

    if hit >= LAUNCH_GAME {
        let index = (hit - LAUNCH_GAME) as usize;
        let games: &[Game] = match platform {
            Platform::Steam => &snapshot.steam.games,
            Platform::Epic => &snapshot.epic.games,
        };
        if let Some(game) = games.get(index) {
            if game.running {
                return true;
            }
            if is_allowed_launch_url(platform, &game.launch_url) {
                launch_url(widget, game.launch_url.clone());
            }
            return true;
        }
    }

    false
}

fn launch_url(widget: &mut WidgetModel, target: String) {
    widget.integration.notice = None;
    widget.integration.games.launch_task = Some(super::Task::spawn(move || {
        glaze_integrations::launcher::open(&glaze_integrations::launcher::Recent {
            title: String::new(),
            target,
            arguments: String::new(),
        })
    }));
}

fn is_allowed_launch_url(platform: Platform, url: &str) -> bool {
    match platform {
        Platform::Steam => url
            .strip_prefix("steam://rungameid/")
            .is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())),
        Platform::Epic => {
            url.starts_with("com.epicgames.launcher://apps/") && !url.contains(['\r', '\n', ' '])
        }
    }
}

fn is_allowed_store_url(url: &str) -> bool {
    url.starts_with("https://store.epicgames.com/") && !url.contains(['\r', '\n', ' '])
}

fn decode_batch(keys: Vec<ArtKey>) -> Vec<(ArtKey, Option<Arc<Image>>)> {
    let Ok(ui) = glaze_ui::Ui::new() else {
        return keys.into_iter().map(|k| (k, None)).collect();
    };
    let mut out = Vec::with_capacity(keys.len());
    for key in keys {
        let decoded = load_bytes(&key.source).and_then(|bytes| {
            // WIC scales proportionally with `min(max_w/w, max_h/h)`. Give enough room along
            // the non-limiting axis so cover-cropping never upscales a wide banner or tall box.
            let max_w = key.w.max(key.h.saturating_mul(3)).min(768);
            let max_h = key.h.max(key.w.saturating_mul(2)).min(768);
            ui.decode_image(&bytes, (max_w, max_h)).ok().map(Arc::new)
        });
        out.push((key, decoded));
    }
    out
}

fn load_bytes(source: &ArtSource) -> Option<Vec<u8>> {
    match source {
        ArtSource::Local(path) => {
            let meta = std::fs::metadata(path).ok()?;
            if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_LOCAL_IMAGE_BYTES {
                return None;
            }
            std::fs::read(path).ok()
        }
        ArtSource::Remote(url) => {
            glaze_integrations::games::epic::fetch_cached_art(url, MAX_REMOTE_IMAGE_BYTES)
        }
    }
}

/// Pure helper to pick the best artwork source for a given box aspect ratio.
pub fn pick_art(
    cover: Option<&ArtSource>,
    wide: Option<&ArtSource>,
    w: f32,
    h: f32,
) -> Option<ArtSource> {
    if w > h * 1.15 {
        wide.or(cover).cloned()
    } else {
        cover.or(wide).cloned()
    }
}

/// Checks whether a live snapshot is available on the provider; used by `launcher_entries`
/// so we never duplicate work when a games widget is already active.
pub fn snapshot_from(data: Option<&Data>) -> Option<&Snapshot> {
    match data {
        Some(Data::Games(s)) => Some(s),
        _ => None,
    }
}
