//! The helper's event loop state (docs/plugins.md, "Lifecycle"): loads plugins on demand,
//! delivers events, applies their effects (diffed views, styles, coalesced timers, async
//! fetches), restarts a trapping plugin from its saved state and stops it after three strikes,
//! and saves and unloads plugins with nothing visible.
use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use anyhow::Result;
use glaze_plugin_api::wire::{self, HelperMsg, HostMsg, Status};
use glaze_plugin_api::{SizeClass, diff};
use glaze_plugin_sdk::view::Face;

use crate::runtime::exports::glaze::plugin::lifecycle::{Action, Event, FaceOpen};
use crate::runtime::glaze::plugin::http::{Header, Reply, Response};
use crate::runtime::glaze::plugin::pipes::PipeEvent;
use crate::runtime::glaze::plugin::websocket::SocketEvent;
use glaze_plugin_api::wire::{SystemEvent, WindowChange};
use crate::runtime::glaze::plugin::native::{NativeMessage, NativeReply};
use crate::runtime::glaze::plugin::types::{Error as WitError, SizeClass as WitSize};
use crate::runtime::{Effect, Instance, Manifest, Runtime};

/// Nothing visible this long → saved and unloaded.
pub const IDLE_UNLOAD: Duration = Duration::from_secs(30);
/// Timers are rounded up to this grid so one wake serves every timer due together.
pub const TIMER_GRID: Duration = Duration::from_millis(250);
/// Window moves reach plugins at most once per this (one frame).
pub const MOVE_FRAME: Duration = Duration::from_millis(16);
/// The `action.instance` of a clicked toast's action.
pub const TOAST_INSTANCE: &str = "toast";
const STRIKES: usize = 3;
const STRIKE_WINDOW: Duration = Duration::from_secs(300);
/// Soft-budget overruns (`runtime::INPUT_BUDGET`/`EVENT_BUDGET`) are counted over this window:
/// the first is a warning, [`THROTTLE_AFTER`] throttle the plugin for [`THROTTLE`], and
/// [`RUNAWAY_AFTER`] stop it. A single slow event never stops a plugin.
const OVERRUN_WINDOW: Duration = Duration::from_secs(60);
const THROTTLE_AFTER: usize = 3;
const THROTTLE: Duration = Duration::from_secs(5);
const RUNAWAY_AFTER: usize = 20;

/// What reaches the loop: shell frames and I/O completions from worker threads.
pub enum Input {
    Removed(String),
    Host(HostMsg),
    Http { plugin: String, id: u64, result: Result<crate::caps::Fetched, String> },
    Native { plugin: String, id: u64, result: Result<Vec<u8>, String> },
    NativeEvent(glaze_native_host::NativeEvent),
    Socket { plugin: String, event: SocketEvent },
    Pipe { plugin: String, event: PipeEvent },
    PipeHttp { plugin: String, id: u64, result: Result<crate::io::PipeReply, String> },
    /// The user clicked a toast that carried `action`; it reaches the plugin as `event::action`
    /// with the instance [`TOAST_INSTANCE`].
    Toast { plugin: String, action: String },
    Eof,
}

struct Placed {
    face: String,
    size: SizeClass,
    settings: String,
}

struct Loaded {
    manifest: Manifest,
    dir: PathBuf,
    instance: Option<Instance>,
    faces: BTreeMap<String, Placed>,
    last: HashMap<String, Face>,
    strikes: Vec<Instant>,
    /// Restart after a trap no sooner than this (the throttle).
    retry_at: Option<Instant>,
    stopped: Option<String>,
    idle_since: Option<Instant>,
    /// Recent soft-budget overruns, and the end of the current throttle (its timers wait and
    /// system events skip it until then; input and I/O are still delivered).
    overruns: Vec<Instant>,
    throttled: Option<Instant>,
}

pub struct Host<W: Write> {
    pub rt: Runtime,
    plugins: HashMap<String, Loaded>,
    /// instance → plugin
    owners: HashMap<String, String>,
    /// `(due, seq)` → `(plugin, timer id, period)`
    timers: BTreeMap<(Instant, u64), (String, String, Option<Duration>)>,
    seq: u64,
    epoch: Instant,
    held: bool,
    out: W,
    tx: Sender<Input>,
    /// The native-module lane, started by the first plugin that declares `native` modules.
    native: Option<crate::native::Lane>,
    /// The latest move per window, flushed at `moves_due`.
    moves: BTreeMap<u64, SystemEvent>,
    moves_due: Option<Instant>,
    notification_plugins: Vec<String>,
    /// The topics last reported in [`HelperMsg::Demand`].
    demand: Vec<String>,
    /// A game freezes deadlines; state coalesces, while socket/pipe traffic retains order.
    game: bool,
    deferred: Vec<Input>,
}

fn size(size: SizeClass) -> WitSize {
    match size {
        SizeClass::Small => WitSize::Small,
        SizeClass::Medium => WitSize::Medium,
        SizeClass::Large => WitSize::Large,
    }
}

impl<W: Write> Host<W> {
    pub fn new(rt: Runtime, out: W, tx: Sender<Input>) -> Self {
        Self { rt, plugins: HashMap::new(), owners: HashMap::new(), timers: BTreeMap::new(), seq: 0, epoch: Instant::now(), held: false, out, tx, native: None, moves: BTreeMap::new(), moves_due: None, notification_plugins: Vec::new(), demand: Vec::new(), game: false, deferred: Vec::new() }
    }

    pub fn out(&mut self) -> &mut W {
        &mut self.out
    }

    fn send(&mut self, message: HelperMsg) {
        if let Err(e) = wire::write(&mut self.out, &message) {
            log::warn!("writing to the shell: {e}");
        }
    }

    fn status(&mut self, plugin: &str, status: Status) {
        self.send(HelperMsg::Status { plugin: plugin.into(), status });
    }

    /// Handles one shell message; `false` means shut down.
    pub fn on_host(&mut self, message: HostMsg, now: Instant) -> bool {
        if self.game && !matches!(message, HostMsg::GameActivity(_) | HostMsg::Shutdown | HostMsg::Remove { .. } | HostMsg::Stats) {
            self.defer(Input::Host(message));
            return true;
        }
        match message {
            HostMsg::GameActivity(active) => {
                if self.game == active { return true; }
                self.game = active;
                for instance in self.plugins.values().filter_map(|p| p.instance.as_ref()) {
                    instance.store.data().set_game_activity(active);
                }
                log::info!("game background pause: {active}");
                if active {
                    self.moves_due = None;
                    for (_, event) in std::mem::take(&mut self.moves) {
                        self.defer(Input::Host(HostMsg::System(event)));
                    }
                } else {
                    for input in std::mem::take(&mut self.deferred) {
                        self.on_input(input, now);
                    }
                }
            }
            HostMsg::Open { plugin, dir, instance, face, size, settings } => {
                if !self.register(&plugin, dir) {
                    return true;
                }
                let entry = self.plugins.get_mut(&plugin).expect("inserted above");
                if !entry.manifest.contributes(&face) {
                    log::warn!("plugin {plugin} has no face {face:?}");
                    return true;
                }
                entry.idle_since = None;
                let settings = entry.manifest.with_defaults(&face, &settings);
                let placed = Placed { face: face.clone(), size, settings: settings.clone() };
                let reopened = entry.faces.insert(instance.clone(), placed).is_some();
                self.owners.insert(instance.clone(), plugin.clone());
                if self.ensure_loaded(&plugin, now) == Some(false) {
                    let open = FaceOpen { instance, face, size: self::size(size), settings };
                    self.deliver(&plugin, if reopened { Event::Resize(open) } else { Event::Open(open) }, now);
                }
            }
            HostMsg::Options { instance, settings } => {
                let Some(plugin) = self.owners.get(&instance).cloned() else { return true };
                let Some(entry) = self.plugins.get_mut(&plugin) else { return true };
                let Some(face) = entry.faces.get(&instance).map(|p| p.face.clone()) else { return true };
                let settings = entry.manifest.with_defaults(&face, &settings);
                let placed = entry.faces.get_mut(&instance).expect("found above");
                placed.settings = settings.clone();
                let open = FaceOpen { instance, face: placed.face.clone(), size: self::size(placed.size), settings };
                if self.plugins.get(&plugin).is_some_and(|p| p.instance.is_some()) {
                    self.deliver(&plugin, Event::Options(open), now);
                }
            }
            HostMsg::Close { instance } => {
                if let Some(plugin) = self.owners.remove(&instance) {
                    if let Some(entry) = self.plugins.get_mut(&plugin) {
                        entry.faces.remove(&instance);
                        entry.last.remove(&instance);
                    }
                    if self.plugins.get(&plugin).is_some_and(|p| p.instance.is_some()) {
                        self.deliver(&plugin, Event::Close(instance), now);
                    }
                }
            }
            HostMsg::Action { instance, action, value } => {
                match self.owners.get(&instance).cloned() {
                    Some(plugin) if self.ensure_loaded(&plugin, now).is_some() => {
                        log::debug!("action {action:?} on {instance} -> plugin {plugin}");
                        self.deliver(&plugin, Event::Action(Action { instance, action, value }), now);
                    }
                    Some(plugin) => log::warn!("action {action:?} on {instance}: plugin {plugin} didn't load"),
                    None => log::warn!("action {action:?} on {instance}: no face open there"),
                }
            }
            HostMsg::Command { plugin, dir, id } => {
                // A shortcut or menu item may be the first use: load the plugin from its folder.
                // With nothing of it visible, it unloads again after `IDLE_UNLOAD`.
                if !self.register(&plugin, dir) {
                    return true;
                }
                if !self.plugins[&plugin].manifest.invokable(&id) {
                    log::warn!("plugin {plugin} has no command or menu item {id:?}");
                } else if self.ensure_loaded(&plugin, now).is_some() {
                    self.deliver(&plugin, Event::Command(id), now);
                }
            }
            HostMsg::Held(held) => {
                self.held = held;
                let ids: Vec<String> = self.plugins.keys().cloned().collect();
                for id in ids {
                    let loaded = self.plugins[&id].instance.is_some();
                    if held && loaded {
                        self.deliver(&id, Event::Suspend, now);
                    } else if !held && loaded {
                        self.deliver(&id, Event::Resume, now);
                    } else if !held && !self.plugins[&id].faces.is_empty() {
                        self.ensure_loaded(&id, now);
                    }
                }
            }
            HostMsg::Stats => {
                let stats: Vec<HelperMsg> = self
                    .plugins
                    .iter()
                    .filter_map(|(id, p)| p.instance.as_ref().map(|i| HelperMsg::Stats { plugin: id.clone(), memory: i.memory() as u64, cpu_us: i.cpu.as_micros() as u64, events: i.events }))
                    .collect();
                for message in stats {
                    self.send(message);
                }
            }
            HostMsg::Shutdown => {
                let ids: Vec<String> = self.plugins.keys().cloned().collect();
                for id in ids {
                    self.unload(&id);
                }
                return false;
            }
            HostMsg::Remove { plugin, acknowledge } => {
                let mut instances: Vec<_> = self.owners.iter().filter(|(_, owner)| **owner == plugin).map(|(id, _)| id.clone()).collect();
                instances.extend(self.deferred.iter().filter_map(|input| match input {
                    Input::Host(HostMsg::Open { plugin: owner, instance, .. }) if *owner == plugin => Some(instance.clone()),
                    _ => None,
                }));
                self.deferred.retain(|input| !crate::quiet::belongs_to(input, &plugin, &instances));
                let native = self.plugins.get(&plugin).is_some_and(|p| !p.manifest.native.is_empty());
                self.unload(&plugin);
                self.plugins.remove(&plugin);
                self.owners.retain(|_, owner| owner != &plugin);
                self.timers.retain(|_, (owner, ..)| owner != &plugin);
                if acknowledge {
                    if native && let Some(lane) = &self.native { lane.send(crate::native::Job::Removed(plugin)); }
                    else { self.send(HelperMsg::Removed { plugin }); }
                }
            }
            HostMsg::System(event) => self.on_system(event, now),
        }
        self.sync_notification_demand();
        true
    }

    /// Knows `plugin` (from the manifest in `dir`) if it doesn't yet; `false` if it's refused.
    fn register(&mut self, plugin: &str, dir: String) -> bool {
        if self.plugins.contains_key(plugin) {
            return true;
        }
        let dir = PathBuf::from(dir);
        match Manifest::load(&dir) {
            Ok(manifest) if manifest.id == plugin => {
                let loaded = Loaded { manifest, dir, instance: None, faces: BTreeMap::new(), last: HashMap::new(), strikes: Vec::new(), retry_at: None, stopped: None, idle_since: None, overruns: Vec::new(), throttled: None };
                self.plugins.insert(plugin.into(), loaded);
                true
            }
            Ok(_) => false,
            Err(e) => {
                log::warn!("plugin {plugin} refused: {e:#}");
                self.status(plugin, Status::Stopped(format!("{e:#}")));
                false
            }
        }
    }

    /// The system topics a visible (placed, not held) loaded plugin subscribes to and may receive.
    pub fn topics(&self) -> Vec<String> {
        if self.game { return Vec::new(); }
        use crate::runtime::glaze::plugin::events::Topic;
        let topics = [(Topic::Windows, "windows"), (Topic::Monitors, "monitors"), (Topic::Media, "media"), (Topic::Power, "power"), (Topic::Theme, "theme")];
        let visible: Vec<&Instance> = self.plugins.values().filter(|p| !self.held && !p.faces.is_empty()).filter_map(|p| p.instance.as_ref()).collect();
        topics.into_iter().filter(|(topic, _)| visible.iter().any(|i| i.store.data().subscribed(*topic))).map(|(_, name)| name.to_owned()).collect()
    }

    fn sync_notification_demand(&mut self) {
        let topics = self.topics();
        if topics != self.demand {
            self.demand = topics.clone();
            self.send(HelperMsg::Demand { topics });
        }
        use crate::runtime::glaze::plugin::events::Topic;
        let mut plugins: Vec<_> = self.plugins.iter().filter(|(_, p)| !self.game && !self.held && !p.faces.is_empty()
            && p.instance.as_ref().is_some_and(|i| i.store.data().subscribed(Topic::Notifications)))
            .map(|(id, _)| id.clone()).collect();
        plugins.sort();
        if plugins != self.notification_plugins {
            self.notification_plugins = plugins.clone();
            self.send(HelperMsg::Notifications { plugins });
        }
    }

    /// Routes a system event to the plugins subscribed to its topic. Moves are coalesced: the
    /// latest per window is kept and flushed once a frame ([`MOVE_FRAME`]) by `tick`.
    fn on_system(&mut self, event: SystemEvent, now: Instant) {
        if let SystemEvent::Window { change, id, .. } = &event {
            if *change == WindowChange::Moved {
                self.moves.insert(*id, event);
                self.moves_due.get_or_insert(now + MOVE_FRAME);
                return;
            }
            self.moves.remove(id); // opened/closed/focused supersede a pending move
        }
        self.broadcast(event, now);
    }

    fn broadcast(&mut self, event: SystemEvent, now: Instant) {
        use crate::runtime::exports::glaze::plugin::lifecycle::{WindowChange as W, WindowEvent};
        use crate::runtime::glaze::plugin::events::Topic;
        let (topic, wit) = match event {
            SystemEvent::Window { change, id, title, process } => {
                let kind = match change {
                    WindowChange::Opened => W::Opened,
                    WindowChange::Closed => W::Closed,
                    WindowChange::Focused => W::Focused,
                    WindowChange::Moved => W::Moved,
                };
                (Topic::Windows, Event::Window(WindowEvent { kind, id, title, process }))
            }
            SystemEvent::Monitors => (Topic::Monitors, Event::Monitors),
            SystemEvent::Notification(json) => (Topic::Notifications, Event::Notification(json)),
            SystemEvent::Media(json) => (Topic::Media, Event::Media(json)),
            SystemEvent::Power => (Topic::Power, Event::Power),
            SystemEvent::Theme => (Topic::Theme, Event::Theme),
        };
        let ids: Vec<String> = self.plugins.iter().filter(|(_, p)|
            (topic != Topic::Notifications || !self.held && !p.faces.is_empty())
            && !p.throttled.is_some_and(|until| until > now)
            && p.instance.as_ref().is_some_and(|i| i.store.data().subscribed(topic))).map(|(id, _)| id.clone()).collect();
        for id in ids {
            self.deliver(&id, wit.clone(), now);
        }
    }

    /// Hands an I/O event to its plugin and returns the connection's read credit; a closed
    /// connection is forgotten.
    fn deliver_io(&mut self, plugin: &str, id: u64, closed: bool, event: Event, now: Instant) {
        let Some(instance) = self.plugins.get_mut(plugin).and_then(|p| p.instance.as_mut()) else { return };
        let state = instance.store.data_mut();
        if closed {
            if !state.closed(id) {
                return;
            }
        } else if let Some(conn) = state.conn(id) {
            conn.delivered();
        } else {
            return; // the plugin closed it; drop what was still in flight
        }
        self.deliver(plugin, event, now);
    }

    /// A worker's I/O completion.
    pub fn on_input(&mut self, input: Input, now: Instant) -> bool {
        if self.game && !matches!(input, Input::Host(_) | Input::Eof | Input::Removed(_)) {
            self.defer(input);
            return true;
        }
        match input {
            Input::Removed(plugin) => { self.send(HelperMsg::Removed { plugin }); true }
            Input::Host(message) => self.on_host(message, now),
            Input::Http { plugin, id, result } => {
                if self.plugins.get(&plugin).is_some_and(|p| p.instance.is_some()) {
                    let outcome = result.map(|f| Response { status: f.status, headers: Vec::new(), body: f.body }).map_err(WitError::Failed);
                    self.deliver(&plugin, Event::Http(Reply { id, outcome }), now);
                }
                true
            }
            Input::Native { plugin, id, result } => {
                if self.plugins.get(&plugin).is_some_and(|p| p.instance.is_some()) {
                    let outcome = result.map_err(WitError::Failed);
                    self.deliver(&plugin, Event::Native(NativeReply { id, outcome }), now);
                }
                true
            }
            Input::Socket { plugin, event } => {
                use crate::runtime::glaze::plugin::websocket::SocketEvent as S;
                let (id, closed) = match &event {
                    S::Opened(id) => (*id, false),
                    S::Message((id, _)) => (*id, false),
                    S::Closed((id, _)) => (*id, true),
                };
                // `opened` carries no credit; give it back so the count stays exact.
                if matches!(event, S::Opened(_)) {
                    if let Some(i) = self.plugins.get_mut(&plugin).and_then(|p| p.instance.as_mut())
                        && i.store.data().conn(id).is_some()
                    {
                        self.deliver(&plugin, Event::Socket(event), now);
                    }
                } else {
                    self.deliver_io(&plugin, id, closed, Event::Socket(event), now);
                }
                true
            }
            Input::Pipe { plugin, event } => {
                use crate::runtime::glaze::plugin::pipes::PipeEvent as P;
                let (id, closed) = match &event {
                    P::Data((id, _)) => (*id, false),
                    P::Closed(id) => (*id, true),
                };
                self.deliver_io(&plugin, id, closed, Event::Pipe(event), now);
                true
            }
            Input::PipeHttp { plugin, id, result } => {
                if self.plugins.get(&plugin).is_some_and(|p| p.instance.is_some()) {
                    let outcome = result
                        .map(|r| Response { status: r.status, headers: r.headers.into_iter().map(|(name, value)| Header { name, value }).collect(), body: r.body })
                        .map_err(WitError::Failed);
                    self.deliver(&plugin, Event::Http(Reply { id, outcome }), now);
                }
                true
            }
            Input::NativeEvent(event) => {
                if self.plugins.get(&event.plugin).is_some_and(|p| p.instance.is_some()) {
                    let message = NativeMessage { module: event.module, name: event.name, bytes: event.bytes };
                    self.deliver(&event.plugin, Event::NativeEvent(message), now);
                }
                true
            }
            Input::Toast { plugin, action } => {
                if self.ensure_loaded(&plugin, now).is_some() {
                    self.deliver(&plugin, Event::Action(Action { instance: TOAST_INSTANCE.into(), action, value: None }), now);
                }
                true
            }
            Input::Eof => false,
        }
    }

    /// Coalesce state, retaining ordered socket/pipe data with its read credit. Exhausting
    /// a socket's pause backlog closes it; resume delivers retained messages then the reason.
    fn defer(&mut self, input: Input) {
        if let Input::Socket { plugin, event } = &input {
            let id = match event {
                SocketEvent::Opened(id) | SocketEvent::Message((id, _)) | SocketEvent::Closed((id, _)) => *id,
            };
            // In particular, a worker's later close must not erase our overflow reason.
            if self.deferred.iter().any(|old| matches!(old,
                Input::Socket { plugin: owner, event: SocketEvent::Closed((socket, _)) } if owner == plugin && *socket == id
            )) {
                return;
            }
            if matches!(event, SocketEvent::Message(_))
                && self.deferred.iter().filter(|old| crate::quiet::credit(old) == Some((plugin.as_str(), id))).count() + 1 >= crate::io::IN_FLIGHT
            {
                if let Some(conn) = self.plugins.get(plugin).and_then(|p| p.instance.as_ref()).and_then(|i| i.store.data().conn(id)) {
                    conn.request_close();
                }
                let closed = Input::Socket { plugin: plugin.clone(), event: SocketEvent::Closed((id, Some(format!(
                    "game pause backlog reached {} messages; reconnect after resume", crate::io::IN_FLIGHT
                )))) };
                self.deferred.push(input);
                self.deferred.push(closed);
                return;
            }
        }
        let key = crate::quiet::key(&input);
        if key.is_some() && let Some(index) = self.deferred.iter().position(|old| crate::quiet::key(old) == key) {
            self.deferred.remove(index);
        }
        self.deferred.push(input);
    }

    /// Starts the plugin's native modules (if it declares any and may run native code).
    fn activate_native(&mut self, plugin: &str) {
        let Some(entry) = self.plugins.get(plugin) else { return };
        let manifest = &entry.manifest;
        if manifest.native.is_empty() || !manifest.permissions.iter().any(|p| p == "native-code") {
            return;
        }
        if self.native.is_none() {
            match crate::native::Lane::start(self.tx.clone()) {
                Ok(lane) => self.native = Some(lane),
                Err(e) => return log::warn!("no native lane: {e}"),
            }
        }
        let job = crate::native::Job::Activate { plugin: plugin.into(), folder: entry.dir.clone(), native: manifest.native.clone(), permissions: manifest.permissions.clone() };
        self.native.as_ref().expect("started above").send(job);
    }

    fn deactivate_native(&self, plugin: &str) {
        if let Some(lane) = &self.native
            && self.plugins.get(plugin).is_some_and(|p| !p.manifest.native.is_empty())
        {
            lane.send(crate::native::Job::Deactivate(plugin.into()));
        }
    }

    /// Loads `plugin` if it isn't: `Some(true)` freshly loaded (its faces were re-opened),
    /// `Some(false)` already running, `None` it can't run now (stopped or throttled).
    pub fn ensure_loaded(&mut self, plugin: &str, now: Instant) -> Option<bool> {
        let entry = self.plugins.get_mut(plugin)?;
        if entry.instance.is_some() {
            return Some(false);
        }
        if entry.stopped.is_some() || entry.retry_at.is_some_and(|at| now < at) {
            return None;
        }
        let state_path = self.rt.data_dir(plugin).join("state.bin");
        let state = std::fs::read(&state_path).ok();
        let settings = entry.faces.values().next().map_or("{}", |face| face.settings.as_str());
        let loaded = self.rt.component(&entry.manifest, &entry.dir).and_then(|(component, _)| self.rt.instantiate_with_settings(&entry.manifest, &component, state, settings));
        let mut instance = match loaded {
            Ok(instance) => instance,
            Err(e) => {
                log::warn!("plugin {plugin} failed to load: {e:#}");
                entry.stopped = Some(format!("{e:#}"));
                self.status(plugin, Status::Stopped(format!("{e:#}")));
                return None;
            }
        };
        log::info!("plugin {plugin} loaded");
        let effects = instance.take_effects();
        entry.instance = Some(instance);
        entry.retry_at = None;
        let opens: Vec<Event> = entry
            .faces
            .iter()
            .map(|(instance, p)| Event::Open(FaceOpen { instance: instance.clone(), face: p.face.clone(), size: size(p.size), settings: p.settings.clone() }))
            .collect();
        self.status(plugin, Status::Live);
        self.activate_native(plugin);
        self.apply(plugin, effects, now);
        for open in opens {
            self.deliver(plugin, open, now);
        }
        Some(true)
    }

    /// Delivers an event to a loaded plugin and applies what it asked for; a trap is a strike,
    /// and finishing over the soft budget an [`overrun`](Self::overrun).
    pub fn deliver(&mut self, plugin: &str, event: Event, now: Instant) {
        let input = matches!(event, Event::Action(_) | Event::Command(_));
        let Some(instance) = self.plugins.get_mut(plugin).and_then(|p| p.instance.as_mut()) else { return };
        match instance.event(&event) {
            Ok(effects) => {
                let spent = instance.last;
                self.apply(plugin, effects, now);
                let budget = if input { crate::runtime::INPUT_BUDGET } else { crate::runtime::EVENT_BUDGET };
                if spent > budget {
                    self.overrun(plugin, spent, budget, now);
                }
            }
            Err(trap) => self.strike(plugin, &format!("{trap:#}"), now),
        }
    }

    /// An event that finished but took longer than its soft budget: warn on the first in the
    /// window, throttle when it keeps happening, stop (with the reason, for Studio) only a plugin
    /// that is slow all the time.
    pub(crate) fn overrun(&mut self, plugin: &str, spent: Duration, budget: Duration, now: Instant) {
        let Some(entry) = self.plugins.get_mut(plugin) else { return };
        entry.overruns.retain(|t| now.duration_since(*t) < OVERRUN_WINDOW);
        entry.overruns.push(now);
        let (count, ms) = (entry.overruns.len(), spent.as_millis());
        if count >= RUNAWAY_AFTER {
            let reason = format!("kept using too much CPU ({count} slow events in a minute)");
            log::warn!("plugin {plugin} stopped: {reason}");
            self.unload(plugin);
            let entry = self.plugins.get_mut(plugin).expect("unloaded, not removed");
            entry.stopped = Some(reason.clone());
            entry.throttled = None;
            self.status(plugin, Status::Stopped(reason));
        } else if count >= THROTTLE_AFTER {
            if entry.throttled.is_none_or(|until| until <= now) {
                log::warn!("plugin {plugin}: {count} slow events in a minute (this one {ms} ms, budget {} ms); throttling its timers and system events for {THROTTLE:?}", budget.as_millis());
            }
            entry.throttled = Some(now + THROTTLE);
        } else if count == 1 {
            log::warn!("plugin {plugin}: an event took {ms} ms (budget {} ms)", budget.as_millis());
        }
    }

    /// Whether `plugin` is throttled at `now` (see [`overrun`](Self::overrun)).
    fn throttled(&self, plugin: &str, now: Instant) -> Option<Instant> {
        self.plugins.get(plugin)?.throttled.filter(|until| *until > now)
    }

    fn strike(&mut self, plugin: &str, why: &str, now: Instant) {
        let entry = self.plugins.get_mut(plugin).expect("delivering to it");
        entry.instance = None; // a trapped instance can't be re-entered
        glaze_telemetry::report(glaze_telemetry::Event::PluginTrapped { plugin: glaze_telemetry::Plugin::from_id(plugin) });
        entry.strikes.retain(|t| now.duration_since(*t) < STRIKE_WINDOW);
        entry.strikes.push(now);
        let reason = if why.contains("interrupt") { "used too much CPU (one event ran over 1 s)".to_owned() } else { why.lines().next().unwrap_or(why).to_owned() };
        self.timers.retain(|_, (p, ..)| p != plugin);
        if entry.strikes.len() >= STRIKES {
            log::warn!("plugin {plugin} stopped after {STRIKES} traps: {why}");
            entry.stopped = Some(reason.clone());
            self.deactivate_native(plugin);
            self.status(plugin, Status::Stopped(reason));
        } else {
            let delay = Duration::from_secs(1 << (entry.strikes.len() - 1));
            log::warn!("plugin {plugin} trapped ({why}); restarting in {delay:?}");
            entry.retry_at = Some(now + delay);
            self.status(plugin, Status::Restarting(reason));
        }
    }

    fn apply(&mut self, plugin: &str, effects: Vec<Effect>, now: Instant) {
        for effect in effects {
            match effect {
                Effect::View(instance, face) => {
                    let Some(entry) = self.plugins.get_mut(plugin) else { return };
                    if !entry.faces.contains_key(&instance) {
                        continue; // not one of its placed faces
                    }
                    let changed = match entry.last.get(&instance) {
                        Some(old) if old.footer == face.footer && old.refresh == face.refresh => diff(&old.body, &face.body).len(),
                        _ => 1,
                    };
                    if changed == 0 {
                        continue;
                    }
                    let bytes = serde_json::to_vec(&face).expect("views serialize");
                    entry.last.insert(instance.clone(), face);
                    self.send(HelperMsg::View { instance, face: bytes, changed: changed as u32 });
                }
                Effect::Clear(instance) => {
                    if let Some(entry) = self.plugins.get_mut(plugin) {
                        entry.last.remove(&instance);
                    }
                }
                Effect::Style(surface, patch) => self.send(HelperMsg::Style { plugin: plugin.into(), surface, patch }),
                Effect::After(id, ms) => self.schedule(plugin, id, Duration::from_millis(ms.into()), None, now),
                Effect::Every(id, ms) => {
                    let period = Duration::from_millis(ms.into());
                    self.schedule(plugin, id, period, Some(period), now);
                }
                Effect::Cancel(id) => self.timers.retain(|_, (p, t, _)| !(p == plugin && *t == id)),
                Effect::Native { id, module, method, bytes } => match &self.native {
                    Some(lane) => lane.send(crate::native::Job::Call { plugin: plugin.into(), id, module, method, bytes }),
                    None => {
                        let _ = self.tx.send(Input::Native { plugin: plugin.into(), id, result: Err("the native host isn't running".into()) });
                    }
                },
                Effect::Socket { id, request } => {
                    if let Some(conn) = self.plugins.get(plugin).and_then(|p| p.instance.as_ref()).and_then(|i| i.store.data().conn(id)) {
                        crate::io::start_socket(conn, id, plugin.into(), request, self.tx.clone());
                    }
                }
                Effect::Pipe { id, name } => {
                    if let Some(conn) = self.plugins.get(plugin).and_then(|p| p.instance.as_ref()).and_then(|i| i.store.data().conn(id)) {
                        crate::io::start_pipe(conn, id, plugin.into(), name, self.tx.clone());
                    }
                }
                Effect::PipeHttp { id, name, method, url, headers, body } => {
                    let (tx, plugin) = (self.tx.clone(), plugin.to_owned());
                    let spawned = std::thread::Builder::new().name("pipe http".into()).stack_size(256 << 10).spawn(move || {
                        let result = crate::io::pipe_http(&name, method, &url, &headers, body.as_deref());
                        let _ = tx.send(Input::PipeHttp { plugin, id, result });
                    });
                    if let Err(e) = spawned {
                        log::warn!("no pipe http thread: {e}");
                    }
                }
                Effect::Notify { title, body, plugin_name, action } => {
                    let (tx, plugin) = (self.tx.clone(), plugin.to_owned());
                    let clicked = action.map(|action| move || { let _ = tx.send(Input::Toast { plugin: plugin.clone(), action: action.clone() }); });
                    let spawned = std::thread::Builder::new().name("toast".into()).stack_size(256 << 10).spawn(move || {
                        if let Err(e) = crate::caps::notify(&plugin_name, &title, &body, clicked) {
                            log::warn!("plugin {plugin_name}: toast failed: {e}");
                        }
                    });
                    if let Err(e) = spawned {
                        log::warn!("no toast thread: {e}");
                    }
                }
                Effect::Launch(target) => {
                    // The shell opens it: it got the click, so the app it starts may come forward,
                    // and it starts it in the user's context. Opened from this hidden helper, T3
                    // Code's second instance never handed the thread link to the running one.
                    log::debug!("plugin {plugin}: launch {target} -> shell");
                    self.send(HelperMsg::Launched { plugin: plugin.into(), target });
                }
                Effect::Process { id, exe, args, timeout_ms } => {
                    let (tx, plugin) = (self.tx.clone(), plugin.to_owned());
                    let spawned = std::thread::Builder::new().name("process".into()).stack_size(256 << 10).spawn(move || {
                        let result = crate::caps::run_process(&exe, &args, Duration::from_millis(timeout_ms.into())).map(|ran| crate::io::PipeReply {
                            status: u16::try_from(ran.code).unwrap_or(u16::MAX),
                            headers: vec![("exit-code".into(), ran.code.to_string()), ("stderr".into(), String::from_utf8_lossy(&ran.stderr).into_owned())],
                            body: ran.stdout,
                        });
                        // Same delivery as an HTTP reply over a pipe: `event::http` with the id.
                        let _ = tx.send(Input::PipeHttp { plugin, id, result });
                    });
                    if let Err(e) = spawned {
                        log::warn!("no process thread: {e}");
                    }
                }
                Effect::Fetch { id, method, url, headers, body, timeout_ms } => {
                    let (tx, plugin) = (self.tx.clone(), plugin.to_owned());
                    let spawned = std::thread::Builder::new().name("fetch".into()).stack_size(256 << 10).spawn(move || {
                        let result = crate::caps::fetch(method, &url, &headers, body.as_deref(), timeout_ms);
                        let _ = tx.send(Input::Http { plugin, id, result });
                    });
                    if let Err(e) = spawned {
                        log::warn!("no fetch thread: {e}");
                    }
                }
            }
        }
    }

    /// Replaces the plugin's timer `id`; the deadline is rounded up to the shared grid.
    fn schedule(&mut self, plugin: &str, id: String, after: Duration, period: Option<Duration>, now: Instant) {
        self.timers.retain(|_, (p, t, _)| !(p == plugin && *t == id));
        let grid = TIMER_GRID.as_nanos();
        let since = (now + after).duration_since(self.epoch).as_nanos();
        let due = self.epoch + Duration::from_nanos((since.div_ceil(grid) * grid) as u64);
        self.seq += 1;
        self.timers.insert((due, self.seq), (plugin.into(), id, period));
    }

    /// Saves and drops a plugin's instance (its faces stay placed).
    pub fn unload(&mut self, plugin: &str) {
        let Some(entry) = self.plugins.get_mut(plugin) else { return };
        let Some(mut instance) = entry.instance.take() else { return };
        entry.idle_since = None;
        match instance.save() {
            Ok(state) => {
                let dir = self.rt.data_dir(plugin);
                if let Err(e) = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(dir.join("state.bin"), state)) {
                    log::warn!("plugin {plugin}: saving state: {e}");
                }
            }
            Err(e) => log::warn!("plugin {plugin}: save trapped ({e:#}); its last saved state stays"),
        }
        self.timers.retain(|_, (p, ..)| p != plugin);
        self.deactivate_native(plugin);
        log::info!("plugin {plugin} unloaded");
        self.status(plugin, Status::Unloaded);
    }

    /// Fires due timers, retries throttled plugins and unloads idle ones.
    pub fn tick(&mut self, now: Instant) {
        if self.game { return; }
        if self.moves_due.is_some_and(|due| due <= now) {
            self.moves_due = None;
            for (_, event) in std::mem::take(&mut self.moves) {
                self.broadcast(event, now);
            }
        }
        while let Some((&key, _)) = self.timers.first_key_value().filter(|((due, _), _)| *due <= now) {
            let (plugin, id, period) = self.timers.remove(&key).expect("first key");
            if let Some(until) = self.throttled(&plugin, now) {
                self.schedule(&plugin, id, until - now, period, now); // fires once the throttle ends
                continue;
            }
            if let Some(period) = period {
                self.schedule(&plugin, id.clone(), period, Some(period), now);
            }
            self.deliver(&plugin, Event::Timer(id), now);
        }
        let ids: Vec<String> = self.plugins.keys().cloned().collect();
        for id in ids {
            let entry = &self.plugins[&id];
            if entry.instance.is_none() && entry.retry_at.is_some_and(|at| now >= at) && !entry.faces.is_empty() && !self.held {
                self.ensure_loaded(&id, now);
                continue;
            }
            let visible = !entry.faces.is_empty() && !self.held;
            let entry = self.plugins.get_mut(&id).expect("listed");
            if entry.instance.is_none() || visible {
                entry.idle_since = None;
                continue;
            }
            if now >= *entry.idle_since.get_or_insert(now) + IDLE_UNLOAD {
                self.unload(&id);
            }
        }
        self.sync_notification_demand();
    }

    /// When the loop must wake next (`None`: only for input).
    pub fn deadline(&self) -> Option<Instant> {
        if self.game { return None; }
        let timer = self.timers.keys().next().map(|(due, _)| *due);
        let plugins = self.plugins.values().flat_map(|p| [p.retry_at.filter(|_| p.instance.is_none()), p.idle_since.filter(|_| p.instance.is_some()).map(|t| t + IDLE_UNLOAD)]);
        timer.into_iter().chain(self.moves_due).chain(plugins.flatten()).min()
    }

    #[cfg(test)]
    pub fn loaded(&self) -> usize {
        self.plugins.values().filter(|p| p.instance.is_some()).count()
    }

    pub fn memory(&self, plugin: &str) -> Option<usize> {
        self.plugins.get(plugin)?.instance.as_ref().map(Instance::memory)
    }
}

/// The loop's next wait, given the host's deadline.
pub fn wait(deadline: Option<Instant>, now: Instant) -> Option<Duration> {
    deadline.map(|d| d.saturating_duration_since(now))
}

/// Opens every installed WASM plugin's folders (bundled, then user) for `--compile`.
pub fn plugin_dirs(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = roots.iter().flat_map(|root| {
        if root.join("plugin.json").is_file() { vec![root.clone()] }
        else { std::fs::read_dir(root).ok().into_iter().flatten().flatten().map(|entry| entry.path()).filter(|path| path.join("plugin.json").is_file()).collect() }
    }).collect();
    dirs.sort();
    dirs
}

pub fn compile_all(rt: &Runtime, roots: &[PathBuf]) -> Result<()> {
    let mut errors = Vec::new();
    for dir in plugin_dirs(roots) {
        let text = std::fs::read_to_string(dir.join("plugin.json")).unwrap_or_default();
        if !text.contains("\"component\"") {
            continue;
        }
        match Manifest::load(&dir).and_then(|m| rt.component(&m, &dir).and_then(|(component, warm)| { rt.validate_component(&component)?; Ok((m, warm)) })) {
            Ok((m, warm)) => println!("{}: {}", m.id, if warm { "cached" } else { "compiled" }),
            Err(e) => { errors.push(format!("{}: refused: {e:#}", dir.display())); }
        }
    }
    anyhow::ensure!(errors.is_empty(), "{}", errors.join("\n"));
    Ok(())
}

#[cfg(test)]
mod pause_tests {
    use super::*;
    use crate::runtime::glaze::plugin::websocket::{Host as SocketHost, Message};

    #[test]
    fn game_pause_preserves_socket_replies_and_closes_a_full_backlog() {
        let source = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../plugins/hello");
        let root = std::env::temp_dir().join(format!("glaze-socket-pause-{}", std::process::id()));
        let dir = root.join("hello");
        std::fs::create_dir_all(&dir).unwrap();
        let manifest = std::fs::read_to_string(source.join("plugin.json")).unwrap()
            .replace("network:https://api.open-meteo.com", "network:ws://localhost:12345");
        std::fs::write(dir.join("plugin.json"), manifest).unwrap();
        std::fs::copy(source.join("hello.wasm"), dir.join("hello.wasm")).unwrap();
        let rt = Runtime::new(root.join("cache"), root.join("data")).unwrap();
        let (tx, _rx) = std::sync::mpsc::channel();
        let mut host = Host::new(rt, Vec::new(), tx);
        let now = Instant::now();
        host.on_host(HostMsg::Open { plugin: "hello".into(), dir: dir.to_string_lossy().into_owned(), instance: "h1".into(), face: "main".into(), size: SizeClass::Medium, settings: "{}".into() }, now);
        // Allocate a real connection/credit owner, without starting a network worker.
        let instance = host.plugins.get_mut("hello").unwrap().instance.as_mut().unwrap();
        let id = instance.store.data_mut().connect("ws://localhost:12345".into()).unwrap();
        instance.take_effects();
        let before = instance.events;
        let message = |text: String| Input::Socket { plugin: "hello".into(), event: SocketEvent::Message((id, Message::Text(text))) };
        host.on_host(HostMsg::GameActivity(true), now);
        for reply in ["reply-1", "reply-2"] {
            host.on_input(message(reply.into()), now);
        }
        let replies: Vec<_> = host.deferred.iter().filter_map(|input| match input {
            Input::Socket { event: SocketEvent::Message((_, Message::Text(text))), .. } => Some(text.as_str()),
            _ => None,
        }).collect();
        assert_eq!(replies, ["reply-1", "reply-2"], "distinct replies on one socket must survive in arrival order");
        assert_eq!(host.plugins["hello"].instance.as_ref().unwrap().events, before);
        host.on_host(HostMsg::GameActivity(false), now);
        assert_eq!(host.plugins["hello"].instance.as_ref().unwrap().events, before + 2);

        host.on_host(HostMsg::GameActivity(true), now);
        for n in 0..crate::io::IN_FLIGHT {
            host.on_input(message(n.to_string()), now);
        }
        let conn = host.plugins["hello"].instance.as_ref().unwrap().store.data().conn(id).unwrap();
        assert!(conn.send(Message::Text("write".into())).is_err(), "a full paused backlog must close the transport");
        // Late transport completion cannot replace the informative synthetic close reason.
        host.on_input(Input::Socket { plugin: "hello".into(), event: SocketEvent::Closed((id, None)) }, now);
        host.on_input(message("late".into()), now);
        assert_eq!(host.deferred.len(), crate::io::IN_FLIGHT + 1);
        assert!(matches!(host.deferred.last(), Some(Input::Socket { event: SocketEvent::Closed((_, Some(reason))), .. }) if reason.contains("game pause") && reason.contains("64")));
        host.on_host(HostMsg::GameActivity(false), now);
        let instance = host.plugins["hello"].instance.as_ref().unwrap();
        assert_eq!(instance.events, before + 2 + crate::io::IN_FLIGHT as u64 + 1, "retained replies precede the close event on resume");
        assert!(instance.store.data().conn(id).is_none());
        drop(host);
        std::fs::remove_dir_all(root).unwrap();
    }
}
