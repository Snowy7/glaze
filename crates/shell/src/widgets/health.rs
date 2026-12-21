//! Flicker health: cheap counters of the transitions a user sees as widgets flickering. The host
//! records each transition as it happens (no timer, no thread); when one kind passes its
//! threshold inside one [`WINDOW`], the episode is logged once and kept for [`Health::take`]
//! (the error report). Quiet desktops never trigger: one alt-tab, one Win+D or one display
//! change stays below every threshold.
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// How long an episode's counts accumulate before they start over.
pub const WINDOW: Duration = Duration::from_secs(10);
/// A hide right after a show (or a show right after a hide) is one blink.
const BLINK: Duration = Duration::from_secs(2);

/// What a flicker episode was mostly made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cause {
    /// One widget hidden and shown again within [`BLINK`], repeatedly.
    Blinks,
    /// Widget windows destroyed and made again (Explorer restarts, topmost changes).
    Recreations,
    /// Widgets found out of the desktop band and restacked.
    ZOrder,
    /// A widget's glass changed source (the engine's plate, its own fill, none).
    GlassFlips,
    /// The monitor set changed (displays added, removed, moved or rescaled).
    DisplayRebuilds,
}

impl Cause {
    const ALL: [Self; 5] = [
        Self::Blinks,
        Self::Recreations,
        Self::ZOrder,
        Self::GlassFlips,
        Self::DisplayRebuilds,
    ];
}

/// Events of one kind within one [`WINDOW`] that look like flicker rather than normal use.
const THRESHOLD: u32 = 3;

/// One flicker episode, for error reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Health {
    pub displays: usize,
    pub cause: Cause,
    /// The most blinks of any one widget, and that widget.
    pub blinks: u32,
    pub blinking: Option<String>,
    pub recreations: u32,
    pub z_order: u32,
    pub glass_flips: u32,
    pub display_rebuilds: u32,
}

/// Per widget: its last visibility change, and its blinks this window.
#[derive(Default)]
struct Widget {
    changed: Option<(Instant, bool)>,
    blinks: u32,
}

#[derive(Default)]
pub struct Counters {
    since: Option<Instant>,
    widgets: BTreeMap<String, Widget>,
    counts: [u32; Cause::ALL.len()],
    /// The last episode not yet taken.
    episode: Option<Health>,
}

impl Counters {
    /// `id`'s window was shown (`true`) or hidden.
    pub fn visibility(&mut self, id: &str, shown: bool, now: Instant, displays: usize) {
        self.window(now);
        let widget = self.widgets.entry(id.to_owned()).or_default();
        // A blink is out and back: it counts when the widget returns.
        let blink = shown
            && widget
                .changed
                .is_some_and(|(at, was)| !was && now.saturating_duration_since(at) <= BLINK);
        widget.changed = Some((now, shown));
        if blink {
            widget.blinks += 1;
            let blinks = widget.blinks;
            let most = &mut self.counts[Cause::Blinks as usize];
            *most = (*most).max(blinks);
            self.check(displays);
        }
    }

    /// One more event of `cause` (not [`Cause::Blinks`], which [`Self::visibility`] counts).
    pub fn record(&mut self, cause: Cause, now: Instant, displays: usize) {
        debug_assert!(cause != Cause::Blinks);
        self.window(now);
        self.counts[cause as usize] += 1;
        self.check(displays);
    }

    /// The last flicker episode, once.
    pub fn take(&mut self) -> Option<Health> {
        self.episode.take()
    }

    /// Starts a new window once the current one is over.
    fn window(&mut self, now: Instant) {
        if self
            .since
            .is_none_or(|since| now.saturating_duration_since(since) > WINDOW)
        {
            self.since = Some(now);
            self.counts = Default::default();
            for widget in self.widgets.values_mut() {
                widget.blinks = 0;
            }
        }
    }

    /// Ends the window as an episode once a count reaches [`THRESHOLD`], naming the kind
    /// with the most events.
    fn check(&mut self, displays: usize) {
        let count = |cause: Cause| self.counts[cause as usize];
        let Some(cause) = Cause::ALL
            .into_iter()
            .filter(|&c| count(c) >= THRESHOLD)
            .rev()
            .max_by_key(|&c| count(c))
        else {
            return;
        };
        let blinking = self
            .widgets
            .iter()
            .filter(|(_, w)| w.blinks > 0)
            .max_by_key(|(_, w)| w.blinks)
            .map(|(id, _)| id.clone());
        let health = Health {
            displays,
            cause,
            blinks: count(Cause::Blinks),
            blinking,
            recreations: count(Cause::Recreations),
            z_order: count(Cause::ZOrder),
            glass_flips: count(Cause::GlassFlips),
            display_rebuilds: count(Cause::DisplayRebuilds),
        };
        log::info!("widget flicker suspected: {health:?}");
        self.episode = Some(health);
        // The next episode counts afresh.
        self.since = None;
        self.widgets.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_use_stays_quiet_and_a_blinking_widget_is_reported_once() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let mut health = Counters::default();
        // An alt-tab away and back, a Win+D repair and one display change: normal use.
        health.visibility("clock-1", false, at(0), 2);
        health.visibility("clock-1", true, at(800), 2);
        health.record(Cause::ZOrder, at(900), 2);
        health.record(Cause::DisplayRebuilds, at(1_000), 2);
        assert_eq!(health.take(), None);
        // Away longer than a blink is not one.
        health.visibility("clock-1", false, at(2_000), 2);
        health.visibility("clock-1", true, at(9_000), 2);
        assert_eq!(health.take(), None);
        // Then three quick blinks of one widget on a two-display desktop.
        for i in 0..3 {
            health.visibility("notes-1", false, at(9_100 + i * 300), 2);
            health.visibility("notes-1", true, at(9_200 + i * 300), 2);
        }
        let episode = health.take().expect("three blinks within the window");
        assert_eq!(episode.cause, Cause::Blinks);
        assert_eq!(episode.blinking.as_deref(), Some("notes-1"));
        assert_eq!((episode.blinks, episode.displays), (3, 2));
        assert_eq!(health.take(), None, "taken once");
    }

    #[test]
    fn counts_start_over_after_the_window_and_the_dominant_cause_wins() {
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        let mut health = Counters::default();
        health.record(Cause::ZOrder, at(0), 1);
        health.record(Cause::ZOrder, at(1), 1);
        // The window ended: these two are a new, quiet window.
        health.record(Cause::ZOrder, at(12), 1);
        health.record(Cause::GlassFlips, at(13), 1);
        assert_eq!(health.take(), None);
        for _ in 0..2 {
            health.record(Cause::DisplayRebuilds, at(14), 2);
        }
        health.record(Cause::ZOrder, at(14), 2);
        health.record(Cause::DisplayRebuilds, at(15), 2);
        let episode = health.take().expect("display storm");
        assert_eq!(episode.cause, Cause::DisplayRebuilds);
        assert_eq!((episode.display_rebuilds, episode.z_order, episode.glass_flips), (3, 2, 1));
    }
}
