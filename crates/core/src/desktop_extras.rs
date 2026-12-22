//! Desktop extras (docs/desktop-extras.md) that stay in core: the opt-in Win11 "classic context
//! menu" switch, following `config.json` live, and the desktop view helpers the tray uses.
//!
//! Glaze's own right-click menu lives in the shell (`glaze-shell`, which core supervises),
//! so core loads no Direct2D and installs no mouse hook.

use std::sync::mpsc;
use std::time::Duration;

use glaze_config::Config;
use glaze_config::programs::Program;
use glaze_desktop::desktop_view::{DesktopView, IconSize};
use glaze_tweaks::classic_menu::{Change, ClassicMenu};
use windows::Win32::UI::WindowsAndMessaging::{
    MB_ICONINFORMATION, MB_OK, MB_SETFOREGROUND, MB_TOPMOST, MessageBoxW,
};
use windows::core::{HSTRING, w};

/// How long the tray waits for Explorer to describe the desktop before showing its
/// menu without that part (a hung Explorer must not hang the supervisor).
const VIEW_TIMEOUT: Duration = Duration::from_millis(400);

pub struct DesktopExtras {
    classic: Option<ClassicMenu>,
}

impl DesktopExtras {
    /// The settings worker owns this controller and its undo journal.
    pub fn new() -> Self {
        let classic = ClassicMenu::new()
            .inspect_err(|e| log::warn!("classic menu switch unavailable: {e:#}"))
            .ok();
        Self { classic }
    }

    pub fn apply(&mut self, config: &Config) {
        self.apply_classic(config.classic_context_menu);
        apply_routing(config);
    }

    /// Turns the classic context menu on or off to match the config. Explorer reads the
    /// setting when it starts, so a real change gets a notice (never an automatic restart).
    fn apply_classic(&mut self, wanted: bool) {
        let Some(classic) = &mut self.classic else {
            return;
        };
        match classic.set(wanted) {
            Ok(Change::Applied) => {
                log::info!("classic context menu {}", if wanted { "on" } else { "off" });
                notify_restart_explorer(wanted);
            }
            Ok(Change::Unchanged) => {}
            Err(e) => log::warn!("classic context menu not changed: {e:#}"),
        }
    }
}

/// Reconcile routing on startup and config changes. Disabling also recovers interrupted writes.
fn apply_routing(config: &Config) {
    if let Err(error) = route_folders(config.experimental.files_default) {
        log::warn!("folder routing unchanged: {error:#}");
    }
    for app in glaze_tweaks::app_routing::APPS {
        if let Err(error) = route_app(app, config.replace.offers(app)) {
            log::warn!("{app:?} is not offered to Windows: {error:#}");
        }
    }
}

pub fn route_folders(enabled: bool) -> anyhow::Result<bool> {
    let executable = std::env::current_exe()?.with_file_name(Program::Files.exe());
    glaze_tweaks::folder_routing::FolderRouting::new()?.set(enabled, &executable)
}

pub fn route_app(app: Program, offered: bool) -> anyhow::Result<bool> {
    let executable = std::env::current_exe()?.with_file_name(app.exe());
    glaze_tweaks::app_routing::set(app, offered, &executable)
}

/// Tells the user the classic menu change needs an Explorer restart. Shown on its own thread
/// so core's supervisor loop is not held up by the dialog.
fn notify_restart_explorer(classic: bool) {
    let state = if classic { "on" } else { "off" };
    let text = format!(
        "The classic Windows context menu is now {state}.\n\n\
         Explorer reads this setting when it starts: restart Explorer (Task Manager, \
         Windows Explorer, Restart) or sign out and back in to see it.\n\n\
         Glaze never restarts Explorer for you."
    );
    let spawned = std::thread::Builder::new()
        .name("classic-menu-notice".into())
        .spawn(move || {
            let flags = MB_OK | MB_ICONINFORMATION | MB_SETFOREGROUND | MB_TOPMOST;
            // SAFETY: both strings outlive the call, which blocks this thread until dismissed.
            unsafe { MessageBoxW(None, &HSTRING::from(text), w!("Glaze"), flags) };
        });
    if let Err(e) = spawned {
        log::warn!("could not show the Explorer restart notice: {e}");
    }
}

/// The desktop's icon size and whether its icons are shown, for the tray's check marks.
/// `None` when Explorer does not answer in time.
pub fn desktop_state() -> Option<(IconSize, bool)> {
    let (tx, rx) = mpsc::channel();
    std::thread::Builder::new()
        .name("desktop-state".into())
        .spawn(move || {
            let state = DesktopView::open()
                .and_then(|view| Ok((view.icon_size()?, view.icons_visible()?)))
                .inspect_err(|e| log::debug!("desktop state: {e:#}"))
                .ok();
            let _ = tx.send(state);
        })
        .ok()?;
    rx.recv_timeout(VIEW_TIMEOUT).ok().flatten()
}

/// Sets the desktop's icon size (on a thread of its own: Explorer answers over COM).
pub fn set_icon_size(size: IconSize) {
    on_desktop_view("icon size", move |view| view.set_icon_size(size));
}

/// Shows or hides the desktop icons.
pub fn toggle_icons() {
    on_desktop_view("desktop icons", |view| {
        view.set_icons_visible(!view.icons_visible()?)
    });
}

fn on_desktop_view(
    what: &'static str,
    action: impl FnOnce(&DesktopView) -> anyhow::Result<()> + Send + 'static,
) {
    let spawned = std::thread::Builder::new()
        .name("desktop-view".into())
        .spawn(move || {
            if let Err(e) = DesktopView::open().and_then(|view| action(&view)) {
                log::warn!("could not change the {what}: {e:#}");
            }
        });
    if let Err(e) = spawned {
        log::warn!("could not change the {what}: {e}");
    }
}
