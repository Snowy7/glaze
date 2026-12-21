//! Booby mode (`fun.booby_mode`): what you touch jiggles like jelly, with a boing. Off, nothing
//! here runs; on, a surface animates only for as long as its own jiggle lasts.
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use glaze_ui::{DisplayList, Op, Point, Rect, Transform};

static ON: AtomicBool = AtomicBool::new(false);
static SOUND: AtomicBool = AtomicBool::new(false);

/// Takes the saved choice.
pub fn set(fun: glaze_config::FunConfig) {
    ON.store(fun.booby_mode, Ordering::Relaxed);
    SOUND.store(fun.booby_mode && fun.booby_sound, Ordering::Relaxed);
}

pub fn on() -> bool {
    ON.load(Ordering::Relaxed)
}

const LASTS: Duration = Duration::from_millis(1100);
/// Swings a second, and how fast they die down.
const SWING: f32 = 3.4;
const DAMPING: f32 = 4.2;

/// One surface or icon jiggling.
#[derive(Debug, Clone, Copy)]
pub struct Jiggle {
    since: Instant,
    strength: f32,
}

impl Jiggle {
    /// A click or a drop: the full thing, with a boing.
    pub fn poke(now: Instant) -> Option<Self> {
        if SOUND.load(Ordering::Relaxed) {
            boing();
        }
        on().then_some(Self { since: now, strength: 1.0 })
    }

    /// The pointer brushing past: smaller, and silent.
    pub fn brush(now: Instant) -> Option<Self> {
        on().then_some(Self { since: now, strength: 0.5 })
    }

    pub fn over(self, now: Instant) -> bool {
        now.saturating_duration_since(self.since) >= LASTS
    }

    /// How far it is squashed (above 0) or stretched (below), within -1 to 1.
    pub fn squash(self, now: Instant) -> f32 {
        if self.over(now) {
            return 0.0;
        }
        let t = now.saturating_duration_since(self.since).as_secs_f32();
        self.strength * (-DAMPING * t).exp() * (std::f32::consts::TAU * SWING * t).sin()
    }

    /// Squashes `list` about the middle of `body`, by up to `most` of its size. It never grows
    /// past `body`, so nothing is cut off at the window's edge. What can be clicked stays put.
    pub fn apply(self, list: &mut DisplayList, body: Rect, most: (f32, f32), now: Instant) {
        let squash = self.squash(now);
        let room = squash.abs();
        let scale = (1.0 + most.0 * (squash - room), 1.0 - most.1 * (squash + room));
        if scale == (1.0, 1.0) {
            return;
        }
        let middle = Point::new((body.left + body.right) / 2.0, (body.top + body.bottom) / 2.0);
        let transform = Transform::new(middle, 0.0, scale, (0.0, 0.0));
        list.ops = vec![Op::Transformed { transform, ops: std::mem::take(&mut list.ops).into() }];
    }
}

const RATE: u32 = 22_050;

/// Two springy notes, the second a smaller bounce: a pitch that wobbles as it falls.
fn synthesize(base: f32) -> Vec<u8> {
    let total = (RATE as f32 * 0.62) as usize;
    let mut sound = vec![0.0f32; total];
    for (start, size, pitch) in [(0.0, 1.0, base), (0.24, 0.6, base * 1.26)] {
        let mut phase = 0.0f32;
        for (i, sample) in sound.iter_mut().enumerate().skip((start * RATE as f32) as usize) {
            let t = i as f32 / RATE as f32 - start;
            let wobble = 0.22 * (-5.0 * t).exp() * (std::f32::consts::TAU * 15.0 * t).sin();
            let glide = 1.0 + 0.8 * (1.0 - (-14.0 * t).exp()) * (-3.0 * t).exp();
            phase += std::f32::consts::TAU * pitch * glide * (1.0 + wobble) / RATE as f32;
            let loud = (t / 0.004).min(1.0) * (-9.0 * t).exp() * size;
            *sample += loud * (phase.sin() + 0.35 * (2.0 * phase).sin() + 0.12 * (3.0 * phase).sin());
        }
    }
    let fade = total / 12;
    let data: Vec<u8> = sound
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let end = ((total - i) as f32 / fade as f32).min(1.0);
            ((s * end * 0.24).clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16
        })
        .flat_map(i16::to_le_bytes)
        .collect();
    let mut wav = Vec::with_capacity(44 + data.len());
    wav.extend(b"RIFF");
    wav.extend((36 + data.len() as u32).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    // PCM, one channel, 16 bits.
    wav.extend([1, 0, 1, 0]);
    wav.extend(RATE.to_le_bytes());
    wav.extend((RATE * 2).to_le_bytes());
    wav.extend([2, 0, 16, 0]);
    wav.extend(b"data");
    wav.extend((data.len() as u32).to_le_bytes());
    wav.extend(data);
    wav
}

/// Plays the next boing; a new one cuts off the last.
fn boing() {
    use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
    static BOINGS: LazyLock<[Vec<u8>; 4]> = LazyLock::new(|| [156.0, 185.0, 139.0, 208.0].map(synthesize));
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let sound = &BOINGS[NEXT.fetch_add(1, Ordering::Relaxed) % BOINGS.len()];
    // SAFETY: a complete WAV file that lives as long as the process, as an asynchronous sound needs.
    unsafe {
        let _ = PlaySoundW(windows::core::PCWSTR(sound.as_ptr().cast()), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_jiggle_swings_both_ways_stays_inside_its_body_and_settles() {
        let start = Instant::now();
        let at = |ms: u64| start + Duration::from_millis(ms);
        let jiggle = Jiggle { since: start, strength: 1.0 };
        let swings: Vec<f32> = (0..1100).map(|ms| jiggle.squash(at(ms))).collect();
        assert!(swings.iter().any(|&s| s > 0.5) && swings.iter().any(|&s| s < -0.3));
        assert!(swings[0] == 0.0 && swings.last().unwrap().abs() < 0.02, "no jump at either end");
        assert!(jiggle.over(at(1100)) && jiggle.squash(at(1100)) == 0.0);

        let body = Rect::new(10.0, 20.0, 300.0, 200.0);
        for ms in 0..1100 {
            let mut list = DisplayList::default();
            list.ops.push(Op::Fill { rect: body, radius: 0.0, color: glaze_ui::Rgba::HIT });
            jiggle.apply(&mut list, body, (0.05, 0.05), at(ms));
            if let Op::Transformed { transform, .. } = &list.ops[0] {
                let shown = transform.bounds(body);
                assert!(shown.left >= 9.99 && shown.top >= 19.99, "{ms}: {shown:?}");
                assert!(shown.right <= 310.01 && shown.bottom <= 220.01, "{ms}: {shown:?}");
                assert!(shown.width() > 260.0 && shown.height() > 170.0, "{ms}: {shown:?}");
            }
        }
    }

    #[test]
    fn a_boing_is_a_short_wav_that_never_clips_and_ends_in_silence() {
        let wav = synthesize(156.0);
        assert_eq!(&wav[..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(wav[40..44].try_into().unwrap()) as usize, wav.len() - 44);
        let samples: Vec<i16> = wav[44..].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
        let peak = samples.iter().map(|s| s.unsigned_abs()).max().unwrap();
        assert!((4_000..20_000).contains(&peak), "{peak}");
        assert!(samples.last().unwrap().unsigned_abs() < 200);
    }
}
