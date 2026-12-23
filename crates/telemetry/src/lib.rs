//! Opt-in reports. Call init after installing the process's normal logging hook.
mod displays;
mod events;
mod spool;
#[cfg(test)]
mod tests;
mod transport;
mod windows_log;

use anyhow::Result;
pub use events::*;
use glaze_config::{Config, PrivacyConfig};
use glaze_desktop::health::{self, Trouble};
use glaze_fswatch::Watch;
use std::{
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicU8, AtomicU32, Ordering},
        mpsc,
    },
    time::SystemTime,
};

const USAGE: u8 = 1;
const ERRORS: u8 = 2;
static CONSENT: AtomicU8 = AtomicU8::new(0);
static WAKE: OnceLock<mpsc::SyncSender<()>> = OnceLock::new();
static PROCESS: OnceLock<Process> = OnceLock::new();

pub fn available() -> bool {
    option_env!("GLAZE_POSTHOG_KEY").is_some_and(|key| !key.trim().is_empty())
}

fn refresh() {
    let privacy = Config::load().map(|c| c.privacy).unwrap_or_default();
    CONSENT.store(
        u8::from(privacy.shares_usage()) | (u8::from(privacy.shares_errors()) << 1),
        Ordering::Release,
    );
    if let Some(tx) = WAKE.get() {
        let _ = tx.try_send(());
    }
}

fn watch() {
    static WATCH: OnceLock<Watch> = OnceLock::new();
    if let Ok(dir) = glaze_config::dir() {
        if let Ok(watch) = Watch::files(&dir, &["config.json"], refresh) {
            let _ = WATCH.set(watch);
        } else if let Some(parent) = dir.parent() {
            // A fresh profile may not have a Glaze folder until the first save.
            static FIRST: OnceLock<Watch> = OnceLock::new();
            if let Ok(first) = Watch::files(parent, &["glaze"], || {
                if WATCH.get().is_none() {
                    watch();
                }
            }) {
                let _ = FIRST.set(first);
            }
        }
    }
    refresh();
}

enum Work {
    Report(Event),
    Displays([u32; 2]),
}

fn submit(work: Work) {
    static WORKER: OnceLock<mpsc::SyncSender<Work>> = OnceLock::new();
    let tx = WORKER.get_or_init(|| {
        let (tx, rx) = mpsc::sync_channel(64);
        let _ = std::thread::Builder::new()
            .name("glaze-telemetry".into())
            .spawn(move || {
                for item in rx {
                    let event = match item {
                        Work::Report(event) => event,
                        Work::Displays(counts) => {
                            if !Config::load().is_ok_and(|c| c.privacy.shares_usage()) {
                                continue;
                            }
                            displays::snapshot(counts)
                        }
                    };
                    let _ = spool::append(event);
                }
            });
        tx
    });
    let _ = tx.try_send(work);
}

/// A bounded nonblocking handoff. The writer checks current consent again under the spool lock.
pub fn report(event: Event) {
    let class = if event.is_error() { ERRORS } else { USAGE };
    if available() && CONSENT.load(Ordering::Acquire) & class != 0 {
        submit(Work::Report(event));
    }
}

/// The displays changed: how many widgets now show on another display because theirs is gone, and
/// how many went back to their own.
pub fn displays_changed(moved_widgets: u32, healed_widgets: u32) {
    if available() && CONSENT.load(Ordering::Acquire) & USAGE != 0 {
        submit(Work::Displays([moved_widgets, healed_widgets]));
    }
}

/// Counts that something was used, at most once a run.
pub fn used(feature: Feature) {
    static USED: Mutex<Vec<Feature>> = Mutex::new(Vec::new());
    if !available() || CONSENT.load(Ordering::Acquire) & USAGE == 0 {
        return;
    }
    let first = USED.lock().is_ok_and(|mut used| !used.contains(&feature) && { used.push(feature); true });
    if first {
        report(Event::FeatureUsed { feature });
    }
}

/// What `glaze_desktop::health` noticed in this process.
fn trouble(trouble: &Trouble) {
    /// A freeze that comes back every minute is one report too many after a while.
    const MOST: u32 = 10;
    static SENT: AtomicU32 = AtomicU32::new(0);
    let Some(&process) = PROCESS.get() else { return };
    let places = |stack: &[String]| stack.iter().filter_map(|at| Frame::try_from(at.clone()).ok()).collect();
    match *trouble {
        Trouble::Froze { milliseconds, over, stack } => {
            if SENT.fetch_add(1, Ordering::Relaxed) < MOST {
                report(Event::Froze { process, milliseconds, over, stack: places(stack), seen_by: SeenBy::Glaze });
            }
        }
        // The process ends as soon as this returns.
        Trouble::Crashed { code, stack } => {
            if CONSENT.load(Ordering::Acquire) & ERRORS != 0 {
                let _ = spool::append(Event::Crashed { process, code, stack: places(stack), seen_by: SeenBy::Glaze });
            }
        }
        Trouble::Logged { error, file, line, code } => {
            report(Event::Problem { process, error, source: Source::new(file, line), code });
        }
    }
}

pub fn child_restarted(name: &str, code: Option<i32>) {
    let process = match name {
        "shell" => Process::Shell,
        "wallpaper" => Process::Wallpaper,
        "index" => Process::Index,
        "styler" => Process::AppStyler,
        "plugins" => Process::Plugins,
        _ => return,
    };
    report(Event::ChildRestarted { process, code });
}

/// One JSON line per queued or recently delivered event, newest first.
pub fn pending() -> Vec<String> {
    if !available() {
        return vec![];
    }
    let Ok(snapshot) = spool::snapshot() else {
        return vec![];
    };
    let id = snapshot.install_id();
    snapshot
        .records
        .iter()
        .rev()
        .map(|r| {
            let state = if r.sent { "Sent" } else { "Queued" };
            let pretty = format!("{:#}", transport::payload(r, &id));
            format!(
                "{state}  {}",
                pretty.lines().map(str::trim).collect::<Vec<_>>().join(" ")
            )
        })
        .collect()
}

/// Delete local history, queued reports and the install id. Cannot recall delivered events.
pub fn forget() -> Result<()> {
    spool::forget()
}

pub fn consent_changed() -> Result<()> {
    if available() {
        refresh();
        spool::snapshot()?;
    }
    Ok(())
}

pub const INCLUDED: [&str; 3] = [
    "Glaze features and apps used, widget and plugin counts, screen layout and graphics hardware.",
    "Crashes, freezes, display problems and errors with cleaned diagnostics, Glaze and Windows versions and a random install ID.",
    "No personal files, window titles, messages, wallpaper, clipboard, keystrokes or names of other apps.",
];

fn snooze_path() -> Result<std::path::PathBuf> {
    Ok(glaze_config::dir()?.join("privacy-prompt-later"))
}

fn seconds() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn prompt_due(privacy: PrivacyConfig) -> bool {
    if !available() || !privacy.unanswered() {
        return false;
    }
    let until = snooze_path()
        .ok()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    seconds() >= until
}

/// This local preference is separate from reports and contains no identifier.
pub fn dismiss_prompt() -> Result<()> {
    if available() {
        std::fs::create_dir_all(glaze_config::dir()?)?;
        std::fs::write(snooze_path()?, (seconds() + 30 * 86400).to_string())?;
    }
    Ok(())
}

fn panic_hook(process: Process) {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if Config::load().is_ok_and(|c| c.privacy.shares_errors()) {
            let message = info
                .payload()
                .downcast_ref::<String>()
                .map(String::as_str)
                .or_else(|| info.payload().downcast_ref::<&str>().copied())
                .unwrap_or("panic");
            let location = info.location().map(|l| Source::new(l.file(), l.line()));
            let frames = health::here().into_iter().filter_map(|at| Frame::try_from(at).ok()).collect();
            let thread = std::thread::current()
                .name()
                .unwrap_or("unnamed")
                .to_owned()
                .into();
            // The process can abort as soon as this hook returns.
            let _ = spool::append(Event::Panic {
                process,
                message: Scrubbed::new(message),
                location,
                thread,
                frames,
            });
        }
        previous(info);
    }));
}

pub fn init(process: Process) {
    if !available() {
        return;
    }
    panic_hook(process);
    if PROCESS.set(process).is_ok() {
        health::tell(trouble);
    }
    static WATCHING: std::sync::Once = std::sync::Once::new();
    WATCHING.call_once(watch);
    let app = match process {
        Process::Files => App::Files,
        Process::Photos => App::Photos,
        Process::Studio => App::Studio,
        Process::Capture => App::Capture,
        Process::Media => App::Media,
        Process::Tasks => App::Tasks,
        Process::Settings => App::Settings,
        Process::Notes => App::Notes,
        Process::Calculator => App::Calculator,
        Process::Clock => App::Clock,
        Process::Tools => App::Tools,
        _ => return,
    };
    report(Event::AppOpened { app });
}

/// Only the primary supervisor sends. All other processes only append.
pub fn start_core() {
    if !available() {
        return;
    }
    let (tx, rx) = mpsc::sync_channel(1);
    if WAKE.set(tx).is_err() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("glaze-reports".into())
        .spawn(move || transport::run(rx));
}
