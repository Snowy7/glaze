//! Native Windows styling for the active theme: keeps `glaze-tweaks`
//! in step with `config.json` (which theme) and `palette.json` (what the
//! wallpaper's `"auto"` colors resolve to). Both files are watched, so core
//! stays idle until one changes. Requests go to Tweaks' latest-request worker; core's
//! supervisor never waits for registry settling, signature hashing or settings broadcasts.
//!
//! The wallpaper rewrites `palette.json` every time it (re)loads a theme,
//! including hot reloads after a file edit, so that signal also re-reads the
//! theme's `windows` section: edits to it apply live.

use std::path::PathBuf;

use anyhow::{Context, Result};
use glaze_config::{Color, Config, Paint, themes};
use glaze_desktop::{ConfigWatcher, watch_config};
use glaze_theme::{LoadedTheme, WindowsStyle, windows::Resolved};
use glaze_tweaks::palette::{self, PaletteWatcher};
use glaze_tweaks::{Tweaks, terminal};
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{PostThreadMessageW, WM_APP};

/// Posted to the supervisor thread when `config.json` changes.
pub const WM_STYLE_CONFIG: u32 = WM_APP + 4;
/// Posted to the supervisor thread when `palette.json` changes.
pub const WM_STYLE_PALETTE: u32 = WM_APP + 5;

pub struct Styling {
    tweaks: Tweaks,
    /// The folder of the theme being styled, and the styling in effect: the user's look
    /// (`look.windows`, D2) over the theme's `windows` section.
    theme: Option<(PathBuf, Option<WindowsStyle>)>,
    /// The user's look, as last read from `config.json`.
    look: glaze_config::Look,
    /// Whether Windows Terminal follows (`system.terminal_colors`).
    terminal: bool,
    /// The config's theme the last time we looked. Like the wallpaper, we
    /// only switch when this changes, so a `THEME` override on the command
    /// line stays in effect through unrelated config edits.
    config_theme: String,
    // Dropped with `Styling`: stops the watch.
    _palette: Option<PaletteWatcher>,
}

/// Posts `message` to the calling thread whenever a watch fires.
fn post_here(message: u32) -> impl Fn() + Send + 'static {
    // SAFETY: no preconditions.
    let thread = unsafe { GetCurrentThreadId() };
    move || {
        // SAFETY: posting to a thread id is always safe; failure means it is gone.
        let _ = unsafe { PostThreadMessageW(thread, message, WPARAM(0), LPARAM(0)) };
    }
}

/// Watches `config.json` for the whole supervisor ([`WM_STYLE_CONFIG`]), until dropped. On its own:
/// styling that couldn't start must not leave core deaf to every other setting.
pub fn follow_config() -> Option<ConfigWatcher> {
    watch_config(post_here(WM_STYLE_CONFIG))
        .inspect_err(|e| log::warn!("settings changed from now on need a restart: {e:#}"))
        .ok()
}

impl Styling {
    /// Undoes any styling a crashed run left behind, then starts watching.
    /// `config_theme` is the config's current theme name. The calling thread must handle
    /// [`WM_STYLE_PALETTE`], and call [`Self::follow_config`] on [`WM_STYLE_CONFIG`].
    pub fn new(config_theme: &str) -> Result<Self> {
        let tweaks = Tweaks::new().context("undo journal")?;
        let config = Config::load().unwrap_or_default();
        Ok(Self {
            tweaks,
            theme: None,
            look: config.look,
            terminal: config.system.terminal_colors == Some(true),
            config_theme: config_theme.to_owned(),
            _palette: palette::watch(post_here(WM_STYLE_PALETTE))
                .inspect_err(|e| log::warn!("\"auto\" colors will not follow the wallpaper: {e:#}"))
                .ok(),
        })
    }

    /// Styles for the theme `name` (a name or folder, as in the config). A
    /// theme that fails to load leaves the current styling in place, like
    /// the wallpaper does.
    pub fn set_theme(&mut self, name: &str) {
        match glaze_theme::locate(Some(name)).and_then(LoadedTheme::load) {
            Ok(loaded) => self.use_theme(loaded),
            Err(e) => log::warn!("styling unchanged: {e:#}"),
        }
    }

    /// `config.json` changed: switch if its theme did.
    pub fn follow_config(&mut self) {
        let config = Config::load();
        let terminal = config.as_ref().map_or(self.terminal, |config| config.system.terminal_colors == Some(true));
        let switched = std::mem::replace(&mut self.terminal, terminal) != terminal;
        match config {
            Ok(config) if config.theme != self.config_theme => {
                self.look = config.look;
                self.set_theme(&config.theme);
                self.config_theme = config.theme;
            }
            Ok(config) if config.look != self.look || switched => {
                // The user's own Windows styling changed (D2): re-layer it over the theme's.
                self.look = config.look;
                self.palette_changed();
            }
            Ok(_) => {}
            Err(e) => log::warn!("styling unchanged: {e:#}"),
        }
    }

    /// The wallpaper wrote a palette (it loaded or reloaded its theme):
    /// re-read the theme's styling and re-resolve the `"auto"` colors.
    pub fn palette_changed(&mut self) {
        let Some((dir, _)) = &self.theme else { return };
        match LoadedTheme::load(dir) {
            Ok(loaded) => self.use_theme(loaded),
            // Mid-edit: the next write will fix it.
            Err(e) => log::warn!("styling unchanged: {e:#}"),
        }
    }

    /// Restores everything. Also happens on drop, so every exit path of
    /// the supervisor undoes styling.
    pub fn stop(&mut self) {
        self.theme = None;
        self.tweaks.deactivate();
        show_terminal(None);
    }

    fn use_theme(&mut self, loaded: LoadedTheme) {
        let palette = palette::read()
            .filter(|snapshot| snapshot.is_for(&loaded.dir))
            .map(|snapshot| snapshot.palette);
        let dark = self.tweaks.unmanaged_dark_mode();
        let resolved = glaze_theme::windows::resolve(&self.look, Some(&loaded.theme), palette, dark);
        show_terminal(self.terminal.then(|| terminal_colors(&self.look, &resolved, dark)).as_ref());
        self.theme = Some((loaded.dir, resolved.windows));
        self.apply();
    }

    fn apply(&mut self) {
        match &self.theme {
            Some((dir, Some(style))) => {
                // Only a palette computed for this very theme counts.
                let palette = palette::read()
                    .filter(|snapshot| snapshot.is_for(dir))
                    .map(|snapshot| snapshot.palette);
                self.tweaks.activate(style, palette.as_ref(), dir);
            }
            _ => self.tweaks.deactivate(),
        }
    }
}

fn show_terminal(colors: Option<&terminal::Colors>) {
    match terminal::set(colors) {
        Ok(true) => log::info!("Windows Terminal: {}", if colors.is_some() { "in the theme's colors" } else { "in its own colors" }),
        Ok(false) => {}
        Err(e) => log::warn!("Windows Terminal keeps its colors: {e:#}"),
    }
}

/// One of the ready-made themes has all it takes. For any other look it is how Windows draws its
/// title bars, a little toward the wallpaper.
fn terminal_colors(look: &glaze_config::Look, resolved: &Resolved, system_dark: bool) -> terminal::Colors {
    if let Some(theme) = themes::THEMES.iter().find(|theme| theme.on(look)) {
        let [background, text, accent] = [theme.surface, theme.text, theme.accent].map(themes::color);
        return terminal::Colors { background, text, accent, more: theme.more.map(themes::color).into() };
    }
    let style = resolved.windows.clone().unwrap_or_default();
    let dark = style.caption.map_or(style.dark_mode.unwrap_or(system_dark), |caption| caption.luminance() < 0.179);
    let background = style.caption.unwrap_or(Color(if dark { [28, 28, 30] } else { [245, 245, 247] }));
    terminal::Colors {
        background: resolved.dominant.map_or(background, |color| color.over(background, 0.06)),
        text: style.caption_text.unwrap_or(Color(if dark { [235, 235, 240] } else { [29, 29, 31] })),
        accent: resolved.accent.unwrap_or(Color([10, 132, 255])),
        more: Vec::new(),
    }
}
