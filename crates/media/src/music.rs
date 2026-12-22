//! Small now-playing state and an optional second, paused engine for seamless handoff.
use crate::{
    app::{Media, Message},
    engine::{Engine, EngineEvent},
    probe::Kind,
};
use glaze_app::{
    glaze_ui::{Image, icons::Icon},
    picture,
};
use std::{
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

pub struct Ready {
    pub engine: Engine,
    pub path: PathBuf,
    pub epoch: u64,
    pub metadata: Option<EngineEvent>,
}
#[derive(Default)]
pub struct Music {
    pub backdrop: Option<Arc<Image>>,
    pub lyrics: Vec<(f64, String)>,
    pub show_lyrics: bool,
    pub gain: f32,
    pub sleep: Option<Instant>,
    pub minutes: u64,
    pub next: Option<Ready>,
    pub tail: Option<(Engine, f64, f64)>,
    pub tried: bool,
}
pub fn backdrop(image: &Image) -> Arc<Image> {
    let tiny = picture::cover(image, 12, 12);
    let mut pixels = tiny.pixels.clone();
    for y in 0..12usize {
        for x in 0..12usize {
            for c in 0..3 {
                let mut sum = 0u32;
                let mut n = 0;
                for j in y.saturating_sub(2)..=(y + 2).min(11) {
                    for i in x.saturating_sub(2)..=(x + 2).min(11) {
                        sum += tiny.pixels[(j * 12 + i) * 4 + c] as u32;
                        n += 1;
                    }
                }
                pixels[(y * 12 + x) * 4 + c] = (sum as f32 / n as f32 * 0.38) as u8;
            }
        }
    }
    Arc::new(Image {
        width: 12,
        height: 12,
        pixels,
    })
}
pub fn extras(path: &Path, tag: &str) -> (String, f32) {
    let mut lyrics = String::new();
    if let Ok(f) = std::fs::File::open(path.with_extension("lrc")) {
        let _ = f.take(1024 * 1024).read_to_string(&mut lyrics);
    }
    if lyrics.trim().is_empty() {
        lyrics = tag.to_owned();
    }
    let mut bytes = vec![];
    if let Ok(f) = std::fs::File::open(path) {
        let _ = f.take(512 * 1024).read_to_end(&mut bytes);
    }
    let key = b"REPLAYGAIN_TRACK_GAIN";
    let gain = bytes
        .windows(key.len())
        .position(|w| w.eq_ignore_ascii_case(key))
        .and_then(|i| {
            let b = &bytes[i + key.len()..];
            let s = String::from_utf8_lossy(&b[..b.len().min(48)]);
            let value = s
                .trim_start_matches(['=', '\0', ' '])
                .split(|c: char| !c.is_ascii_digit() && !matches!(c, '-' | '+' | '.'))
                .next()?;
            value
                .parse::<f32>()
                .ok()
                .filter(|v| v.is_finite())
                .map(|v| v.clamp(-24., 12.))
        })
        .unwrap_or_default();
    (lyrics, gain)
}
pub fn lyrics(text: &str) -> Vec<(f64, String)> {
    let mut out = vec![];
    let mut offset = 0.;
    for line in text.trim_start_matches('\u{feff}').lines() {
        let mut line = line.trim();
        let mut times = vec![];
        while let Some((stamp, tail)) = line.strip_prefix('[').and_then(|s| s.split_once(']')) {
            line = tail;
            if let Some((m, s)) = stamp.split_once(':') {
                if m == "offset" {
                    offset = s.parse::<f64>().unwrap_or(0.) / 1000.;
                } else if let (Ok(m), Ok(s)) = (m.parse::<u32>(), s.parse::<f64>())
                    && s.is_finite()
                {
                    times.push(m as f64 * 60. + s);
                }
            }
        }
        for t in times {
            out.push((t, line.trim().to_owned()));
        }
    }
    if out.is_empty() {
        return text
            .lines()
            .filter(|l| !l.is_empty())
            .map(|l| (-1., l.into()))
            .collect();
    }
    for line in &mut out {
        line.0 = (line.0 - offset).max(0.);
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out
}
impl Media {
    pub fn sleep_after(&mut self, min: u64) {
        self.music.minutes = min;
        self.music.sleep = (min != 0).then(|| Instant::now() + Duration::from_secs(min * 60));
        self.toast(
            Icon::Clock,
            if min == 0 {
                "Sleep timer off".to_owned()
            } else {
                format!("Pause in {min} minutes")
            },
        );
        self.sync_time_gate();
    }
    pub fn update_volume(&self) {
        let vol = self.volume as f64;
        let ratio = self
            .music
            .tail
            .as_ref()
            .map_or(1., |(_, length, _)| (self.position / length).clamp(0., 1.));
        if let Some((e, _, gain)) = &self.music.tail {
            e.set_volume(vol * gain * (1. - ratio));
            e.set_muted(self.muted);
        }
        if let Some(e) = &self.engine {
            e.set_volume(vol * self.gain() * ratio);
            e.set_muted(self.muted);
        }
    }
    pub fn gain(&self) -> f64 {
        10f64.powf(self.music.gain as f64 / 20.)
    }
    pub fn music_tick(&mut self) -> bool {
        if self.music.sleep.is_some_and(|t| Instant::now() >= t) {
            self.music.sleep = None;
            self.music.minutes = 0;
            self.pause();
            return true;
        }
        if self.music.tail.is_some() {
            if self
                .music
                .tail
                .as_ref()
                .is_some_and(|(_, n, _)| self.position >= *n)
            {
                self.music.tail = None;
            }
            self.update_volume();
        }
        if self.has_video
            || self.duration <= 0.
            || !self.playing
            || self.video.a.is_some()
            || self.fixture_mode
        {
            return false;
        }
        let remaining = self.duration - self.position;
        let fade = self.store.fade.min(10) as f64;
        if remaining > fade + 4. {
            return false;
        }
        let Some(i) = self.queue.next_index(false) else {
            return false;
        };
        let t = &self.queue.items[i];
        if i == self.queue.current || t.kind != Kind::Audio {
            return false;
        }
        if self.music.next.as_ref().is_some_and(|r| r.path != t.path) {
            self.music.next = None;
            self.music.tried = false;
        }
        if !self.music.tried {
            self.music.tried = true;
            let handle = self.handle.clone();
            if let Ok(mut engine) = Engine::new(true, move |epoch, ev| {
                handle.send(Message::Engine(epoch, ev))
            }) {
                engine.set_muted(true);
                engine.set_volume(0.);
                if !self.store.prefs.device.is_empty() {
                    let _ = engine.endpoint(&self.store.prefs.device);
                }
                engine.audio.lock().unwrap().sound = self.store.prefs.sound;
                if let Ok(epoch) = engine.open(&t.path, false) {
                    self.music.next = Some(Ready {
                        engine,
                        path: t.path.clone(),
                        epoch,
                        metadata: None,
                    });
                }
            }
        }
        if fade > 0.
            && remaining <= fade
            && remaining > 0.
            && self.duration > fade * 2.
            && self.music.next.as_ref().is_some_and(|r| {
                matches!(
                    r.metadata,
                    Some(EngineEvent::LoadedMetadata {
                        has_video: false,
                        ..
                    })
                )
            })
        {
            self.music.tail = self.engine.take().map(|e| (e, remaining, self.gain()));
            self.play_index(i);
            return true;
        }
        false
    }
}
#[test]
fn lrc_handles_repeated_lines_and_offset() {
    let lines = lyrics("[offset:250]\n[00:02.25][00:04.25]Same\n[00:03.25]Other");
    assert_eq!(
        lines,
        [
            (2., "Same".into()),
            (3., "Other".into()),
            (4., "Same".into())
        ]
    );
}
