use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, atomic::{AtomicBool, AtomicU64, Ordering}};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail, ensure};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::{Item, Source, active, http};

const MB: u64 = 1024 * 1024;
const CACHE: u64 = 64 * MB;
const PREVIEW: u64 = 2 * MB;
pub(super) const MAX: u64 = 32 * MB;

pub(super) fn fits(w: u32, h: u32) -> bool {
    (1..=16384).contains(&w) && (1..=16384).contains(&h)
        && u64::from(w) * u64::from(h) <= glaze_app::picture::MAX_PIXELS
}

struct Stage(PathBuf);

impl Stage {
    fn new(parent: &Path) -> Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = parent.join(format!(".gallery-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
        fs::create_dir_all(parent)?;
        fs::create_dir(&dir)?;
        Ok(Self(dir))
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Item {
    pub fn folder(&self) -> String {
        let prefix = match self.source {
            Source::Commons => "commons",
            Source::Wallhaven => "wallhaven",
        };
        format!("{prefix}-{}", self.id)
    }

    /// The caller owns the cache directory. Entries may disappear on a later fetch.
    pub fn preview(&self, cache: &Path, cancel: &AtomicBool) -> Result<PathBuf> {
        active(cancel)?;
        let key = format!("{:x}", Sha256::digest(self.preview_url.as_bytes()));
        for ext in ["jpg", "png"] {
            let path = cache.join(format!("{key}.{ext}"));
            if path.is_file() {
                return Ok(path);
            }
        }
        let bytes = http::bytes(&self.preview_url, PREVIEW, cancel)?;
        let stage = Stage::new(cache)?;
        let temp = stage.0.join("preview");
        fs::write(&temp, bytes)?;
        let ext = check_picture(&temp, true)?;
        let path = cache.join(format!("{key}.{ext}"));
        active(cancel)?;
        // Serialize just eviction and publication. Networking never waits on this lock.
        static COMMIT: Mutex<()> = Mutex::new(());
        let _guard = COMMIT.lock().unwrap_or_else(|e| e.into_inner());
        if !path.exists() {
            trim(cache, CACHE - temp.metadata()?.len())?;
            fs::rename(temp, &path)?;
        }
        Ok(path)
    }

    /// Download the selection into a new user theme. Progress receives bytes so far
    /// and a total when known. Never overwrite an installed or edited wallpaper.
    pub fn install(
        &self, themes: &Path, cancel: &AtomicBool,
        progress: impl FnMut(u64, Option<u64>),
    ) -> Result<PathBuf> {
        self.install_from(themes, cancel, progress, |url, limit, sink| http::get(url, limit, cancel, sink))
    }

    pub(super) fn install_from(
        &self, themes: &Path, cancel: &AtomicBool, mut progress: impl FnMut(u64, Option<u64>),
        mut get: impl FnMut(&str, u64, http::Sink<'_>) -> Result<()>,
    ) -> Result<PathBuf> {
        active(cancel)?;
        let id = &self.id;
        ensure!(!id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'), "Invalid wallpaper name");
        let dest = themes.join(self.folder());
        ensure!(!dest.try_exists()?, "This wallpaper is already in your library");
        let stage = Stage::new(themes)?;
        let dir = stage.0.join("theme");
        fs::create_dir(&dir)?;
        let temp = dir.join("picture");
        let mut got = 0u64;
        let mut total = self.bytes;
        let mut last = None::<Instant>;
        let mut file = File::create_new(&temp)?;
        get(&self.url, MAX, &mut |piece, length| {
            active(cancel)?;
            got += piece.len() as u64;
            ensure!(got <= MAX, "The picture is too large");
            total = total.or(length);
            file.write_all(piece)?;
            if last.is_none_or(|t| t.elapsed() >= Duration::from_millis(100)) {
                progress(got, total);
                last = Some(Instant::now());
            }
            Ok(())
        })?;
        drop(file);
        active(cancel)?;
        ensure!(total.is_none_or(|n| n == got), "The picture changed. Search again.");
        let ext = check_picture(&temp, false)?;
        let name = format!("picture.{ext}");
        fs::rename(temp, dir.join(&name))?;
        let theme = json!({
            "name": self.title,
            "wallpaper": {"kind":"image", "source": name, "fit":"cover"}
        });
        fs::write(dir.join("theme.json"), serde_json::to_vec_pretty(&theme)?)?;
        let credits = json!({
            "id": self.id, "name": self.title, "author": self.author,
            "source": self.page_url, "license": self.licence, "license_url": self.licence_url,
            "attribution": self.attribution, "provider": format!("{:?}", self.source)
        });
        fs::write(dir.join("credits.json"), serde_json::to_vec_pretty(&credits)?)?;
        glaze_theme::LoadedTheme::load(&dir).context("Glaze cannot show this wallpaper")?;
        progress(got, total);
        active(cancel)?;
        fs::rename(dir, &dest).context("Could not save this wallpaper in your library")?;
        Ok(dest)
    }
}

fn check_picture(path: &Path, preview: bool) -> Result<&'static str> {
    let mut header = [0; 8];
    File::open(path)?.read_exact(&mut header)?;
    let ext = if header.starts_with(&[0xff, 0xd8, 0xff]) {
        "jpg"
    } else if header == *b"\x89PNG\r\n\x1a\n" {
        "png"
    } else {
        bail!("This file is not a JPEG or PNG picture");
    };
    // Ask WIC for dimensions before allocating pixels. A gallery can have many
    // previews decoding at once, each with a much lower cap than Photos uses.
    use windows::Win32::Foundation::GENERIC_READ;
    use windows::Win32::Graphics::Imaging::{
        CLSID_WICImagingFactory, IWICImagingFactory, WICDecodeMetadataCacheOnDemand,
    };
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
    };
    use windows::core::HSTRING;

    struct Com;
    impl Drop for Com {
        fn drop(&mut self) {
            // SAFETY: created only for a successful CoInitializeEx on this worker.
            unsafe { CoUninitialize() };
        }
    }
    // SAFETY: the read-only decoder and frame stay on this thread and are released
    // before the COM guard. The filename stays live through the synchronous call.
    unsafe {
        let _com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok().then(|| Com);
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let decoder = wic.CreateDecoderFromFilename(&HSTRING::from(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
        let (mut w, mut h) = (0, 0);
        decoder.GetFrame(0)?.GetSize(&mut w, &mut h)?;
        ensure!(fits(w, h) && (!preview || w.max(h) <= 2048), "This picture is too large");
    }
    glaze_app::picture::open(path).context("Windows could not read this picture")?;
    Ok(ext)
}

pub(super) fn trim(cache: &Path, budget: u64) -> Result<()> {
    let mut files = Vec::new();
    let mut bytes = 0;
    for entry in fs::read_dir(cache)? {
        let entry = entry?;
        let path = entry.path();
        if path.extension().is_some_and(|x| x == "jpg" || x == "png")
            && path.file_stem().and_then(|s| s.to_str()).is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())) {
            let meta = entry.metadata()?;
            bytes += meta.len();
            files.push((meta.modified()?, path, meta.len()));
        }
    }
    files.sort_unstable();
    for (_, path, size) in files {
        if bytes <= budget { break; }
        fs::remove_file(path)?;
        bytes -= size;
    }
    Ok(())
}
