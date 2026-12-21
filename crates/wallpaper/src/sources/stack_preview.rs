//! `glaze-wallpaper --preview <theme dir> --out <file.jpg> [--size WxH] [--fps N]`: Studio's
//! live preview of a draft theme. A headless child that never touches the desktop: it renders
//! the theme offscreen at `size`, writes `<out>.tmp` and renames it over `out` (so a reader
//! never sees half a file), and renders again whenever a file in the theme folder or a used
//! effect folder changes. While the wallpaper moves it renders at `fps` (default 10); a still
//! one costs nothing between changes. Studio stops it by ending the process.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use glaze_theme::{Fit, ImageWallpaper, LoadedTheme, Wallpaper};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Threading::{GetCurrentThreadId, INFINITE};
use windows::Win32::UI::WindowsAndMessaging::{
    MSG, MsgWaitForMultipleObjects, PM_NOREMOVE, PM_REMOVE, PeekMessageW, PostThreadMessageW,
    QS_POSTMESSAGE,
};

use super::{Redraw, Source};
use crate::control::Change;
use crate::gpu::Gpu;
use crate::snapshot::Offscreen;
use crate::window::WM_RELOAD;

pub struct PreviewArgs {
    pub theme: PathBuf,
    pub out: PathBuf,
    pub size: (u32, u32),
    pub fps: u32,
}

impl PreviewArgs {
    /// Parses the flags after `--preview <dir>`.
    pub fn parse(theme: String, rest: &mut impl Iterator<Item = String>) -> Result<Self> {
        let mut args = Self {
            theme: PathBuf::from(theme),
            out: PathBuf::new(),
            size: (1280, 720),
            fps: 10,
        };
        while let Some(flag) = rest.next() {
            let value = rest
                .next()
                .with_context(|| format!("{flag} needs a value"))?;
            match flag.as_str() {
                "--out" => args.out = PathBuf::from(value),
                "--size" => {
                    let (w, h) = value.split_once('x').context("--size is WxH")?;
                    args.size = (w.parse()?, h.parse()?);
                }
                "--fps" => args.fps = value.parse::<u32>()?.clamp(1, 60),
                _ => bail!("unknown preview flag {flag}"),
            }
        }
        if args.out.as_os_str().is_empty() {
            bail!("--preview needs --out <file.jpg>");
        }
        Ok(args)
    }
}

/// Runs until the process is ended.
pub fn run(args: PreviewArgs) -> Result<()> {
    // SAFETY: COM for WIC (decoding images, encoding the JPEG) on this thread.
    let _ = unsafe {
        windows::Win32::System::Com::CoInitializeEx(
            None,
            windows::Win32::System::Com::COINIT_MULTITHREADED,
        )
    };
    // The integrated GPU: a preview is small, and the desktop may be using the other one.
    let gpu = Gpu::opened(crate::gpu::Opening::start(
        glaze_config::GpuPreference::Integrated,
    ));
    // SAFETY: no preconditions.
    let thread = unsafe { GetCurrentThreadId() };
    // Create the thread's message queue before watching files. An edit can arrive
    // while the first shader compiles, before we enter the loop's first wait.
    let mut msg = MSG::default();
    // SAFETY: valid storage, inspecting this thread's queue without removing messages.
    let _ = unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE) };
    // Our own output must not reload the draft.
    let out = std::path::absolute(&args.out)?;
    let root = std::path::absolute(&args.theme)?;
    let _watch = glaze_fswatch::Watch::directory(&args.theme, true, move |event| {
        let Some(change) = Change::classify(&root, event, Some(&out)) else {
            return;
        };
        // SAFETY: posting to a thread id is always safe; failure means it is gone.
        let _ =
            unsafe { PostThreadMessageW(thread, WM_RELOAD, WPARAM(change as usize), LPARAM(0)) };
    })?;
    let factory = crate::snapshot::wic_factory()?;
    let mut target = Offscreen::new(&gpu, args.size)?;
    let center = [args.size.0 as f32 / 2.0, args.size.1 as f32 / 2.0];
    let started = Instant::now();
    let mut current: Option<(LoadedTheme, Box<dyn Source>)> = None;
    let mut reload = true;
    let mut change = Change::All;
    let mut frame = 0u32;
    loop {
        if reload {
            reload = false;
            let result = LoadedTheme::load(&args.theme).and_then(|theme| {
                if let Some((old, source)) = &mut current
                    && super::edit(&gpu, source.as_mut(), old, &theme, change)?
                {
                    *old = theme;
                } else {
                    let source = super::checked(preview_source(&gpu, &theme)?)?;
                    current = Some((theme, source));
                }
                Ok(())
            });
            if let Err(e) = result {
                log::error!("preview: {e:#}");
                change = change.max(Change::Effects);
            } else {
                change = Change::Manifest;
            }
        }
        let wait = match &mut current {
            // A failed edit keeps the last JPEG and waits for the repair.
            Some((_, source)) if change == Change::Manifest => {
                let clock = started.elapsed();
                frame = frame.wrapping_add(1);
                source.update(&gpu, clock);
                target.draw(&gpu, source.as_mut(), None, center, clock, frame);
                if let Err(e) = target.save(&factory, &args.out) {
                    log::error!("preview: {e:#}");
                }
                match source.redraw(clock) {
                    Redraw::Every(interval) => interval.max(Duration::from_secs(1) / args.fps),
                    Redraw::At(at) => at.saturating_sub(clock),
                    Redraw::OnChange => Duration::MAX,
                }
            }
            _ => Duration::MAX,
        };
        let ms = if wait == Duration::MAX {
            INFINITE
        } else {
            wait.as_millis().min(u128::from(INFINITE - 1)) as u32
        };
        // SAFETY: waits only on this thread's posted messages.
        unsafe { MsgWaitForMultipleObjects(None, false, ms, QS_POSTMESSAGE) };
        // SAFETY: drains this thread's queue; WM_RELOAD comes from the watches.
        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
            if msg.message == WM_RELOAD {
                change = change.max(Change::from_message(msg.wParam));
                reload = true;
            }
        }
    }
}

fn preview_source(gpu: &Gpu, theme: &LoadedTheme) -> Result<Box<dyn Source>> {
    // Native surfaces have no offscreen frame. Match the Studio gallery
    // instead of starting a web runtime or external app without a desktop.
    if matches!(theme.theme.wallpaper, Wallpaper::Web(_) | Wallpaper::App(_)) {
        let source = ["preview.png", "preview.jpg", "preview.jpeg", "preview.webp"]
            .into_iter()
            .map(PathBuf::from)
            .find(|file| theme.asset(file).is_file())
            .context("a web or app wallpaper needs a preview image for offscreen rendering")?;
        return Ok(Box::new(super::image::ImageSource::new(
            gpu,
            theme,
            &ImageWallpaper {
                source,
                fit: Fit::Cover,
            },
        )?));
    }
    super::load(gpu, theme, &[])
}

/// Draws one frame of `source` at `size` with the cursor at `mouse` (pixels) and returns the
/// target's tightly packed texels (BGRA in the engine's format; the effect tests also read
/// RGBA16F).
#[cfg(test)]
pub fn render(
    gpu: &Gpu,
    source: &mut dyn Source,
    size: (u32, u32),
    clock: Duration,
    frame: u32,
    mouse: [f32; 2],
) -> Vec<u8> {
    let mut target = Offscreen::new(gpu, size).unwrap();
    source.update(gpu, clock);
    target.draw(gpu, source, None, mouse, clock, frame);
    target.packed().unwrap()
}
