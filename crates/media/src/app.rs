//! Glaze Media state machine, commands, keyboard shortcuts, and deterministic `--fixture` mode.
use crate::{
    engine::{AudioTrack, Engine, EngineEvent},
    meta::{self, MediaMeta},
    probe::{self, FileProbe, Kind},
    queue::{self, Queue, RemoveOutcome, Track},
    smtc::{Smtc, SmtcCommand},
    store::{RecentEntry, Store},
    subtitles::{self, SubtitleTrack},
};
use anyhow::Result;
use glaze_app::{
    Handle, Model, Underlay, Window, files,
    glaze_ui::{
        Image, dialog,
        el::{El, Handled, KeyCode, Tx},
        icons::Icon,
    },
};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use windows::Win32::Foundation::HWND;

pub const SPEEDS: &[f64] = &[0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0];
pub const QUEUE_ROW_H: f32 = 54.0;

const F11: KeyCode = KeyCode(0x7A);
const OEM_COMMA: KeyCode = KeyCode(0xBC);
const OEM_PERIOD: KeyCode = KeyCode(0xBE);
const OEM_LBRACKET: KeyCode = KeyCode(0xDB);
const OEM_RBRACKET: KeyCode = KeyCode(0xDD);
const OEM_BACKSLASH: KeyCode = KeyCode(0xDC);

/// Which popup menu or context menu is currently open.
#[derive(Debug, Clone)]
pub enum OpenMenu {
    Speed,
    Subtitles,
    AudioTracks,
    StageContext(f32, f32),
    QueueItem(usize, f32, f32),
    RecentItem(usize, f32, f32),
}

/// Active drag-reorder state for the queue list.
#[derive(Debug, Clone, Copy)]
pub struct QueueDrag {
    pub from: usize,
    pub over: usize,
    pub start_y: f32,
    pub active: bool,
}

/// Playback failure banner for the current item.
#[derive(Debug, Clone)]
pub struct PlaybackError {
    pub title: String,
    pub detail: String,
}

/// Brief toast notification.
#[derive(Debug, Clone)]
pub struct ToastNote {
    pub id: u64,
    pub icon: Icon,
    pub text: String,
}

/// Asynchronous messages back from workers, dialogs, Media Foundation, and SMTC.
pub enum Message {
    Engine(u64, EngineEvent),
    Smtc(SmtcCommand),
    MetaLoaded { path: PathBuf, meta: Box<MediaMeta> },
    SiblingsFound { for_path: PathBuf, tracks: Vec<Track> },
    SubtitlesFound { for_path: PathBuf, tracks: Vec<SubtitleTrack> },
    SubtitleLoaded(SubtitleTrack),
    PickedFiles { paths: Vec<PathBuf>, append: bool },
    ProbeFailed { path: PathBuf, code: u16, hresult: i32, probe: FileProbe },
    Toast(Icon, String),
}

pub struct Media {
    pub window: Window,
    handle: Handle<Message>,
    engine: Option<Engine>,
    smtc: Option<Smtc>,
    hwnd: Option<HWND>,
    underlay: Option<Underlay>,
    engine_gen: u64,

    pub queue: Queue,
    pub store: Store,
    pub fixture_mode: bool,
    /// Optional synthesized still video frame used in `--fixture` headless renders.
    pub fixture_frame: Option<Arc<Image>>,

    pub playing: bool,
    pub ended: bool,
    pub loaded: bool,
    pub has_video: bool,
    pub position: f64,
    pub duration: f64,
    pub volume: f32,
    pub muted: bool,
    pub speed: f64,
    pub show_remaining: bool,

    pub audio_tracks: Vec<AudioTrack>,
    pub subtitles: Vec<SubtitleTrack>,
    pub active_subtitle: Option<usize>,

    pub show_queue: bool,
    pub pip: bool,
    saved_bounds: Option<((i32, i32, i32, i32), bool)>,

    pub hud_awake: bool,
    pub hud_hovered: bool,
    pub hud_focused: bool,
    pub hud_gen: u64,
    pub seek_hover: Option<(f64, f32)>,
    pub seeking: bool,
    pub queue_drag: Option<QueueDrag>,

    pub error: Option<PlaybackError>,
    pub menu: Option<OpenMenu>,
    pub notes: Vec<ToastNote>,
    next_note: u64,
    /// Pending resume seek position for a >10 min video once `LoadedMetadata` arrives.
    pending_seek: Option<f64>,
    visible: bool,
}

impl Media {
    pub fn new(args: &[String], handle: Handle<Message>) -> Result<Self> {
        let mut fixture: Option<String> = None;
        let mut files = Vec::new();
        let mut iter = args.iter();
        while let Some(arg) = iter.next() {
            if arg == "--fixture" {
                fixture = Some(iter.next().cloned().unwrap_or_else(|| "video".into()));
            } else if let Some(rest) = arg.strip_prefix("--fixture=") {
                fixture = Some(rest.to_owned());
            } else if !arg.starts_with("--") {
                files.push(PathBuf::from(arg));
            }
        }

        let fixture_mode = fixture.is_some();
        let store = if fixture_mode {
            Store::default()
        } else {
            Store::load()
        };
        let volume = store.volume;
        let muted = store.muted;

        let mut app = Self {
            window: Window::default(),
            handle,
            engine: None,
            smtc: None,
            hwnd: None,
            underlay: None,
            engine_gen: 0,
            queue: Queue::new(),
            store,
            fixture_mode,
            fixture_frame: None,
            playing: false,
            ended: false,
            loaded: false,
            has_video: false,
            position: 0.0,
            duration: 0.0,
            volume,
            muted,
            speed: 1.0,
            show_remaining: true,
            audio_tracks: Vec::new(),
            subtitles: Vec::new(),
            active_subtitle: None,
            show_queue: false,
            pip: false,
            saved_bounds: None,
            hud_awake: true,
            hud_hovered: false,
            hud_focused: false,
            hud_gen: 0,
            seek_hover: None,
            seeking: false,
            queue_drag: None,
            error: None,
            menu: None,
            notes: Vec::new(),
            next_note: 0,
            pending_seek: None,
            visible: true,
        };

        if let Some(kind) = fixture {
            app.apply_fixture(&kind);
        } else if !files.is_empty() {
            let resolved: Vec<PathBuf> = files
                .into_iter()
                .map(|p| std::path::absolute(&p).unwrap_or(p))
                .collect();
            app.open_paths(resolved, false);
        }

        Ok(app)
    }

    // ---- Mode helpers ---------------------------------------------------------------------

    /// Whether the player currently shows the video stage (edge-to-edge on black).
    pub fn is_video_view(&self) -> bool {
        if self.queue.is_empty() || self.error.is_some() {
            return false;
        }
        self.has_video || self.queue.current_track().is_some_and(|t| t.kind == Kind::Video)
    }

    /// Whether the live native video underlay hole should be punched in the view.
    pub fn uses_live_underlay(&self) -> bool {
        self.is_video_view() && !self.window.is_headless() && !self.fixture_mode
    }

    /// Whether video controls and title band should be visible right now.
    pub fn hud_visible(&self) -> bool {
        !self.is_video_view()
            || self.hud_awake
            || !self.playing
            || self.ended
            || self.hud_hovered
            || self.hud_focused
            || self.menu.is_some()
            || self.seeking
            || self.error.is_some()
    }

    /// Whether the 2.5 s HUD auto-hide timer should be active.
    pub fn should_auto_hide_hud(&self) -> bool {
        self.is_video_view()
            && self.playing
            && !self.ended
            && self.hud_awake
            && !self.hud_hovered
            && !self.hud_focused
            && self.menu.is_none()
            && !self.seeking
            && self.error.is_none()
            && !self.fixture_mode
    }

    /// Active subtitle text at the current playback position, if any.
    pub fn active_subtitle_text(&self) -> Option<&str> {
        let idx = self.active_subtitle?;
        let track = self.subtitles.get(idx)?;
        subtitles::cue_at(&track.cues, self.position)
    }

    pub fn wake_hud(&mut self) {
        self.hud_awake = true;
        self.hud_gen = self.hud_gen.wrapping_add(1);
        self.sync_time_gate();
    }

    pub fn hide_hud(&mut self) {
        if self.playing && !self.hud_hovered && !self.hud_focused && self.menu.is_none() && !self.seeking {
            self.hud_awake = false;
            self.seek_hover = None;
            self.sync_time_gate();
        }
    }

    /// Updates Media Foundation's lock-free wake gate so hidden-HUD video never wakes the UI
    /// thread on `TIMEUPDATE` except when crossing a subtitle cue boundary.
    pub fn sync_time_gate(&self) {
        let Some(engine) = &self.engine else {
            return;
        };
        let ui_shows_time = self.visible && (!self.is_video_view() || self.hud_visible());
        engine.gate.ui_visible.store(ui_shows_time, Ordering::Relaxed);
        let next_sub_ms = self
            .active_subtitle
            .and_then(|i| self.subtitles.get(i))
            .and_then(|t| subtitles::next_boundary(&t.cues, self.position))
            .map(|secs| (secs * 1000.0).floor() as i64)
            .unwrap_or(i64::MAX);
        engine
            .gate
            .next_subtitle_ms
            .store(next_sub_ms, Ordering::Relaxed);
    }

    // ---- Opening & queue operations -------------------------------------------------------

    /// Opens files or folders. When `append` is true and a queue already exists, adds to the end.
    pub fn open_paths(&mut self, paths: Vec<PathBuf>, append: bool) {
        let tracks = queue::expand_paths(&paths);
        if tracks.is_empty() {
            self.toast(Icon::Warning, "No supported audio or video files found.");
            return;
        }
        if append && !self.queue.is_empty() {
            let added = tracks.len();
            self.queue.append(tracks);
            self.sync_smtc_track();
            self.toast(
                Icon::Check,
                if added == 1 {
                    "Added 1 item to the queue".into()
                } else {
                    format!("Added {added} items to the queue")
                },
            );
            return;
        }

        let single_file = (tracks.len() == 1 && paths.len() == 1 && !paths[0].is_dir())
            .then(|| tracks[0].path.clone());
        self.save_current_position();
        self.queue.replace(tracks, 0);
        self.start_current();

        if let Some(file) = single_file
            && !self.fixture_mode
        {
            self.handle.spawn("glaze-media-siblings", move |handle| {
                let siblings = queue::scan_siblings(&file);
                if siblings.len() > 1 {
                    handle.send(Message::SiblingsFound {
                        for_path: file,
                        tracks: siblings,
                    });
                }
            });
        }
    }

    pub fn open_recent(&mut self, index: usize) {
        let Some(path) = self.store.recent.get(index).map(|r| r.path.clone()) else {
            return;
        };
        if self.fixture_mode {
            let is_video = self.store.recent[index].is_video;
            self.apply_fixture(if is_video { "video" } else { "music" });
            return;
        }
        self.open_paths(vec![path], false);
    }

    pub fn pick_files(&mut self, append: bool) {
        let handle = self.handle.clone();
        let start = self
            .queue
            .current_track()
            .and_then(|t| t.path.parent().map(Path::to_owned));
        self.window.modal(move |_| {
            let picked = dialog::pick_files("Open media", start.as_deref(), true);
            if !picked.is_empty() {
                handle.send(Message::PickedFiles { paths: picked, append });
            }
        });
    }

    pub fn pick_subtitle(&mut self) {
        let handle = self.handle.clone();
        let start = self
            .queue
            .current_track()
            .and_then(|t| t.path.parent().map(Path::to_owned));
        self.window.modal(move |_| {
            if let Some(path) = dialog::pick_files("Open subtitles (.srt)", start.as_deref(), false)
                .into_iter()
                .next()
            {
                let label = path
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "Subtitles".into());
                match subtitles::load_file(&path, label) {
                    Ok(track) => handle.send(Message::SubtitleLoaded(track)),
                    Err(err) => handle.send(Message::Toast(
                        Icon::Warning,
                        format!("Couldn't read subtitles: {err}"),
                    )),
                }
            }
        });
    }

    pub fn play_index(&mut self, index: usize) {
        if index >= self.queue.len() {
            return;
        }
        self.save_current_position();
        self.queue.current = index;
        self.start_current();
    }

    pub fn next_track(&mut self, manual: bool) {
        if let Some(next) = self.queue.next_index(manual) {
            if next == self.queue.current {
                self.seek(0.0);
                self.play();
            } else {
                self.play_index(next);
            }
        }
    }

    pub fn prev_track(&mut self) {
        // Past 3 seconds, Previous restarts the current item (familiar player convention).
        if self.position > 3.0 {
            self.seek(0.0);
            return;
        }
        if let Some(prev) = self.queue.prev_index() {
            self.play_index(prev);
        } else {
            self.seek(0.0);
        }
    }

    pub fn move_queue_item(&mut self, from: usize, to: usize) {
        if self.queue.move_item(from, to) {
            self.sync_smtc_track();
        }
    }

    pub fn remove_queue_item(&mut self, index: usize) {
        match self.queue.remove(index) {
            RemoveOutcome::KeepPlaying => {
                self.sync_smtc_track();
            }
            RemoveOutcome::SwitchTo(_) => {
                self.start_current();
            }
            RemoveOutcome::Empty => {
                self.stop_to_start();
            }
        }
    }

    pub fn clear_queue_others(&mut self) {
        if let Some(active) = self.queue.current_track().cloned() {
            self.queue.replace(vec![active], 0);
            self.sync_smtc_track();
        }
    }

    pub fn stop_to_start(&mut self) {
        self.save_current_position();
        if let Some(engine) = &mut self.engine {
            engine.stop();
        }
        if self.pip {
            self.toggle_pip();
        }
        if self.window.is_fullscreen() {
            self.window.toggle_fullscreen();
        }
        self.queue.replace(Vec::new(), 0);
        self.playing = false;
        self.ended = false;
        self.loaded = false;
        self.has_video = false;
        self.position = 0.0;
        self.duration = 0.0;
        self.error = None;
        self.audio_tracks.clear();
        self.subtitles.clear();
        self.active_subtitle = None;
        self.show_queue = false;
        self.menu = None;
        self.window.set_title("Media");
        if let Some(smtc) = &self.smtc {
            smtc.set_track(None, false, false);
        }
        self.sync_time_gate();
    }

    /// Starts loading and playing `self.queue.current_track()`.
    fn start_current(&mut self) {
        let Some(track) = self.queue.current_track().cloned() else {
            return;
        };
        self.error = None;
        self.loaded = false;
        self.ended = false;
        self.playing = false;
        self.position = 0.0;
        self.duration = track.duration.unwrap_or(0.0);
        self.has_video = track.kind == Kind::Video;
        self.audio_tracks.clear();
        self.subtitles.clear();
        self.active_subtitle = None;
        self.menu = None;
        self.wake_hud();
        self.window.set_title(format!("{} - Media", track.title));

        if self.fixture_mode {
            self.loaded = true;
            self.playing = true;
            self.duration = track.duration.unwrap_or(180.0);
            return;
        }

        // Check file existence immediately for a crisp, instant missing-file message.
        if !track.path.exists() {
            let probe = FileProbe {
                missing_file: true,
                ..FileProbe::default()
            };
            let (title, detail) = probe::explain_error(&track.path, 0, 0, &probe);
            self.error = Some(PlaybackError { title, detail });
            if let Some(engine) = &mut self.engine {
                engine.stop();
            }
            return;
        }

        // Remember resume position for videos over 10 minutes.
        self.pending_seek = if track.kind == Kind::Video {
            self.store.saved_position(&track.path)
        } else {
            None
        };

        // Record in recent files and save state.
        self.store.record_open(
            &track.path,
            track.title.clone(),
            track.artist.clone(),
            track.kind == Kind::Video,
            track.duration,
        );
        self.store.save();

        // Spawn read-only metadata + cover art load on a worker thread.
        let path_for_meta = track.path.clone();
        let kind = track.kind;
        self.handle.spawn("glaze-media-meta", move |handle| {
            let meta = meta::read(&path_for_meta, kind);
            handle.send(Message::MetaLoaded {
                path: path_for_meta,
                meta: Box::new(meta),
            });
        });

        // Discover sidecar `.srt` files beside video files.
        if track.kind == Kind::Video {
            let path_for_sub = track.path.clone();
            self.handle.spawn("glaze-media-subs", move |handle| {
                let tracks: Vec<SubtitleTrack> = subtitles::discover_beside(&path_for_sub)
                    .into_iter()
                    .filter_map(|(p, label)| subtitles::load_file(&p, label).ok())
                    .filter(|t| !t.cues.is_empty())
                    .collect();
                if !tracks.is_empty() {
                    handle.send(Message::SubtitlesFound {
                        for_path: path_for_sub,
                        tracks,
                    });
                }
            });
        }

        // Lazily initialize Media Foundation engine on first real playback.
        if self.engine.is_none() && !self.window.is_headless() {
            let handle = self.handle.clone();
            match Engine::new(true, move |epoch, ev| {
                handle.send(Message::Engine(epoch, ev));
            }) {
                Ok(mut eng) => {
                    eng.set_volume(f64::from(self.volume));
                    eng.set_muted(self.muted);
                    eng.set_rate(self.speed);
                    eng.set_underlay(self.underlay);
                    self.engine = Some(eng);
                }
                Err(err) => {
                    log::error!("initializing Media Foundation: {err:#}");
                    self.error = Some(PlaybackError {
                        title: "Couldn't start Windows media playback".into(),
                        detail: format!("{err:#}"),
                    });
                    return;
                }
            }
        }

        if let Some(engine) = &mut self.engine {
            engine.set_volume(f64::from(self.volume));
            engine.set_muted(self.muted);
            engine.set_rate(self.speed);
            match engine.open(&track.path, true) {
                Ok(epoch) => {
                    self.engine_gen = epoch;
                    self.playing = true;
                }
                Err(err) => {
                    log::warn!("opening {}: {err:#}", track.path.display());
                    let path = track.path.clone();
                    self.handle.spawn("glaze-media-probe", move |handle| {
                        let probe = probe::probe_file(&path);
                        handle.send(Message::ProbeFailed {
                            path,
                            code: 4,
                            hresult: 0,
                            probe,
                        });
                    });
                }
            }
        }

        self.sync_smtc_track();
        self.sync_time_gate();
    }

    // ---- Transport controls ---------------------------------------------------------------

    pub fn toggle_play(&mut self) {
        if self.queue.is_empty() {
            self.pick_files(false);
            return;
        }
        if self.error.is_some() {
            self.start_current();
            return;
        }
        if self.playing {
            self.pause();
        } else {
            if self.ended {
                self.seek(0.0);
                self.ended = false;
            }
            self.play();
        }
    }

    pub fn play(&mut self) {
        if self.queue.is_empty() || self.error.is_some() {
            return;
        }
        if let Some(engine) = &self.engine {
            let _ = engine.play();
        }
        self.playing = true;
        self.ended = false;
        self.wake_hud();
        self.sync_smtc_status();
    }

    pub fn pause(&mut self) {
        if let Some(engine) = &self.engine {
            let _ = engine.pause();
        }
        self.playing = false;
        self.save_current_position();
        self.wake_hud();
        self.sync_smtc_status();
    }

    pub fn seek(&mut self, seconds: f64) {
        let clamped = if self.duration > 0.0 {
            seconds.clamp(0.0, self.duration)
        } else {
            seconds.max(0.0)
        };
        self.position = clamped;
        self.ended = false;
        if let Some(engine) = &self.engine {
            let _ = engine.seek(clamped);
        }
        if let Some(smtc) = &self.smtc {
            smtc.set_timeline(self.position, self.duration);
        }
        self.sync_time_gate();
    }

    pub fn seek_by(&mut self, delta: f64) {
        let current = self
            .engine
            .as_ref()
            .map(|e| e.current_time())
            .unwrap_or(self.position);
        self.seek(current + delta);
        self.wake_hud();
    }

    pub fn jump_tenth(&mut self, digit: u8) {
        if self.duration > 0.0 {
            self.seek(self.duration * (f64::from(digit) / 10.0));
            self.wake_hud();
        }
    }

    pub fn frame_step(&mut self, forward: bool) {
        if !self.is_video_view() {
            return;
        }
        self.playing = false;
        if let Some(engine) = &self.engine {
            engine.frame_step(forward);
            self.position = engine.current_time();
        } else {
            let step = if forward { 1.0 / 30.0 } else { -1.0 / 30.0 };
            self.position = (self.position + step).clamp(0.0, self.duration.max(0.0));
        }
        self.wake_hud();
        self.sync_smtc_status();
    }

    pub fn set_volume(&mut self, vol: f32) {
        self.volume = vol.clamp(0.0, 1.0);
        if self.volume > 0.0 && self.muted {
            self.muted = false;
        }
        if let Some(engine) = &self.engine {
            engine.set_volume(f64::from(self.volume));
            engine.set_muted(self.muted);
        }
        if !self.fixture_mode {
            self.store.volume = self.volume;
            self.store.muted = self.muted;
        }
    }

    pub fn step_volume(&mut self, delta: f32) {
        let next = if self.muted && delta > 0.0 {
            delta
        } else {
            self.volume + delta
        };
        self.set_volume(next);
        self.wake_hud();
    }

    pub fn toggle_mute(&mut self) {
        self.muted = !self.muted;
        if !self.muted && self.volume <= 0.01 {
            self.volume = 0.5;
        }
        if let Some(engine) = &self.engine {
            engine.set_volume(f64::from(self.volume));
            engine.set_muted(self.muted);
        }
        if !self.fixture_mode {
            self.store.volume = self.volume;
            self.store.muted = self.muted;
        }
        self.wake_hud();
    }

    pub fn set_speed(&mut self, speed: f64) {
        self.speed = speed.clamp(0.25, 2.0);
        if let Some(engine) = &self.engine {
            engine.set_rate(self.speed);
        }
        self.wake_hud();
    }

    pub fn step_speed(&mut self, delta: isize) {
        let idx = SPEEDS
            .iter()
            .position(|&s| (s - self.speed).abs() < 0.05)
            .unwrap_or(3);
        let next = (idx as isize + delta).clamp(0, (SPEEDS.len() - 1) as isize) as usize;
        self.set_speed(SPEEDS[next]);
        self.toast(Icon::Timer, format!("Speed {}", format_speed(self.speed)));
    }

    pub fn select_subtitle(&mut self, index: Option<usize>) {
        self.active_subtitle = index.filter(|&i| i < self.subtitles.len());
        self.sync_time_gate();
    }

    pub fn cycle_subtitles(&mut self) {
        if self.subtitles.is_empty() {
            self.toast(Icon::Info, "No subtitles found beside this video");
            return;
        }
        let next = match self.active_subtitle {
            None => Some(0),
            Some(i) if i + 1 < self.subtitles.len() => Some(i + 1),
            Some(_) => None,
        };
        self.select_subtitle(next);
        let label = next
            .and_then(|i| self.subtitles.get(i))
            .map(|t| format!("Subtitles: {}", t.label))
            .unwrap_or_else(|| "Subtitles: Off".into());
        self.toast(crate::icons::CAPTIONS, label);
    }

    pub fn select_audio_track(&mut self, stream_index: u32) {
        if let Some(engine) = &self.engine
            && let Err(err) = engine.select_audio_track(&self.audio_tracks, stream_index)
        {
            log::warn!("switching audio track: {err:#}");
            self.toast(Icon::Warning, "Couldn't switch audio track");
            return;
        }
        let mut chosen = String::new();
        for t in &mut self.audio_tracks {
            t.selected = t.stream_index == stream_index;
            if t.selected {
                chosen = t.label.clone();
            }
        }
        if !chosen.is_empty() {
            self.toast(crate::icons::AUDIO_TRACK, format!("Audio: {chosen}"));
        }
    }

    pub fn cycle_audio_track(&mut self) {
        if self.audio_tracks.len() < 2 {
            return;
        }
        let cur = self.audio_tracks.iter().position(|t| t.selected).unwrap_or(0);
        let next = (cur + 1) % self.audio_tracks.len();
        let stream = self.audio_tracks[next].stream_index;
        self.select_audio_track(stream);
    }

    pub fn toggle_queue(&mut self) {
        if self.pip {
            return;
        }
        self.show_queue = !self.show_queue;
        self.wake_hud();
    }

    pub fn toggle_fullscreen(&mut self) {
        if self.pip {
            self.toggle_pip();
        }
        self.window.toggle_fullscreen();
        self.wake_hud();
    }

    /// Toggles compact always-on-top Picture-in-Picture mode, saving and restoring window bounds.
    pub fn toggle_pip(&mut self) {
        if self.queue.is_empty() {
            return;
        }
        if self.pip {
            self.pip = false;
            self.window.set_topmost(false);
            if let Some((bounds, had_queue)) = self.saved_bounds.take() {
                self.show_queue = had_queue;
                self.window.place(bounds);
            }
            self.wake_hud();
            return;
        }
        if self.window.is_fullscreen() {
            self.window.toggle_fullscreen();
        }
        if let Some(placed) = self.window.placed() {
            self.saved_bounds = Some((placed, self.show_queue));
            let scale = self.window.scale().max(1.0);
            let aspect = self
                .queue
                .current_track()
                .and_then(|t| t.dimensions)
                .map(|(w, h)| (w as f32 / h.max(1) as f32).clamp(0.75, 2.2))
                .unwrap_or(16.0 / 9.0);
            let pip_w = (420.0 * scale).round() as i32;
            let pip_h = if self.is_video_view() {
                ((420.0 / aspect).clamp(204.0, 320.0) * scale).round() as i32
            } else {
                (220.0 * scale).round() as i32
            };
            let work = glaze_app::glaze_ui::screen_at(
                placed.0 + placed.2 / 2,
                placed.1 + placed.3 / 2,
            )
            .work;
            let margin = (20.0 * scale).round() as i32;
            let x = (work.2 - pip_w - margin).max(work.0);
            let y = (work.3 - pip_h - margin).max(work.1);
            self.window.place((x, y, pip_w, pip_h));
        }
        self.show_queue = false;
        self.menu = None;
        self.pip = true;
        self.window.set_topmost(true);
        self.wake_hud();
    }

    pub fn reveal(&mut self, path: PathBuf) {
        let handle = self.handle.clone();
        self.window.modal(move |_| {
            if let Err(why) = files::reveal(&path) {
                handle.send(Message::Toast(Icon::Warning, format!("{why:#}")));
            }
        });
    }

    pub fn toast(&mut self, icon: Icon, text: impl Into<String>) {
        self.next_note += 1;
        self.notes.push(ToastNote {
            id: self.next_note,
            icon,
            text: text.into(),
        });
        if self.notes.len() > 3 {
            self.notes.remove(0);
        }
    }

    pub fn dismiss_toast(&mut self, id: u64) {
        self.notes.retain(|n| n.id != id);
    }

    fn save_current_position(&mut self) {
        if self.fixture_mode {
            return;
        }
        let Some(track) = self.queue.current_track() else {
            return;
        };
        let pos = self
            .engine
            .as_ref()
            .map(|e| e.current_time())
            .unwrap_or(self.position);
        let dur = self.duration;
        self.store
            .remember_position(&track.path, self.has_video || track.kind == Kind::Video, pos, dur);
        self.store.volume = self.volume;
        self.store.muted = self.muted;
        self.store.save();
    }

    fn sync_smtc_track(&self) {
        if let Some(smtc) = &self.smtc {
            smtc.set_track(
                self.queue.current_track(),
                self.queue.has_prev(),
                self.queue.has_next(),
            );
            smtc.set_status(self.playing, self.loaded);
            if self.duration > 0.0 {
                smtc.set_timeline(self.position, self.duration);
            }
        }
    }

    fn sync_smtc_status(&self) {
        if let Some(smtc) = &self.smtc {
            smtc.set_status(self.playing, self.loaded);
            if self.duration > 0.0 {
                smtc.set_timeline(self.position, self.duration);
            }
        }
    }

    // ---- Deterministic headless fixtures --------------------------------------------------

    fn apply_fixture(&mut self, kind: &str) {
        let now_unix = SystemTime::UNIX_EPOCH + Duration::from_secs(1_766_300_000);
        let ts = now_unix
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        // Populate deterministic recent files for start/recent views.
        let sample_recent = || {
            vec![
                RecentEntry {
                    path: PathBuf::from(r"D:\Media\Films\Northern Horizon (4K HDR).mp4"),
                    title: "Northern Horizon (4K HDR)".into(),
                    artist: String::new(),
                    is_video: true,
                    duration: Some(3482.0),
                    opened_at: ts.saturating_sub(3_600),
                },
                RecentEntry {
                    path: PathBuf::from(r"D:\Media\Music\Solstice\03 Glass Lanterns.flac"),
                    title: "Glass Lanterns".into(),
                    artist: "Nadia Karimi".into(),
                    is_video: false,
                    duration: Some(264.0),
                    opened_at: ts.saturating_sub(86_400),
                },
                RecentEntry {
                    path: PathBuf::from(r"D:\Media\Talks\Building Calm Desktop Software with Minimal Complexity and Strong Alignment.mkv"),
                    title: "Building Calm Desktop Software with Minimal Complexity and Strong Alignment".into(),
                    artist: String::new(),
                    is_video: true,
                    duration: Some(2145.0),
                    opened_at: ts.saturating_sub(86_400 * 3),
                },
                RecentEntry {
                    path: PathBuf::from(r"D:\Media\Music\Field Notes\07 Rain on Cedar.m4a"),
                    title: "Rain on Cedar".into(),
                    artist: "Kieran Sato".into(),
                    is_video: false,
                    duration: Some(198.0),
                    opened_at: ts.saturating_sub(86_400 * 5),
                },
            ]
        };

        let sample_video_queue = || {
            vec![
                Track {
                    path: PathBuf::from(r"D:\Media\Films\01 Northern Horizon.mp4"),
                    kind: Kind::Video,
                    title: "Northern Horizon".into(),
                    artist: String::new(),
                    album: String::new(),
                    duration: Some(3482.0),
                    cover: None,
                    cover_bytes: None,
                    format_detail: None,
                    dimensions: Some((1920, 1080)),
                    rotation: 0,
                    hdr: false,
                },
                Track {
                    path: PathBuf::from(r"D:\Media\Films\02 Coastal Crossing (Director Cut Extended Edition).mkv"),
                    kind: Kind::Video,
                    title: "Coastal Crossing (Director Cut Extended Edition)".into(),
                    artist: String::new(),
                    album: String::new(),
                    duration: Some(2740.0),
                    cover: None,
                    cover_bytes: None,
                    format_detail: None,
                    dimensions: Some((1920, 1080)),
                    rotation: 0,
                    hdr: false,
                },
                Track {
                    path: PathBuf::from(r"D:\Media\Films\03 Winter Harbour.mp4"),
                    kind: Kind::Video,
                    title: "Winter Harbour".into(),
                    artist: String::new(),
                    album: String::new(),
                    duration: Some(1895.0),
                    cover: None,
                    cover_bytes: None,
                    format_detail: None,
                    dimensions: Some((1920, 1080)),
                    rotation: 0,
                    hdr: false,
                },
                Track {
                    path: PathBuf::from(r"D:\Media\Films\04 High Pass.mp4"),
                    kind: Kind::Video,
                    title: "High Pass".into(),
                    artist: String::new(),
                    album: String::new(),
                    duration: Some(1610.0),
                    cover: None,
                    cover_bytes: None,
                    format_detail: None,
                    dimensions: Some((1920, 1080)),
                    rotation: 0,
                    hdr: false,
                },
            ]
        };

        let sample_music_queue = |with_art: bool, long_title: bool| {
            let cover = with_art.then(|| Arc::new(synth_album_art(320)));
            vec![
                Track {
                    path: PathBuf::from(r"D:\Media\Music\Solstice\01 First Light.flac"),
                    kind: Kind::Audio,
                    title: "First Light".into(),
                    artist: "Nadia Karimi".into(),
                    album: "Solstice".into(),
                    duration: Some(212.0),
                    cover: cover.clone(),
                    cover_bytes: None,
                    format_detail: Some("FLAC · 48 kHz · Stereo".into()),
                    dimensions: None,
                    rotation: 0,
                    hdr: false,
                },
                Track {
                    path: PathBuf::from(r"D:\Media\Music\Solstice\02 Glass Lanterns.flac"),
                    kind: Kind::Audio,
                    title: if long_title {
                        "Glass Lanterns Over the Quiet Northern Harbour (Extended Acoustic Session)".into()
                    } else {
                        "Glass Lanterns".into()
                    },
                    artist: if long_title {
                        "Nadia Karimi & The Winter Chamber Ensemble".into()
                    } else {
                        "Nadia Karimi".into()
                    },
                    album: if long_title {
                        "Solstice: Complete Live Recordings at Cedar Hall".into()
                    } else {
                        "Solstice".into()
                    },
                    duration: Some(264.0),
                    cover: cover.clone(),
                    cover_bytes: None,
                    format_detail: Some("FLAC · 48 kHz · Stereo · 980 kbps".into()),
                    dimensions: None,
                    rotation: 0,
                    hdr: false,
                },
                Track {
                    path: PathBuf::from(r"D:\Media\Music\Solstice\03 Dusk on the Pier.flac"),
                    kind: Kind::Audio,
                    title: "Dusk on the Pier".into(),
                    artist: "Nadia Karimi".into(),
                    album: "Solstice".into(),
                    duration: Some(241.0),
                    cover,
                    cover_bytes: None,
                    format_detail: Some("FLAC · 48 kHz · Stereo".into()),
                    dimensions: None,
                    rotation: 0,
                    hdr: false,
                },
            ]
        };

        match kind {
            "empty" => {
                self.store.recent.clear();
            }
            "start" | "recent" => {
                self.store.recent = sample_recent();
                self.store.remember_position(
                    &self.store.recent[0].path.clone(),
                    true,
                    1142.0,
                    3482.0,
                );
                self.store.remember_position(
                    &self.store.recent[2].path.clone(),
                    true,
                    790.0,
                    2145.0,
                );
            }
            "video" | "video-clean" | "video-queue" | "video-pip" | "video-hover" => {
                self.queue.replace(sample_video_queue(), 0);
                self.fixture_frame = Some(Arc::new(synth_video_frame(640, 360)));
                self.loaded = true;
                self.has_video = true;
                self.playing = true;
                self.duration = 3482.0;
                self.position = 1142.0;
                self.volume = 0.72;
                self.audio_tracks = vec![
                    AudioTrack {
                        stream_index: 1,
                        label: "English (5.1)".into(),
                        selected: true,
                    },
                    AudioTrack {
                        stream_index: 2,
                        label: "Japanese".into(),
                        selected: false,
                    },
                ];
                self.subtitles = vec![
                    SubtitleTrack {
                        label: "English".into(),
                        cues: vec![subtitles::Cue {
                            start: 1138.0,
                            end: 1146.0,
                            text: "The ridge clears right before sunrise,\nand the whole valley opens below.".into(),
                        }],
                    },
                    SubtitleTrack {
                        label: "Arabic".into(),
                        cues: vec![subtitles::Cue {
                            start: 1138.0,
                            end: 1146.0,
                            text: "تصفو القمة قبل شروق الشمس مباشرة.".into(),
                        }],
                    },
                ];
                self.active_subtitle = Some(0);
                if kind == "video-clean" {
                    self.hud_awake = false;
                } else if kind == "video-queue" {
                    self.show_queue = true;
                } else if kind == "video-pip" {
                    self.pip = true;
                } else if kind == "video-hover" {
                    self.seek_hover = Some((0.52, 400.0));
                }
            }
            "music" | "music-no-art" | "music-long" => {
                let with_art = kind != "music-no-art";
                let long = kind == "music-long";
                self.queue.replace(sample_music_queue(with_art, long), 1);
                self.loaded = true;
                self.has_video = false;
                self.playing = true;
                self.duration = 264.0;
                self.position = 94.0;
                self.volume = 0.80;
                if long {
                    self.show_queue = true;
                }
            }
            "error-codec" => {
                self.queue.replace(
                    vec![Track::from_path(PathBuf::from(r"D:\Media\Clips\Sample_4K_AV1.mkv"))],
                    0,
                );
                self.error = Some(PlaybackError {
                    title: "No AV1 decoder on this PC".into(),
                    detail: "Windows doesn't have the AV1 Video Extension installed. Install it from the Microsoft Store to play Sample_4K_AV1.mkv.".into(),
                });
            }
            "error-missing" => {
                self.queue.replace(
                    vec![Track::from_path(PathBuf::from(r"D:\Media\Films\Missing_Clip.mp4"))],
                    0,
                );
                self.error = Some(PlaybackError {
                    title: "File not found".into(),
                    detail: "Missing_Clip.mp4 was moved, renamed, or deleted.".into(),
                });
            }
            "error-corrupt" => {
                self.queue.replace(
                    vec![Track::from_path(PathBuf::from(r"D:\Media\Films\Damaged_Recording.mp4"))],
                    0,
                );
                self.error = Some(PlaybackError {
                    title: "This file can't be played".into(),
                    detail: "Damaged_Recording.mp4 is damaged or isn't a supported media file.".into(),
                });
            }
            _ => {
                self.store.recent = sample_recent();
            }
        }
    }
}

impl Model for Media {
    type Message = Message;

    fn window(&mut self) -> &mut Window {
        &mut self.window
    }

    fn view(&self) -> El<Self> {
        crate::view::view(self)
    }

    fn attached(&mut self, hwnd: HWND) {
        self.hwnd = Some(hwnd);
        if self.fixture_mode {
            return;
        }
        let handle = self.handle.clone();
        match Smtc::attach(hwnd, move |cmd| handle.send(Message::Smtc(cmd))) {
            Ok(smtc) => {
                self.smtc = Some(smtc);
                self.sync_smtc_track();
            }
            Err(err) => log::warn!("SMTC attach skipped: {err:#}"),
        }
    }

    fn underlay(&mut self, layer: Option<Underlay>) {
        self.underlay = layer;
        if let Some(engine) = &mut self.engine {
            engine.set_underlay(layer);
        }
    }

    fn resized(&mut self) {
        if let Some(engine) = &mut self.engine
            && !self.playing
        {
            engine.repaint_video();
        }
    }

    fn shown(&mut self, visible: bool) {
        self.visible = visible;
        self.sync_time_gate();
        if visible
            && let Some(engine) = &mut self.engine
        {
            self.position = engine.current_time();
            if !self.playing {
                engine.repaint_video();
            }
        }
    }

    fn opened(&mut self, args: &[String]) {
        let files: Vec<PathBuf> = args
            .iter()
            .filter(|a| !a.starts_with("--"))
            .map(|p| std::path::absolute(p).unwrap_or_else(|_| PathBuf::from(p)))
            .collect();
        if !files.is_empty() {
            self.open_paths(files, false);
        }
    }

    fn may_close(&mut self) -> bool {
        self.save_current_position();
        true
    }

    fn message(&mut self, message: Message) {
        match message {
            Message::Engine(epoch, event) => {
                if epoch != self.engine_gen {
                    return;
                }
                match event {
                    EngineEvent::LoadedMetadata {
                        duration,
                        has_video,
                        video_size,
                        audio_tracks,
                    } => {
                        self.loaded = true;
                        if duration > 0.0 {
                            self.duration = duration;
                        }
                        self.has_video = has_video;
                        self.audio_tracks = audio_tracks;
                        if let Some(track) = self.queue.current_track_mut() {
                            if duration > 0.0 {
                                track.duration = Some(duration);
                            }
                            if let Some(sz) = video_size {
                                track.dimensions = Some(sz);
                            }
                            track.kind = if has_video { Kind::Video } else { Kind::Audio };
                        }
                        if let Some(track) = self.queue.current_track() {
                            self.store.update_recent_meta(
                                &track.path,
                                &track.title,
                                &track.artist,
                                track.duration,
                            );
                        }
                        if let Some(resume) = self.pending_seek.take()
                            && resume < self.duration.saturating_sub_f64(15.0)
                        {
                            self.seek(resume);
                            self.toast(
                                Icon::Clock,
                                format!("Resumed at {}", format_time(resume)),
                            );
                        }
                        if let Some(engine) = &mut self.engine {
                            engine.sync_video();
                        }
                        self.sync_smtc_track();
                        self.sync_time_gate();
                    }
                    EngineEvent::FirstFrameReady => {
                        if let Some(engine) = &mut self.engine {
                            engine.sync_video();
                        }
                    }
                    EngineEvent::Playing => {
                        self.playing = true;
                        self.ended = false;
                        self.sync_smtc_status();
                        self.sync_time_gate();
                    }
                    EngineEvent::Paused => {
                        self.playing = false;
                        self.save_current_position();
                        self.sync_smtc_status();
                        self.sync_time_gate();
                    }
                    EngineEvent::DurationChanged(d) => {
                        if d > 0.0 {
                            self.duration = d;
                        }
                    }
                    EngineEvent::TimeUpdate(pos) => {
                        if !self.seeking {
                            self.position = pos;
                            self.sync_time_gate();
                        }
                    }
                    EngineEvent::Seeked(pos) => {
                        if !self.seeking {
                            self.position = pos;
                        }
                        if let Some(smtc) = &self.smtc {
                            smtc.set_timeline(self.position, self.duration);
                        }
                        self.sync_time_gate();
                    }
                    EngineEvent::Ended => {
                        self.playing = false;
                        self.ended = true;
                        if self.duration > 0.0 {
                            self.position = self.duration;
                        }
                        // Clear saved position since the track finished.
                        self.save_current_position();
                        if self.queue.next_index(false).is_some() {
                            self.next_track(false);
                        } else {
                            self.wake_hud();
                            self.sync_smtc_status();
                        }
                    }
                    EngineEvent::Error { code, hresult } => {
                        self.playing = false;
                        if let Some(path) = self.queue.current_track().map(|t| t.path.clone()) {
                            self.handle.spawn("glaze-media-probe", move |handle| {
                                let probe = probe::probe_file(&path);
                                handle.send(Message::ProbeFailed {
                                    path,
                                    code,
                                    hresult,
                                    probe,
                                });
                            });
                        }
                    }
                }
            }
            Message::Smtc(cmd) => match cmd {
                SmtcCommand::Play => self.play(),
                SmtcCommand::Pause => self.pause(),
                SmtcCommand::Stop => self.pause(),
                SmtcCommand::Next => self.next_track(true),
                SmtcCommand::Previous => self.prev_track(),
                SmtcCommand::FastForward => self.seek_by(10.0),
                SmtcCommand::Rewind => self.seek_by(-10.0),
            },
            Message::MetaLoaded { path, meta } => {
                let mut current_updated = false;
                for (i, track) in self.queue.items.iter_mut().enumerate() {
                    if queue::same_path(&track.path, &path) {
                        if let Some(title) = &meta.title {
                            track.title = title.clone();
                        }
                        if let Some(artist) = &meta.artist {
                            track.artist = artist.clone();
                        }
                        if let Some(album) = &meta.album {
                            track.album = album.clone();
                        }
                        if track.duration.is_none() {
                            track.duration = meta.duration;
                        }
                        if track.dimensions.is_none() {
                            track.dimensions = meta.dimensions;
                        }
                        if meta.rotation != 0 {
                            track.rotation = meta.rotation;
                        }
                        track.hdr |= meta.hdr;
                        if meta.format_detail.is_some() {
                            track.format_detail = meta.format_detail.clone();
                        }
                        if meta.cover.is_some() {
                            track.cover = meta.cover.clone();
                            track.cover_bytes = meta.cover_bytes.clone();
                        }
                        if i == self.queue.current {
                            current_updated = true;
                        }
                    }
                }
                if current_updated && let Some(track) = self.queue.current_track() {
                    self.window.set_title(format!("{} - Media", track.title));
                    self.store.update_recent_meta(
                        &track.path,
                        &track.title,
                        &track.artist,
                        track.duration,
                    );
                    self.sync_smtc_track();
                }
            }
            Message::SiblingsFound { for_path, tracks } => {
                if self
                    .queue
                    .current_track()
                    .is_some_and(|t| queue::same_path(&t.path, &for_path))
                {
                    self.queue.merge_siblings(tracks);
                    self.sync_smtc_track();
                }
            }
            Message::SubtitlesFound { for_path, tracks } => {
                if self
                    .queue
                    .current_track()
                    .is_some_and(|t| queue::same_path(&t.path, &for_path))
                {
                    let had_exact = tracks.first().is_some_and(|t| t.label == "Subtitles");
                    self.subtitles = tracks;
                    // Auto-enable exact `<stem>.srt` beside the video.
                    if had_exact && self.active_subtitle.is_none() {
                        self.active_subtitle = Some(0);
                    }
                    self.sync_time_gate();
                }
            }
            Message::SubtitleLoaded(track) => {
                let label = track.label.clone();
                self.subtitles.push(track);
                self.active_subtitle = Some(self.subtitles.len() - 1);
                self.sync_time_gate();
                self.toast(crate::icons::CAPTIONS, format!("Loaded subtitles: {label}"));
            }
            Message::PickedFiles { paths, append } => {
                self.open_paths(paths, append);
            }
            Message::ProbeFailed {
                path,
                code,
                hresult,
                probe,
            } => {
                if self
                    .queue
                    .current_track()
                    .is_some_and(|t| queue::same_path(&t.path, &path))
                {
                    let (title, detail) = probe::explain_error(&path, code, hresult, &probe);
                    self.error = Some(PlaybackError { title, detail });
                    self.playing = false;
                    self.wake_hud();
                }
            }
            Message::Toast(icon, text) => self.toast(icon, text),
        }
    }
}

/// The keys that work wherever the focus is.
pub fn handle_keys(m: &mut Media, key: KeyCode, tx: &mut Tx) -> Handled {
    let mods = tx.modifiers();
    let letter = |c: char| key == KeyCode::of(c);

    // Keep HUD awake whenever keyboard navigation enters controls.
    if key == KeyCode::TAB {
        m.hud_focused = true;
        m.wake_hud();
        return Handled::No;
    }

    if mods.ctrl && letter('O') {
        m.pick_files(false);
        return Handled::Yes;
    }

    // Escape steps cleanly out of fullscreen, PiP, open menus, or queue.
    if key == KeyCode::ESCAPE {
        if m.menu.is_some() {
            m.menu = None;
            return Handled::Yes;
        }
        if m.window.is_fullscreen() {
            m.window.toggle_fullscreen();
            m.hud_focused = false;
            return Handled::Yes;
        }
        if m.pip {
            m.toggle_pip();
            return Handled::Yes;
        }
        if m.show_queue {
            m.show_queue = false;
            return Handled::Yes;
        }
        if m.hud_focused {
            m.hud_focused = false;
            tx.blur();
            return Handled::Yes;
        }
        return Handled::No;
    }

    if m.queue.is_empty() {
        return Handled::No;
    }

    match key {
        KeyCode::SPACE => m.toggle_play(),
        KeyCode::LEFT => m.seek_by(if mods.ctrl { -30.0 } else { -5.0 }),
        KeyCode::RIGHT => m.seek_by(if mods.ctrl { 30.0 } else { 5.0 }),
        KeyCode::UP => m.step_volume(0.05),
        KeyCode::DOWN => m.step_volume(-0.05),
        KeyCode::HOME => {
            m.seek(0.0);
            m.wake_hud();
        }
        KeyCode::END if m.duration > 5.0 => {
            m.seek((m.duration - 5.0).max(0.0));
            m.wake_hud();
        }
        F11 => m.toggle_fullscreen(),
        OEM_COMMA => m.frame_step(false),
        OEM_PERIOD => m.frame_step(true),
        OEM_LBRACKET => m.step_speed(-1),
        OEM_RBRACKET => m.step_speed(1),
        OEM_BACKSLASH | KeyCode::BACKSPACE => m.set_speed(1.0),
        _ if mods.ctrl && letter('P') => m.toggle_pip(),
        _ if mods.ctrl => return Handled::No,
        _ if letter('M') => m.toggle_mute(),
        _ if letter('F') => m.toggle_fullscreen(),
        _ if letter('N') => m.next_track(true),
        _ if letter('P') => m.prev_track(),
        _ if letter('Q') => m.toggle_queue(),
        _ if letter('C') => m.cycle_subtitles(),
        _ if letter('V') => m.cycle_audio_track(),
        _ if letter('I') => m.toggle_pip(),
        // Digits 0..9 (top row and numpad) jump to 0%..90%.
        KeyCode(vk @ 0x30..=0x39) => m.jump_tenth((vk - 0x30) as u8),
        KeyCode(vk @ 0x60..=0x69) => m.jump_tenth((vk - 0x60) as u8),
        _ => return Handled::No,
    }
    Handled::Yes
}

/// Formats seconds as `m:ss` or `h:mm:ss`.
pub fn format_time(seconds: f64) -> String {
    if !seconds.is_finite() || seconds < 0.0 {
        return "0:00".into();
    }
    let total = seconds.floor() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Formats playback speed cleanly (`1×`, `1.25×`, `0.5×`).
pub fn format_speed(speed: f64) -> String {
    if (speed - speed.round()).abs() < 0.01 {
        format!("{:.0}×", speed)
    } else if (speed * 10.0 - (speed * 10.0).round()).abs() < 0.05 {
        format!("{:.1}×", speed)
    } else {
        format!("{:.2}×", speed)
    }
}

trait SaturatingF64 {
    fn saturating_sub_f64(self, rhs: f64) -> f64;
}
impl SaturatingF64 for f64 {
    fn saturating_sub_f64(self, rhs: f64) -> f64 {
        (self - rhs).max(0.0)
    }
}

/// Generates a calm dusk-over-mountains synthetic video frame for deterministic headless renders.
fn synth_video_frame(w: u32, h: u32) -> Image {
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        let v = y as f32 / h as f32;
        for x in 0..w {
            let u = x as f32 / w as f32;
            // Sky gradient: deep twilight indigo -> warm amber horizon.
            let sky_r = (18.0 + 195.0 * v.powf(2.4)).min(220.0);
            let sky_g = (28.0 + 125.0 * v.powf(2.1)).min(175.0);
            let sky_b = (58.0 + 70.0 * (1.0 - (v - 0.35).abs().min(0.6))).min(150.0);

            // Distant and foreground mountain silhouettes.
            let ridge1 = 0.56 + 0.09 * (u * 5.2).sin() + 0.04 * (u * 13.0).cos();
            let ridge2 = 0.68 + 0.07 * (u * 3.8 + 1.4).cos() + 0.03 * (u * 9.5).sin();
            let water = 0.78;

            let (r, g, b) = if v > water {
                let wave = ((v - water) * 40.0 + (u * 18.0).sin() * 0.4).sin() * 6.0;
                (
                    (22.0 + 48.0 * (1.0 - (u - 0.52).abs() * 1.8).max(0.0) + wave).clamp(8.0, 120.0),
                    (26.0 + 34.0 * (1.0 - (u - 0.52).abs() * 1.8).max(0.0) + wave).clamp(10.0, 95.0),
                    (40.0 + 28.0 * (1.0 - v)).clamp(16.0, 90.0),
                )
            } else if v > ridge2 {
                (16.0, 20.0, 30.0)
            } else if v > ridge1 {
                (30.0, 36.0, 54.0)
            } else {
                // Soft sun glow near horizon center-right.
                let dx = (u - 0.55) * 1.6;
                let dy = v - 0.52;
                let glow = (-(dx * dx + dy * dy) * 14.0).exp();
                (
                    (sky_r + 120.0 * glow).min(252.0),
                    (sky_g + 95.0 * glow).min(230.0),
                    (sky_b + 55.0 * glow).min(200.0),
                )
            };

            let idx = ((y * w + x) * 4) as usize;
            // Premultiplied BGRA.
            pixels[idx] = b as u8;
            pixels[idx + 1] = g as u8;
            pixels[idx + 2] = r as u8;
            pixels[idx + 3] = 255;
        }
    }
    Image {
        width: w,
        height: h,
        pixels,
    }
}

/// Generates calm, refined synthetic album cover artwork for deterministic headless music renders.
fn synth_album_art(side: u32) -> Image {
    let mut pixels = vec![0u8; (side * side * 4) as usize];
    for y in 0..side {
        let v = y as f32 / side as f32;
        for x in 0..side {
            let u = x as f32 / side as f32;
            // Warm slate-to-terracotta geometric editorial cover.
            let mut r = 28.0 + 36.0 * (1.0 - v) + 24.0 * u;
            let mut g = 34.0 + 32.0 * (1.0 - v) + 18.0 * (1.0 - u);
            let mut b = 52.0 + 44.0 * (1.0 - v) + 20.0 * (1.0 - u);

            let dx = u - 0.5;
            let dy = v - 0.44;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist < 0.28 {
                let shade = (1.0 - dist / 0.28).powf(0.45);
                r = 216.0 * shade + 185.0 * (1.0 - shade);
                g = 128.0 * shade + 92.0 * (1.0 - shade);
                b = 88.0 * shade + 76.0 * (1.0 - shade);
            } else if dist < 0.36 && v > 0.44 {
                // Soft reflection ring.
                r = r * 0.72 + 210.0 * 0.28;
                g = g * 0.72 + 135.0 * 0.28;
                b = b * 0.72 + 95.0 * 0.28;
            }
            if v > 0.66 {
                let t = ((v - 0.66) / 0.34).clamp(0.0, 1.0);
                r = r * (1.0 - t * 0.45) + 18.0 * t * 0.45;
                g = g * (1.0 - t * 0.45) + 22.0 * t * 0.45;
                b = b * (1.0 - t * 0.45) + 32.0 * t * 0.45;
            }

            let idx = ((y * side + x) * 4) as usize;
            pixels[idx] = b.clamp(0.0, 255.0) as u8;
            pixels[idx + 1] = g.clamp(0.0, 255.0) as u8;
            pixels[idx + 2] = r.clamp(0.0, 255.0) as u8;
            pixels[idx + 3] = 255;
        }
    }
    Image {
        width: side,
        height: side,
        pixels,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_and_speed_formatting_are_clean() {
        assert_eq!(format_time(0.0), "0:00");
        assert_eq!(format_time(65.4), "1:05");
        assert_eq!(format_time(3661.0), "1:01:01");
        assert_eq!(format_time(-5.0), "0:00");
        assert_eq!(format_speed(1.0), "1×");
        assert_eq!(format_speed(1.5), "1.5×");
        assert_eq!(format_speed(1.25), "1.25×");
    }

    #[test]
    fn repeat_mode_cycles_cleanly() {
        use crate::queue::RepeatMode;
        assert_eq!(RepeatMode::Off.cycle(), RepeatMode::All);
        assert_eq!(RepeatMode::All.cycle(), RepeatMode::One);
        assert_eq!(RepeatMode::One.cycle(), RepeatMode::Off);
    }
}
