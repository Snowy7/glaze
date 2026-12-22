//! Wallpaper sources: one per theme `kind`. A source draws into a screen's
//! swapchain image and says when it next needs to draw. The engine owns
//! pacing, pausing and clocks; sources own their GPU resources.
//!
//! Lightness contract: a source must do *no* work for frames it does not
//! need. Static content returns [`Redraw::OnChange`] and is drawn exactly
//! once per screen (plus after resizes / resumes / reloads).

mod app;
pub mod blit;
mod displays;
mod image;
mod scene;
pub mod shader;
mod slideshow;
mod stack;
pub mod stack_preview;
mod video;
mod web;
mod wic;

use std::time::Duration;

use anyhow::Result;
use glaze_theme::{LoadedTheme, Wallpaper};
use windows::Win32::Foundation::HWND;

use crate::gpu::Gpu;

/// Everything a source needs to draw one screen.
pub struct Frame<'a> {
    /// Stable index of the screen (sources keep per-screen state by it).
    pub screen: usize,
    /// Swapchain size in pixels.
    pub size: (u32, u32),
    /// Cursor in pixels, relative to this screen, top-left origin.
    pub mouse: [f32; 2],
    /// Engine clock: advances only while some screen is visible.
    pub clock: Duration,
    pub frame: u32,
    pub view: &'a wgpu::TextureView,
    pub encoder: &'a mut wgpu::CommandEncoder,
}

/// When a source next needs to draw.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Redraw {
    /// Animated: draw at this interval (the fps cap).
    Every(Duration),
    /// Draw once the engine clock reaches this time (e.g. next slide).
    At(Duration),
    /// Static: only when the engine marks a screen dirty.
    OnChange,
}

pub trait Source {
    /// A stack can keep its running base while layers are edited.
    fn stack(&mut self) -> Option<&mut stack::StackSource> {
        None
    }
    /// Size of the kept wallpaper texture; scaled shaders render directly into this target.
    fn render_size(&self, _screen: usize, size: (u32, u32)) -> (u32, u32) {
        size
    }
    /// True when every screen of one render size shows the same frame: the output depends on
    /// neither the screen nor the cursor. The engine then draws it once per frame into one
    /// kept frame that all those screens restore from.
    fn shared(&self) -> bool {
        false
    }
    /// True when loading the theme again shows exactly what this source would have: its frame
    /// is a function of the engine clock alone (a shader, a still image). The engine then drops
    /// it while every screen has been covered for a while and loads it again on the way back.
    /// A video, slideshow or scene keeps its place in time instead (a reload would restart it).
    fn releasable(&self) -> bool {
        false
    }
    /// Advances time-based state once per engine tick, before any drawing
    /// (decode the next video frame, advance a slideshow, ...).
    fn update(&mut self, _gpu: &Gpu, _clock: Duration) {}
    /// Records the commands that draw one screen.
    fn render(&mut self, gpu: &Gpu, frame: Frame<'_>);
    fn redraw(&self, clock: Duration) -> Redraw;
    /// Whether a frame the engine woke for is `screen`'s: false where another display's wallpaper
    /// asked for it ([`displays`]).
    fn due(&self, _screen: usize, _clock: Duration) -> bool {
        true
    }
    /// Whether more frames of `screen` follow by themselves.
    fn moving(&self, _screen: usize, clock: Duration) -> bool {
        self.redraw(clock) != Redraw::OnChange
    }

    /// True while `screen` is drawn by a child window of the source's own (a
    /// WebView, an external app) instead of the swapchain. The engine then
    /// never acquires or presents a frame for it; a dirty screen calls
    /// [`layout`](Self::layout) instead of [`render`](Self::render). A native
    /// source may hand a screen back to the swapchain (e.g. to show a still
    /// of itself while paused) by returning false.
    fn native(&self, _screen: usize) -> bool {
        false
    }
    /// True once (then false) when `screen` has a frame that must be
    /// presented even while the engine is held, e.g. a still captured just
    /// before a WebView is hidden.
    fn take_dirty(&mut self, _screen: usize) -> bool {
        false
    }
    /// `screen`'s frame was just presented.
    fn presented(&mut self, _screen: usize) {}
    /// Native sources: a screen needs (re)laying out because it is new,
    /// resized, resumed or reloaded. `size` is its client size in pixels.
    fn layout(&mut self, _screen: usize, _hwnd: HWND, _size: (u32, u32)) {}
    /// A screen's [`Visibility`] changed: covered, minimized, or the whole
    /// engine held or released. Sources that keep running something of their
    /// own (a browser, a process) suspend it unless it is `Live`. Every screen
    /// is `Live` when a source is created.
    fn set_visibility(&mut self, _screen: usize, _hwnd: HWND, _visibility: Visibility) {}
}

/// Unlike startup's best-effort rendering, never replace a working frame with
/// a black fallback base or a partially compiled stack.
pub fn checked(mut source: Box<dyn Source>) -> Result<Box<dyn Source>> {
    if let Some(stack) = source.stack() {
        stack.check()?;
    }
    Ok(source)
}

/// Returns true if the edit was applied in place. A changed asset or base needs a new source.
pub fn edit(
    gpu: &Gpu,
    source: &mut dyn Source,
    old: &LoadedTheme,
    next: &LoadedTheme,
    change: crate::control::Change,
) -> Result<bool> {
    use crate::control::Change;
    let (Wallpaper::Stack(before), Wallpaper::Stack(after)) =
        (&old.theme.wallpaper, &next.theme.wallpaper)
    else {
        return Ok(false);
    };
    if change == Change::All
        || old.dir != next.dir
        || !stack::keeps_base(&before.base, &after.base)
        || before.fps != after.fps
    {
        return Ok(false);
    }
    // Saved compositions also publish a gallery cover. A theme may explicitly
    // reference that cover as source media, in which case it must be decoded.
    use glaze_theme::stack::{Base, Layer};
    let poster = std::path::Path::new("preview.jpg");
    let asset = match &after.base {
        Base::Image(b) => Some(&b.source),
        Base::Video(b) => Some(&b.source),
        Base::Shader(b) => Some(&b.source),
        Base::Glsl(b) => Some(&b.source),
        Base::Scene(b) => Some(&b.source),
        _ => None,
    };
    if change == Change::Effects && asset.is_some_and(|path| path.starts_with("effects")) {
        return Ok(false);
    }
    if matches!(&after.base, Base::Image(image) if image.source == poster)
        || after
            .layers
            .iter()
            .any(|l| matches!(l, Layer::Image(image) if image.source == poster))
    {
        return Ok(false);
    }
    let Some(stack) = source.stack() else {
        return Ok(false);
    };
    if !stack.errors.is_empty() {
        return Ok(false);
    }
    stack.edit(gpu, next, before, after, change == Change::Manifest)?;
    Ok(true)
}

/// How much of a screen anyone can see.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Visibility {
    /// On screen and running.
    Live,
    /// Paused but still seen (held while uncovered, e.g. the second monitor
    /// while a game is fullscreen): show a still of the wallpaper.
    Still,
    /// Nobody can see it (covered or minimized): show nothing, cost nothing.
    Hidden,
}

impl Visibility {
    /// What a screen is: covered/minimized wins over held.
    pub fn of(held: bool, covered: bool) -> Self {
        match (covered, held) {
            (true, _) => Self::Hidden,
            (false, true) => Self::Still,
            (false, false) => Self::Live,
        }
    }
}

/// Builds the source for a theme. `screens` are the engine's screen windows,
/// in screen order, for sources that create child windows of their own.
///
/// A wallpaper whose big files are still being fetched shows its card's picture; the folder's
/// watch loads it again once they are there.
pub fn load(gpu: &Gpu, theme: &LoadedTheme, screens: &[HWND]) -> Result<Box<dyn Source>> {
    if !glaze_theme::media::missing(&theme.dir).is_empty()
        && let Some(poster) = poster(gpu, theme)
    {
        log::info!("{} waits for its files", theme.theme.name);
        return Ok(poster);
    }
    Ok(match &theme.theme.wallpaper {
        Wallpaper::Shader(w) => Box::new(shader::ShaderSource::new(gpu, theme, w)?),
        Wallpaper::Image(w) => Box::new(image::ImageSource::new(gpu, theme, w)?),
        Wallpaper::Slideshow(w) => Box::new(slideshow::SlideshowSource::new(gpu, theme, w)?),
        Wallpaper::Video(w) => Box::new(video::VideoSource::new(gpu, theme, w)?),
        Wallpaper::Scene(w) => Box::new(scene::SceneSource::new(gpu, theme, w)?),
        Wallpaper::Web(w) => Box::new(web::WebSource::new(theme, w, screens)?),
        Wallpaper::App(w) => Box::new(app::AppSource::new(theme, w, screens)?),
        Wallpaper::Stack(w) => Box::new(stack::StackSource::new(gpu, theme, w)?),
    })
}

/// The source for `theme`, or for several when some screens have a wallpaper of their `own` (one
/// entry per screen; short or empty means none).
pub fn load_displays(
    gpu: &Gpu,
    theme: &LoadedTheme,
    own: &[Option<LoadedTheme>],
    screens: &[HWND],
) -> Result<Box<dyn Source>> {
    if own.iter().all(Option::is_none) {
        return load(gpu, theme, screens);
    }
    let load = |theme: &LoadedTheme, screens: &[HWND]| load(gpu, theme, screens);
    Ok(Box::new(displays::Displays::load(theme, own, screens, load)?))
}

/// A native wallpaper's cheap covered-screen still, using the same poster names as Studio.
pub fn poster(gpu: &Gpu, theme: &LoadedTheme) -> Option<Box<dyn Source>> {
    let source = ["preview.png", "preview.jpg", "preview.jpeg", "preview.webp"]
        .into_iter()
        .map(std::path::PathBuf::from)
        .find(|path| theme.asset(path).is_file())?;
    let config = glaze_theme::ImageWallpaper {
        source,
        fit: glaze_theme::Fit::Cover,
    };
    image::ImageSource::new(gpu, theme, &config)
        .inspect_err(|e| log::warn!("wallpaper poster: {e:#}"))
        .ok()
        .map(|source| Box::new(source) as Box<dyn Source>)
}

/// Shown when a theme fails to load at startup: a dim red screen, so a
/// broken theme is obvious rather than silently black. Fix the theme and
/// it hot-reloads over this.
pub struct Broken;

impl Source for Broken {
    fn render(&mut self, _gpu: &Gpu, frame: Frame<'_>) {
        clear(
            frame.encoder,
            frame.view,
            wgpu::Color {
                r: 0.18,
                g: 0.0,
                b: 0.02,
                a: 1.0,
            },
        );
    }
    fn redraw(&self, _clock: Duration) -> Redraw {
        Redraw::OnChange
    }
}

/// Stands in for a source the engine released while every screen is covered
/// (`Engine::release`). Never drawn: the theme is loaded again before any screen shows.
pub struct Released;

impl Source for Released {
    fn render(&mut self, _gpu: &Gpu, frame: Frame<'_>) {
        clear(frame.encoder, frame.view, wgpu::Color::BLACK);
    }
    fn redraw(&self, _clock: Duration) -> Redraw {
        Redraw::OnChange
    }
}

/// A render pass that only clears `view`.
pub fn clear(encoder: &mut wgpu::CommandEncoder, view: &wgpu::TextureView, color: wgpu::Color) {
    begin(encoder, view, wgpu::LoadOp::Clear(color));
}

/// Begins a single-color-attachment pass on `view`.
pub fn begin<'e>(
    encoder: &'e mut wgpu::CommandEncoder,
    view: &wgpu::TextureView,
    load: wgpu::LoadOp<wgpu::Color>,
) -> wgpu::RenderPass<'e> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("wallpaper"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load,
                store: wgpu::StoreOp::Store,
            },
        })],
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::Visibility;

    #[test]
    fn covered_beats_held_and_held_but_seen_is_a_still() {
        assert_eq!(Visibility::of(false, false), Visibility::Live);
        assert_eq!(Visibility::of(true, false), Visibility::Still);
        assert_eq!(Visibility::of(false, true), Visibility::Hidden);
        assert_eq!(Visibility::of(true, true), Visibility::Hidden);
    }
}
