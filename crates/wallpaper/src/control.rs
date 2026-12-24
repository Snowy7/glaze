//! Live configuration: follows `config.json` and the theme folder while the
//! wallpaper runs, so a theme switch or pause toggle needs no restart.

use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::Result;
use glaze_config::Config;
use glaze_desktop::{ConfigWatcher, Rect, display_paths, monitor_infos, watch_config};
use glaze_fswatch::{Event, Watch};
use glaze_theme::LoadedTheme;
use windows::Win32::Foundation::{LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::PostThreadMessageW;

use crate::engine::Engine;
use crate::window::{WM_CONFIG, WM_RELOAD};

/// Coalesces the burst of events one config save produces.
const CONFIG_DEBOUNCE: Duration = Duration::from_millis(100);

/// The strongest invalidation wins when several notifications arrive before one tick.
/// Zero (also used by older callers of WM_RELOAD) conservatively reloads all assets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Change {
    Manifest = 1,
    Effects = 2,
    All = 3,
}

impl Change {
    pub fn from_message(value: WPARAM) -> Self {
        match value.0 {
            1 => Self::Manifest,
            2 => Self::Effects,
            _ => Self::All,
        }
    }

    pub fn classify(root: &Path, event: Event, output: Option<&Path>) -> Option<Self> {
        let Event::Paths(paths) = event else {
            return Some(Self::All);
        };
        paths
            .into_iter()
            .filter_map(|path| {
                let relative = path.strip_prefix(root).unwrap_or(&path);
                if output == Some(path.as_path())
                    || relative
                        .extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("tmp"))
                    || relative.starts_with(".editor")
                    || relative == Path::new("credits.json")
                    || relative == Path::new("CREDITS.md")
                {
                    return None;
                }
                Some(
                    if relative == Path::new("theme.json") || relative == Path::new("preview.jpg") {
                        Self::Manifest
                    } else if relative.starts_with("effects") {
                        Self::Effects
                    } else {
                        Self::All
                    },
                )
            })
            .max()
    }
}

/// What a config change asks of the engine.
#[derive(Debug, PartialEq, Eq)]
enum Action {
    /// `display_themes` changed.
    SetDisplays,
    SwitchTheme(String),
    UpdateRenderer,
    /// Paused / pause-on-battery / pause-on-fullscreen changed.
    UpdateHold,
    /// `static_snapshot` was switched; off puts the user's wallpaper back right away.
    SetSnapshot(bool),
}

/// The actions that take the engine from `old` to `new`.
fn actions(old: &Config, new: &Config) -> Vec<Action> {
    let mut actions = Vec::new();
    if old.engine != new.engine {
        actions.push(Action::UpdateRenderer);
    }
    if old.display_themes != new.display_themes {
        actions.push(Action::SetDisplays);
    }
    if old.theme != new.theme {
        actions.push(Action::SwitchTheme(new.theme.clone()));
    }
    if (
        old.paused,
        old.pause_on_battery,
        old.pause_on_fullscreen,
        old.engine.during_games,
    ) != (
        new.paused,
        new.pause_on_battery,
        new.pause_on_fullscreen,
        new.engine.during_games,
    ) {
        actions.push(Action::UpdateHold);
    }
    if old.static_snapshot != new.static_snapshot {
        actions.push(Action::SetSnapshot(new.static_snapshot));
    }
    actions
}

/// Applies config changes to the engine and keeps the file watches.
pub struct Live {
    /// The last config applied. A `THEME` command-line override stays in
    /// effect until the config's theme changes from what it was at startup.
    config: Config,
    apply_at: Option<Instant>,
    theme_watch: Option<Watch>,
    /// The folders of `display_themes`.
    display_watches: Vec<Watch>,
    _config_watch: ConfigWatcher,
}

impl Live {
    /// Starts following `config.json` and the folder of the theme in use.
    pub fn new(config: Config, theme_dir: &Path, own: &[Option<LoadedTheme>]) -> Result<Self> {
        // SAFETY: no preconditions.
        let thread = unsafe { GetCurrentThreadId() };
        let config_watch = watch_config(move || post(thread, WM_CONFIG))?;
        Ok(Self {
            config,
            apply_at: None,
            theme_watch: watch_theme(theme_dir, false),
            display_watches: watch_displays(own),
            _config_watch: config_watch,
        })
    }

    /// The config file changed; apply it after the debounce.
    pub fn schedule(&mut self) {
        self.apply_at
            .get_or_insert(Instant::now() + CONFIG_DEBOUNCE);
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.apply_at
    }

    /// Applies a pending config change once its debounce has passed.
    pub fn apply_due(&mut self, engine: &mut Engine) {
        // Studio can ask before the config watch/debounce fires. Read its saved selection
        // before answering, or an old wallpaper would be cached under the new geometry.
        if engine.preview_requested() {
            self.apply_at = Some(Instant::now());
        }
        if !self.apply_at.is_some_and(|t| Instant::now() >= t) {
            return;
        }
        self.apply_at = None;
        let new = match Config::load() {
            Ok(config) => config,
            Err(e) => return log::error!("{e:#}\n(keeping the current settings)"),
        };
        for action in actions(&self.config, &new) {
            match action {
                Action::UpdateRenderer => engine.apply_renderer_config(&new.engine),
                Action::SetDisplays => {
                    let own = display_themes(&new, engine.monitors());
                    self.display_watches = watch_displays(&own);
                    engine.set_own(own);
                    // Another main wallpaper loads them all anyway, which is the next action.
                    if new.theme == self.config.theme {
                        let dir = engine.theme_dir().to_path_buf();
                        if let Err(e) = engine.switch_theme(&dir) {
                            log::error!("changing one display's wallpaper: {e:#}");
                        }
                    }
                }
                Action::SwitchTheme(name) => self.switch_theme(engine, &name),
                Action::UpdateHold => engine.apply_config(&new),
                Action::SetSnapshot(on) => engine.set_static_snapshot(on),
            }
        }
        self.config = new;
    }

    /// Reloads the engine onto another theme and follows its folder. On
    /// failure the current theme keeps running.
    fn switch_theme(&mut self, engine: &mut Engine, name: &str) {
        let switched = glaze_theme::locate(Some(name)).and_then(|dir| {
            engine.switch_theme(&dir)?;
            Ok(dir)
        });
        match switched {
            Ok(dir) => self.theme_watch = watch_theme(&dir, false),
            Err(e) => {
                log::error!("cannot switch to theme {name:?}: {e:#}\n(keeping the current one)");
                engine.refused();
            }
        }
    }
}

/// The wallpaper each monitor has of its own (`config.display_themes`), in monitor order.
pub fn display_themes(config: &Config, monitors: &[Rect]) -> Vec<Option<LoadedTheme>> {
    if config.display_themes.is_empty() {
        return Vec::new();
    }
    let (infos, paths) = (monitor_infos(), display_paths());
    let name = |rect: &Rect| {
        let device = &infos.iter().find(|info| info.rect == *rect)?.device;
        let path = paths
            .iter()
            .find(|(name, _)| name == device)
            .map(|(_, path)| path);
        let own = path.and_then(|path| config.display_themes.get(path));
        own.or_else(|| config.display_themes.get(device))
            .filter(|name| **name != config.theme)
    };
    let load = |name: &String| {
        glaze_theme::locate(Some(name))
            .and_then(LoadedTheme::load)
            .inspect_err(|e| log::error!("{name:?} on its own display: {e:#}"))
            .ok()
    };
    monitors
        .iter()
        .map(|rect| name(rect).and_then(load))
        .collect()
}

fn watch_displays(own: &[Option<LoadedTheme>]) -> Vec<Watch> {
    own.iter()
        .flatten()
        .filter_map(|theme| watch_theme(&theme.dir, true))
        .collect()
}

/// Wakes the main thread with `WM_RELOAD` whenever a theme file changes, including descendants
/// and recovery after a folder replacement. No wakes while idle. `all` reloads everything for any
/// change: only the main wallpaper can take an edit in place.
fn watch_theme(dir: &Path, all: bool) -> Option<Watch> {
    // SAFETY: no preconditions.
    let thread = unsafe { GetCurrentThreadId() };
    let root = std::path::absolute(dir).ok()?;
    Watch::directory(dir, true, move |event| {
        if let Some(change) = Change::classify(&root, event, None) {
            let change = if all { Change::All } else { change };
            // SAFETY: posting to a thread id is always safe; failure means it is gone.
            let _ = unsafe {
                PostThreadMessageW(thread, WM_RELOAD, WPARAM(change as usize), LPARAM(0))
            };
        }
    })
    .inspect_err(|e| log::warn!("not watching {} for changes: {e:#}", dir.display()))
    .ok()
}

fn post(thread: u32, message: u32) {
    // SAFETY: posting to a thread id is always safe; failure means it is gone.
    let _ = unsafe { PostThreadMessageW(thread, message, WPARAM(0), LPARAM(0)) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_preview_write_cannot_mask_a_real_asset_change() {
        let root = Path::new(r"C:\draft");
        let out = root.join("preview.jpg");
        let classify = |files: &[&str]| {
            let event = Event::Paths(files.iter().map(|file| root.join(file)).collect());
            Change::classify(root, event, Some(&out))
        };
        assert_eq!(
            classify(&["preview.jpg", "preview.jpg.tmp", ".editor/test.wgsl"]),
            None
        );
        assert_eq!(
            classify(&["preview.jpg", "theme.json.tmp", "theme.json"]),
            Some(Change::Manifest)
        );
        assert_eq!(
            classify(&["effects/snow/pass.wgsl", "theme.json"]),
            Some(Change::Effects)
        );
        assert_eq!(
            classify(&["media/poster.jpg", "theme.json"]),
            Some(Change::All)
        );
        assert_eq!(
            Change::classify(root, Event::Rescan, Some(&out)),
            Some(Change::All)
        );
    }

    fn config(f: impl FnOnce(&mut Config)) -> Config {
        let mut config = Config::default();
        f(&mut config);
        config
    }

    #[test]
    fn identical_configs_ask_for_nothing() {
        assert!(actions(&Config::default(), &Config::default()).is_empty());
    }

    #[test]
    fn renderer_changes_are_applied_before_a_simultaneous_theme_switch() {
        let new = config(|c| {
            c.engine.fps = Some(24);
            c.theme = "rain-city".into();
        });
        assert_eq!(
            actions(&Config::default(), &new),
            [
                Action::UpdateRenderer,
                Action::SwitchTheme("rain-city".into())
            ]
        );
    }

    #[test]
    fn theme_change_switches_theme_only() {
        let new = config(|c| c.theme = "photo".into());
        assert_eq!(
            actions(&Config::default(), &new),
            [Action::SwitchTheme("photo".into())]
        );
    }

    #[test]
    fn a_display_of_its_own_is_set_before_the_main_wallpaper_loads() {
        let new = config(|c| {
            c.theme = "photo".into();
            c.display_themes = [("left".to_owned(), "rain-city".to_owned())].into();
        });
        assert_eq!(
            actions(&Config::default(), &new),
            [Action::SetDisplays, Action::SwitchTheme("photo".into())]
        );
    }

    #[test]
    fn each_pause_setting_updates_hold() {
        for new in [
            config(|c| c.paused = true),
            config(|c| c.pause_on_battery = false),
            config(|c| c.pause_on_fullscreen = false),
        ] {
            assert_eq!(actions(&Config::default(), &new), [Action::UpdateHold]);
        }
    }

    #[test]
    fn switching_the_static_snapshot_is_its_own_action() {
        let new = config(|c| c.static_snapshot = false);
        assert_eq!(
            actions(&Config::default(), &new),
            [Action::SetSnapshot(false)]
        );
    }

    #[test]
    fn simultaneous_changes_do_both() {
        let new = config(|c| {
            c.theme = "photo".into();
            c.paused = true;
        });
        assert_eq!(
            actions(&Config::default(), &new),
            [Action::SwitchTheme("photo".into()), Action::UpdateHold]
        );
    }
}
