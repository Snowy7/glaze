//! Changes the wallpaper on the schedule in `config.rotation`. Core sleeps until the next change.

use std::time::{Duration, Instant, SystemTime};

use glaze_config::Config;
use glaze_theme::rotation::{self, Record};

/// Loading a wallpaper competes with signing in, and with a game.
const AFTER_START: Duration = Duration::from_secs(60);
const DURING_A_GAME: Duration = Duration::from_secs(5 * 60);
/// When there was nothing to change to.
const RETRY: Duration = Duration::from_secs(60 * 60);

pub struct Schedule {
    due: Option<Instant>,
    started: Instant,
}

impl Schedule {
    pub fn new(config: &Config) -> Self {
        let mut schedule = Self {
            due: None,
            started: Instant::now(),
        };
        schedule.follow(config);
        schedule
    }

    pub fn due(&self) -> Option<Instant> {
        self.due
    }

    /// Takes in changed settings, and a wallpaper chosen by hand.
    pub fn follow(&mut self, config: &Config) {
        self.due = None;
        if config.rotation.every == 0 || !config.wallpaper_enabled {
            return;
        }
        let (mut record, now) = (Record::load(), SystemTime::now());
        if record.follow(&config.theme, now)
            && let Err(error) = record.save()
        {
            log::warn!("rotation.json: {error:#}");
        }
        self.due = record
            .left(&config.rotation, now)
            .map(|left| (Instant::now() + left).max(self.started + AFTER_START));
    }

    /// Changes the wallpaper once it is time. Saving the settings brings [`Self::follow`] back.
    pub fn run(&mut self) {
        if self.due.is_none_or(|due| Instant::now() < due) {
            return;
        }
        if glaze_desktop::fullscreen_app_in_front() {
            self.due = Some(Instant::now() + DURING_A_GAME);
            return;
        }
        self.due = Some(Instant::now() + RETRY);
        match rotation::change() {
            Ok(true) => log::info!("changed the wallpaper on schedule"),
            Ok(false) => {}
            Err(error) => log::warn!("changing the wallpaper: {error:#}"),
        }
    }
}
