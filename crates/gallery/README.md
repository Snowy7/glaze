# Glaze Gallery

[Source decisions, limits and licence links](SOURCES.md)

Run calls from Studio's `Handle::spawn`. There is no background pool, account or key store. Commons is the default. Enable Wallhaven only for personal use on request. The local Glaze library retains its own reviewed catalog and previews. [Source policy](SOURCES.md) explains the filtering limits.

```rust,no_run
use glaze_gallery::{DEFAULT_SOURCES, Query, search};
use std::sync::atomic::AtomicBool;

let cancel = AtomicBool::new(false);
let query = Query { words: "mountains".into(), ..Query::default() };
search(DEFAULT_SOURCES, &query, &cancel, |source, reply| {
    // In Studio, send the query generation, source and reply through the Handle.
    println!("{source:?} {reply:?}");
});
```

- Give each query an `Arc<AtomicBool>` and generation number. Cancel with `store(true, Ordering::Relaxed)` on replacement and close. Ignore late messages. Cancellation is checked between reads and before publication. An outstanding synchronous WinHTTP call can take up to its timeout.
- For the next page use `Source::search` with the same filters and incremented `Query.page` for sources with `Page.more`. Render `Page.note` even for empty pages, and show errors per site. Commons sorts by file page creation date for Newest. It uses up to three requests of 20 items each and remembers continuation offsets. Only Wallhaven supports favourites and colours. Both online providers have stills. The existing library supplies live wallpapers.
- Load visible cards on workers with `item.preview(&cache, &cancel)`, using a dedicated directory such as `%LOCALAPPDATA%\glaze\gallery`. Bound concurrency in Studio. Cache paths are disposable. Avoid polling. Use `(source, id)` as the card key.
- On selection call `item.install(&glaze_config::user_themes_dir()?, &cancel, |got, total| ...)`. Reuse an existing entry when available. Apply the returned directory through the existing library flow. `item.folder()` gives the stable installation name before fetching. Read `credits.json` for user themes too. It uses the catalog's `name`, `author`, `license`, `license_url` and `source` fields with optional `category`, `noncommercial`, `assets` and `attribution`. Older readers reject unknown manifest keys.
- Open `workshop_url(words)` in the default browser only on a click. Rescan with `subscriptions(&steam_roots)` after Steam finishes. Do not pass those items to the gallery installer. Videos and web projects can be referenced in place. The existing Workshop scene importer writes derived files. Keep that out of a strictly read-only discovery flow.

## Release handoff

Keep the reviewed local catalog, manifests, previews and notices, along with [Aurora](../../themes/examples/aurora), the offline default. [Setup](../../scripts/release/wallpaper-files.ps1) and [the core downloader](../theme/src/media.rs) must agree on which other files are deferred. A byte threshold alone leaves small pictures, shaders and web files in the package. Preserve old IDs and previously downloaded files on upgrades. The gallery only creates new user themes, and never needs write access to the installation.

Two original [MIT](../../LICENSE) candidates live here for the next catalog. [Glass Tide](wallpapers/glass-tide) is a set of translucent moving folds, [Dusk Ranges](wallpapers/dusk-ranges) a dusk sky with drifting cloud and layered hills. Both run at 24 fps and 65% resolution. They need a rendered preview, a credit to Glaze contributors, asset hashes, a published tag and an entry in the main catalog before release. Neither is embedded in Studio.

Leave `convert` off in shipped builds. This feature converts the reviewed Seascape original to WGSL for catalog preparation and validates the result with the real engine prelude. Preserve the original licence and hand-edited versions. Run `-p glaze-gallery --features convert` through the shared test script. The two ignored tests fetch a search and one preview per provider, without installing anything.
