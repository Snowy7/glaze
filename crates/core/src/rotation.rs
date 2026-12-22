//! Changes the wallpaper on the schedule in `config.rotation`. Core sleeps until the next change.

use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime};

use glaze_config::Config;
use glaze_theme::rotation::{self, Record};

/// Loading a wallpaper competes with signing in, and with a game.
const AFTER_START: Duration = Duration::from_secs(60);
const DURING_A_GAME: Duration = Duration::from_secs(5 * 60);
/// When there was nothing to change to.
const RETRY: Duration = Duration::from_secs(60 * 60);

enum Request {
    Follow(String, glaze_config::Rotation, bool),
    Next,
}

pub struct Schedule {
    requests: Option<mpsc::Sender<Request>>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl Schedule {
    pub fn new(config: &Config) -> Self {
        let (send, requests) = mpsc::channel();
        let worker = std::thread::spawn(move || run(requests));
        let schedule = Self {
            requests: Some(send),
            worker: Some(worker),
        };
        schedule.follow(config);
        schedule
    }

    pub fn follow(&self, config: &Config) {
        self.send(Request::Follow(
            config.theme.clone(),
            config.rotation.clone(),
            config.wallpaper_enabled,
        ));
    }

    pub fn next(&self) {
        self.send(Request::Next);
    }

    fn send(&self, request: Request) {
        if let Some(send) = &self.requests
            && send.send(request).is_err()
        {
            log::warn!("wallpaper rotation worker stopped");
        }
    }
}

impl Drop for Schedule {
    fn drop(&mut self) {
        self.requests = None;
        if let Some(worker) = self.worker.take() {
            crate::finish_worker(worker, Duration::from_millis(600));
        }
    }
}

// Only this worker reads or updates the rotation record. Sleep until an edit or the actual
// deadline, with no timer at all while rotation is off.
fn run(requests: mpsc::Receiver<Request>) {
    let started = Instant::now();
    let mut due: Option<Instant> = None;
    loop {
        let request = match due {
            Some(at) => requests.recv_timeout(at.saturating_duration_since(Instant::now())),
            None => requests
                .recv()
                .map_err(|_| mpsc::RecvTimeoutError::Disconnected),
        };
        let scheduled = match request {
            Ok(Request::Follow(theme, rotation, enabled)) => {
                due = None;
                if enabled && rotation.every != 0 {
                    let (mut record, now) = (Record::load(), SystemTime::now());
                    if record.follow(&theme, now)
                        && let Err(error) = record.save()
                    {
                        log::warn!("rotation.json: {error:#}");
                    }
                    due = record
                        .left(&rotation, now)
                        .map(|left| (Instant::now() + left).max(started + AFTER_START));
                }
                continue;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if glaze_desktop::fullscreen_app_in_front() {
                    due = Some(Instant::now() + DURING_A_GAME);
                    continue;
                }
                due = Some(Instant::now() + RETRY);
                true
            }
            Ok(Request::Next) => false,
        };
        if let Err(error) = change(scheduled) {
            log::warn!("changing the wallpaper: {error:#}");
        }
    }
}

fn change(scheduled: bool) -> anyhow::Result<()> {
    let before = Config::load()?;
    if scheduled && (!before.wallpaper_enabled || before.rotation.every == 0) {
        return Ok(());
    }
    let Some(next) = rotation::pick(&before) else {
        return Ok(());
    };
    // A scan can take seconds. Preserve unrelated edits, and let a manual choice win.
    let mut current = Config::load()?;
    if apply_choice(&before, &mut current, next) {
        current.save()?;
    }
    Ok(())
}

fn apply_choice(before: &Config, current: &mut Config, next: String) -> bool {
    if current.theme == before.theme
        && current.wallpaper_enabled == before.wallpaper_enabled
        && current.rotation == before.rotation
    {
        current.theme = next;
        current.wallpaper_enabled = true;
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_late_scan_preserves_edits_and_cannot_replace_a_manual_choice() {
        let before = Config::default();
        let mut current = before.clone();
        current.paused = !before.paused;
        assert!(apply_choice(&before, &mut current, "next".into()));
        assert_ne!(current.paused, before.paused);
        current.theme = "manual".into();
        assert!(!apply_choice(&before, &mut current, "late".into()));
        assert_eq!(current.theme, "manual");
    }
}
