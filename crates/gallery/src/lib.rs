//! Call these blocking functions from Studio's Handle::spawn. A job owns a cancellation
//! flag. Set it on close or when changing a query. No background pool or polling.
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Result, ensure};
use serde_json::Value;

#[cfg(feature = "convert")]
pub mod convert;
mod fetch;
mod http;
mod sources;
#[cfg(test)]
mod tests;

pub const DEFAULT_SOURCES: &[Source] = &[Source::Commons];

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Source {
    Commons,
    /// Personal use. The API doesn't license these pictures for redistribution.
    Wallhaven,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Kind {
    Still,
    Video,
    Shader,
    Web,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Shape {
    Landscape,
    Portrait,
    Square,
}

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum Sort {
    #[default]
    Relevance,
    Newest,
    MostLiked,
}

#[derive(Clone, Debug, Default, Hash)]
pub struct Query {
    pub words: String,
    pub kind: Option<Kind>,
    /// All live kinds together. With a specific kind, that kind takes precedence.
    pub live: bool,
    pub colour: Option<[u8; 3]>,
    pub min_width: u32,
    pub min_height: u32,
    pub shape: Option<Shape>,
    pub sort: Sort,
    /// One-based. Zero is also the first page.
    pub page: u32,
}

/// Identify cards by (source, id). A scalable shader or page has no fixed pixel size.
#[derive(Clone, Debug)]
pub struct Item {
    pub source: Source,
    pub id: String,
    pub title: String,
    pub author: String,
    pub licence: String,
    pub licence_url: String,
    pub page_url: String,
    pub kind: Kind,
    pub pixels: Option<(u32, u32)>,
    pub preview_url: String,
    pub tags: Vec<String>,
    pub colours: Vec<[u8; 3]>,
    pub noncommercial: bool,
    pub bytes: Option<u64>,
    // Never take a filesystem path or a URL from an editable card.
    url: String,
    attribution: String,
}

#[derive(Debug)]
pub struct Page {
    pub items: Vec<Item>,
    /// Another page may match even if the current page was filtered out.
    pub more: bool,
    pub note: Option<&'static str>,
}

/// One callback per distinct source, on that source's worker as soon as it finishes.
/// Studio can instead spawn one job per source and call Source::search directly.
pub fn search(
    sources: &[Source],
    query: &Query,
    cancel: &AtomicBool,
    send: impl Fn(Source, Result<Page>) + Sync,
) {
    std::thread::scope(|scope| {
        let send = &send;
        for (i, &source) in sources.iter().enumerate() {
            if sources[..i].contains(&source) {
                continue;
            }
            let worker = std::thread::Builder::new().name(format!("gallery-{source:?}"));
            if let Err(error) = worker.spawn_scoped(scope, move || {
                let result = source.search(query, cancel);
                if !cancel.load(Ordering::Relaxed) {
                    send(source, result);
                }
            }) {
                send(source, Err(error.into()));
            }
        }
    });
}

fn active(cancel: &AtomicBool) -> Result<()> {
    ensure!(!cancel.load(Ordering::Relaxed), "Cancelled");
    Ok(())
}

/// Open with the default browser on an explicit click. Steam controls its own pages.
pub fn workshop_url(words: &str) -> String {
    format!(
        "https://steamcommunity.com/workshop/browse/?appid=431960&section=readytouseitems&requiredtags%5B%5D=Everyone&searchtext={}",
        http::encode(words.trim())
    )
}

/// Rescan after Steam finishes downloading. Only Workshop subscriptions, never
/// applications or unrated projects. Pass the returned items to Studio in place.
pub fn subscriptions(steam_roots: &[PathBuf]) -> Vec<glaze_workshop::Item> {
    let mut items = Vec::new();
    for root in steam_roots {
        let dir = root.join("steamapps/workshop/content/431960");
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if entry.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit())
                && rated_everyone(&path)
                && let Ok(item) = glaze_workshop::item(&path)
                && item.kind != glaze_workshop::Kind::Program
            {
                items.push(item);
            }
        }
    }
    items.sort_by_cached_key(|i| i.title.to_lowercase());
    items
}

fn rated_everyone(path: &Path) -> bool {
    use std::io::Read;
    let Ok(file) = std::fs::File::open(path.join("project.json")) else {
        return false;
    };
    let mut bytes = Vec::new();
    if file.take(1024 * 1024 + 1).read_to_end(&mut bytes).is_err() || bytes.len() > 1024 * 1024 {
        return false;
    }
    serde_json::from_slice::<Value>(&bytes).is_ok_and(|json| json["contentrating"] == "Everyone")
}
