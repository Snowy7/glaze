//! `audio`: what is playing, for the widgets that show it (docs/widgets.md, "Audio spectrum").
//! The spectrum itself comes from `glaze-sound`; here is when it is captured ([`Audio`], pure and
//! tested through the [`Engine`] trait): only while a *visible* instance subscribes and the host
//! isn't held. Otherwise there is no thread and no audio client at all.

use std::collections::{BTreeSet, HashMap};

pub use glaze_sound::{BINS, Capture, Frame, resample};
use serde_json::{Value, json};

use crate::bridge::Out;
use crate::wake::{Msg, Waker};

/// What capture is: started with the generation its frames will carry, and stopped.
pub trait Engine {
    fn start(&mut self, generation: u64);
    fn stop(&mut self);
}

struct Sub {
    instance: String,
    /// The widget's own id for the subscription.
    sub: String,
    bins: usize,
}

/// Every `audio` subscription and when capture runs for them: only while one belongs to a
/// visible instance and the host isn't held.
pub struct Audio<E> {
    engine: E,
    subs: Vec<Sub>,
    visible: BTreeSet<String>,
    held: bool,
    running: bool,
    /// Bumped on every start, so a frame from a capture that was stopped is ignored.
    generation: u64,
}

impl<E: Engine> Audio<E> {
    pub fn new(engine: E) -> Self {
        Self {
            engine,
            subs: Vec::new(),
            visible: BTreeSet::new(),
            held: false,
            running: false,
            generation: 0,
        }
    }

    /// Starts (or replaces) subscription `sub`.
    pub fn subscribe(&mut self, instance: &str, sub: &str, bins: usize) {
        self.subs
            .retain(|s| !(s.instance == instance && s.sub == sub));
        self.subs.push(Sub {
            instance: instance.to_owned(),
            sub: sub.to_owned(),
            bins,
        });
        self.sync();
    }

    pub fn unsubscribe(&mut self, instance: &str, sub: &str) {
        self.subs
            .retain(|s| !(s.instance == instance && s.sub == sub));
        self.sync();
    }

    /// Drops everything an instance subscribed (it reloaded or went away).
    pub fn forget(&mut self, instance: &str) {
        self.subs.retain(|s| s.instance != instance);
        self.sync();
    }

    /// Which instances are on screen and running right now.
    pub fn set_visible(&mut self, visible: BTreeSet<String>) {
        if visible != self.visible {
            self.visible = visible;
            self.sync();
        }
    }

    pub fn set_held(&mut self, held: bool) {
        self.held = held;
        self.sync();
    }

    fn wanted(&self) -> bool {
        !self.held && self.subs.iter().any(|s| self.visible.contains(&s.instance))
    }

    fn sync(&mut self) {
        match (self.wanted(), self.running) {
            (true, false) => {
                self.generation += 1;
                self.engine.start(self.generation);
                self.running = true;
            }
            (false, true) => {
                self.engine.stop();
                self.running = false;
            }
            _ => {}
        }
    }

    /// Whether capture is running (tests, logging).
    #[cfg(test)]
    fn running(&self) -> bool {
        self.running
    }

    /// The events for one frame from capture `generation`: each visible subscriber gets it at
    /// its own bin count, rounded to three decimals.
    pub fn on_frame(&self, generation: u64, frame: &Frame) -> Vec<Out> {
        if !self.running || generation != self.generation {
            return Vec::new();
        }
        let mut by_bins: HashMap<usize, Value> = HashMap::new();
        self.subs
            .iter()
            .filter(|s| self.visible.contains(&s.instance))
            .map(|s| {
                let value = by_bins.entry(s.bins).or_insert_with(|| {
                    Value::Array(resample(frame, s.bins).into_iter().map(round3).collect())
                });
                Out::Event {
                    instance: s.instance.clone(),
                    event: "sub",
                    data: json!({ "sub": s.sub, "value": value }),
                }
            })
            .collect()
    }
}

/// Three decimals keep the JSON small; rounded in f64 so it prints as `0.123`.
fn round3(level: f32) -> Value {
    json!((f64::from(level) * 1000.0).round() / 1000.0)
}

/// The real [`Engine`]: frames go to the main loop as [`Msg::Audio`].
pub struct Wasapi {
    waker: Waker,
    capture: Option<Capture>,
}

impl Wasapi {
    pub fn new(waker: Waker) -> Self {
        Self {
            waker,
            capture: None,
        }
    }
}

impl Engine for Wasapi {
    fn start(&mut self, generation: u64) {
        let waker = self.waker.clone();
        let sink = move |frame| waker.send(Msg::Audio { generation, frame });
        match Capture::spawn(sink) {
            Ok(capture) => self.capture = Some(capture),
            Err(e) => log::warn!("couldn't start audio capture: {e}"),
        }
    }

    fn stop(&mut self) {
        self.capture = None;
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;

    #[derive(Clone, Default)]
    struct Log(Rc<RefCell<Vec<String>>>);

    impl Engine for Log {
        fn start(&mut self, generation: u64) {
            self.0.borrow_mut().push(format!("start {generation}"));
        }

        fn stop(&mut self) {
            self.0.borrow_mut().push("stop".into());
        }
    }

    fn audio() -> (Audio<Log>, Log) {
        let log = Log::default();
        (Audio::new(log.clone()), log)
    }

    fn visible(instances: &[&str]) -> BTreeSet<String> {
        instances.iter().map(|s| (*s).to_owned()).collect()
    }

    fn events(log: &Log) -> Vec<String> {
        log.0.borrow().clone()
    }

    #[test]
    fn capture_starts_with_the_first_visible_subscriber_and_stops_with_the_last() {
        let (mut audio, log) = audio();
        audio.set_visible(visible(&["viz-1", "viz-2"]));
        assert!(events(&log).is_empty(), "nobody listens yet");
        audio.subscribe("viz-1", "a", 64);
        audio.subscribe("viz-2", "b", 100);
        audio.subscribe("viz-2", "c", 128);
        assert_eq!(events(&log), ["start 1"], "one capture for everyone");
        audio.unsubscribe("viz-1", "a");
        audio.unsubscribe("viz-2", "b");
        assert!(audio.running(), "viz-2 still listens");
        audio.unsubscribe("viz-2", "c");
        assert_eq!(events(&log), ["start 1", "stop"]);
        audio.subscribe("viz-1", "a", 64);
        assert_eq!(events(&log).last().unwrap(), "start 2", "a new generation");
    }

    #[test]
    fn subscribers_of_hidden_instances_do_not_count() {
        let (mut audio, log) = audio();
        audio.subscribe("viz-1", "a", 64);
        assert!(events(&log).is_empty(), "not visible: no capture");
        audio.set_visible(visible(&["viz-1"]));
        assert_eq!(events(&log), ["start 1"]);
        // Covered, paused or on a hidden layer: gone from the visible set.
        audio.set_visible(visible(&[]));
        assert_eq!(events(&log), ["start 1", "stop"]);
        // Another instance being visible doesn't start it.
        audio.set_visible(visible(&["clock-1"]));
        assert_eq!(events(&log).len(), 2);
        audio.set_visible(visible(&["viz-1", "clock-1"]));
        assert_eq!(events(&log).len(), 3);
    }

    #[test]
    fn a_held_host_does_not_capture_and_resumes_with_its_subscribers() {
        let (mut audio, log) = audio();
        audio.set_held(true);
        audio.set_visible(visible(&["viz-1"]));
        audio.subscribe("viz-1", "a", 64);
        assert!(events(&log).is_empty(), "held: no capture");
        audio.set_held(false);
        assert_eq!(events(&log), ["start 1"]);
        audio.set_held(true);
        assert_eq!(events(&log), ["start 1", "stop"]);
        audio.set_held(true);
        audio.set_held(false);
        assert_eq!(events(&log).len(), 3, "the subscription survived the hold");
    }

    #[test]
    fn a_reloaded_frame_or_a_removed_instance_drops_its_subscriptions() {
        let (mut audio, log) = audio();
        audio.set_visible(visible(&["viz-1", "viz-2"]));
        audio.subscribe("viz-1", "a", 64);
        audio.subscribe("viz-1", "b", 64);
        audio.subscribe("viz-2", "a", 64);
        audio.forget("viz-1"); // its `hello`
        assert!(audio.running(), "viz-2 remains");
        audio.forget("viz-2");
        assert_eq!(events(&log), ["start 1", "stop"]);
        // Subscribing again with the same id replaces, it doesn't pile up.
        audio.subscribe("viz-1", "a", 64);
        audio.subscribe("viz-1", "a", 128);
        audio.unsubscribe("viz-1", "a");
        assert_eq!(events(&log).last().unwrap(), "stop");
    }

    #[test]
    fn frames_go_to_visible_subscribers_at_their_resolution() {
        let (mut audio, _) = audio();
        audio.set_visible(visible(&["viz-1", "viz-2"]));
        audio.subscribe("viz-1", "a", 64);
        audio.subscribe("viz-2", "b", 100);
        audio.subscribe("hidden-1", "c", 128);
        let mut frame = [0.0; BINS];
        frame[0] = 0.12345;
        let out = audio.on_frame(1, &frame);
        assert_eq!(out.len(), 2, "the hidden instance gets nothing");
        let Out::Event {
            instance,
            event,
            data,
        } = &out[0]
        else {
            panic!()
        };
        assert_eq!((instance.as_str(), *event), ("viz-1", "sub"));
        assert_eq!(data["sub"], "a");
        let value = data["value"].as_array().unwrap();
        assert_eq!(value.len(), 64);
        assert_eq!(value[0], json!(0.123), "three decimals");
        let Out::Event { data, .. } = &out[1] else {
            panic!()
        };
        assert_eq!(data["value"].as_array().unwrap().len(), 100);
        // Frames from a capture that was stopped are ignored.
        assert!(audio.on_frame(7, &frame).is_empty());
        audio.set_held(true);
        assert!(audio.on_frame(1, &frame).is_empty());
    }
}
