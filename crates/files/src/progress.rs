//! Copy/move progress cards in our kit look, backed by Windows' `IOperationsProgressDialog`
//! so `IFileOperation` still owns the actual file I/O, conflict dialogs, elevation and undo.
use crate::model::size_label;
use glaze_ui::{icons::Icon, *};
use std::{
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU8, Ordering},
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::HWND,
        UI::{
            Shell::{PropertiesSystem::*, *},
            WindowsAndMessaging::*,
        },
    },
    core::{Ref, implement},
};

pub const HIT_BASE: u32 = 8700;

pub const STATE_RUNNING: u8 = 0;
pub const STATE_PAUSED: u8 = 1;
pub const STATE_CANCELLED: u8 = 2;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CardAction {
    TogglePause(u64),
    Cancel(u64),
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub id: u64,
    pub verb: &'static str,
    pub item: String,
    pub from: String,
    pub to: String,
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub done_items: u64,
    pub total_items: u64,
    pub speed_bps: f64,
}

#[derive(Clone)]
pub struct TransferCard {
    pub id: u64,
    pub verb: &'static str,
    pub item: String,
    pub from: String,
    pub to: String,
    pub done_bytes: u64,
    pub total_bytes: u64,
    pub done_items: u64,
    pub total_items: u64,
    pub speed_bps: f64,
    pub state: Arc<AtomicU8>,
    pub dirs: Vec<String>,
    pub started: Instant,
}

/// A copy that is over sooner shows no card.
const QUICK: Duration = Duration::from_millis(400);

impl TransferCard {
    pub fn fraction(&self) -> f32 {
        if self.total_bytes > 0 {
            (self.done_bytes as f64 / self.total_bytes as f64).clamp(0.0, 1.0) as f32
        } else if self.total_items > 0 {
            (self.done_items as f64 / self.total_items as f64).clamp(0.0, 1.0) as f32
        } else {
            0.0
        }
    }

    pub fn paused(&self) -> bool {
        self.state.load(Ordering::Relaxed) == STATE_PAUSED
    }

    pub fn cancelled(&self) -> bool {
        self.state.load(Ordering::Relaxed) == STATE_CANCELLED
    }

    pub fn status_line(&self) -> String {
        if self.cancelled() {
            return "Canceling…".into();
        }
        let mut parts = Vec::new();
        if self.paused() {
            parts.push("Paused".into());
        }
        if self.total_bytes > 0 {
            parts.push(format!(
                "{} / {}",
                size_label(self.done_bytes),
                size_label(self.total_bytes)
            ));
        } else if self.total_items > 0 {
            parts.push(format!("{} / {} items", self.done_items, self.total_items));
        }
        if self.speed_bps >= 1024.0 && !self.paused() {
            parts.push(format!("{}/s", size_label(self.speed_bps as u64)));
            if self.total_bytes > self.done_bytes {
                let secs =
                    ((self.total_bytes - self.done_bytes) as f64 / self.speed_bps).ceil() as u64;
                parts.push(format_eta(secs));
            }
        }
        if parts.is_empty() {
            "Preparing…".into()
        } else {
            parts.join("  ·  ")
        }
    }
}

pub fn format_eta(seconds: u64) -> String {
    if seconds < 2 {
        "Almost done".into()
    } else if seconds < 60 {
        format!("{seconds} s left")
    } else if seconds < 3600 {
        let mins = seconds / 60;
        let rem = seconds % 60;
        if rem >= 10 {
            format!("{mins}m {rem}s left")
        } else {
            format!("{mins} min left")
        }
    } else {
        let hrs = seconds / 3600;
        let mins = (seconds % 3600) / 60;
        format!("{hrs}h {mins}m left")
    }
}

struct Tracker {
    id: u64,
    verb: &'static str,
    from: String,
    to: String,
    item: String,
    started: Instant,
    last_emit: Instant,
    paused_total: std::time::Duration,
    paused_since: Option<Instant>,
    emit: Box<dyn Fn(Snapshot) + Send>,
}

/// Bridges Windows' `IFileOperation` progress callbacks into Files' stacked progress cards
/// while keeping Windows in charge of actual file transfer, conflict resolution and undo.
#[implement(IOperationsProgressDialog)]
pub struct Dialog {
    state: Arc<AtomicU8>,
    tracker: Mutex<Tracker>,
}

impl Dialog {
    pub fn new(
        id: u64,
        verb: &'static str,
        from: String,
        to: String,
        state: Arc<AtomicU8>,
        emit: impl Fn(Snapshot) + Send + 'static,
    ) -> IOperationsProgressDialog {
        let now = Instant::now();
        Self {
            state,
            tracker: Mutex::new(Tracker {
                id,
                verb,
                from,
                to,
                item: String::new(),
                started: now,
                last_emit: now
                    .checked_sub(std::time::Duration::from_secs(1))
                    .unwrap_or(now),
                paused_total: std::time::Duration::ZERO,
                paused_since: None,
                emit: Box::new(emit),
            }),
        }
        .into()
    }
}

#[allow(non_snake_case)]
impl IOperationsProgressDialog_Impl for Dialog_Impl {
    fn StartProgressDialog(&self, _: HWND, _: u32) -> windows_core::Result<()> {
        Ok(())
    }

    fn StopProgressDialog(&self) -> windows_core::Result<()> {
        Ok(())
    }

    fn SetOperation(&self, action: SPACTION) -> windows_core::Result<()> {
        if let Ok(mut t) = self.tracker.lock() {
            t.verb = match action {
                SPACTION_MOVING => "Moving",
                SPACTION_COPYING => "Copying",
                SPACTION_RECYCLING => "Recycling",
                SPACTION_DELETING => "Deleting",
                SPACTION_RENAMING => "Renaming",
                _ => t.verb,
            };
        }
        Ok(())
    }

    fn SetMode(&self, _: u32) -> windows_core::Result<()> {
        Ok(())
    }

    fn UpdateProgress(
        &self,
        _points_current: u64,
        _points_total: u64,
        size_current: u64,
        size_total: u64,
        items_current: u64,
        items_total: u64,
    ) -> windows_core::Result<()> {
        if let Ok(mut t) = self.tracker.lock() {
            let now = Instant::now();
            if now.duration_since(t.last_emit).as_millis() < 80 && size_current < size_total {
                return Ok(());
            }
            t.last_emit = now;
            let active_secs = now
                .duration_since(t.started)
                .saturating_sub(t.paused_total)
                .as_secs_f64();
            let speed_bps = if active_secs > 0.15 {
                size_current as f64 / active_secs
            } else {
                0.0
            };
            (t.emit)(Snapshot {
                id: t.id,
                verb: t.verb,
                item: t.item.clone(),
                from: t.from.clone(),
                to: t.to.clone(),
                done_bytes: size_current,
                total_bytes: size_total,
                done_items: items_current,
                total_items: items_total,
                speed_bps,
            });
        }
        Ok(())
    }

    fn UpdateLocations(
        &self,
        source: Ref<IShellItem>,
        target: Ref<IShellItem>,
        item: Ref<IShellItem>,
    ) -> windows_core::Result<()> {
        let name_of = |r: Ref<IShellItem>| -> Option<String> {
            let s = r.as_ref()?;
            crate::shell::display(s, SIGDN_NORMALDISPLAY).ok()
        };
        if let Ok(mut t) = self.tracker.lock() {
            if let Some(s) = name_of(source) {
                t.from = s;
            }
            if let Some(d) = name_of(target) {
                t.to = d;
            }
            if let Some(i) = name_of(item) {
                t.item = i;
            }
        }
        Ok(())
    }

    fn ResetTimer(&self) -> windows_core::Result<()> {
        if let Ok(mut t) = self.tracker.lock() {
            t.started = Instant::now();
            t.paused_total = std::time::Duration::ZERO;
            t.paused_since = None;
        }
        Ok(())
    }

    fn PauseTimer(&self) -> windows_core::Result<()> {
        if let Ok(mut t) = self.tracker.lock()
            && t.paused_since.is_none()
        {
            t.paused_since = Some(Instant::now());
        }
        Ok(())
    }

    fn ResumeTimer(&self) -> windows_core::Result<()> {
        if let Ok(mut t) = self.tracker.lock()
            && let Some(since) = t.paused_since.take()
        {
            t.paused_total += since.elapsed();
        }
        Ok(())
    }

    fn GetMilliseconds(&self, elapsed: *mut u64, remaining: *mut u64) -> windows_core::Result<()> {
        if let Ok(t) = self.tracker.lock() {
            let ms = t
                .started
                .elapsed()
                .saturating_sub(t.paused_total)
                .as_millis() as u64;
            // SAFETY: COM caller provides optional writable u64 outputs.
            unsafe {
                if !elapsed.is_null() {
                    *elapsed = ms;
                }
                if !remaining.is_null() {
                    *remaining = 0;
                }
            }
        }
        Ok(())
    }

    /// Windows asks this throughout a copy. It gives up on `PDOPS_PAUSED`, so a pause holds the
    /// answer back instead, and the copy with it.
    fn GetOperationStatus(&self) -> windows_core::Result<PDOPSTATUS> {
        let asked = Instant::now();
        while self.state.load(Ordering::Relaxed) == STATE_PAUSED {
            // SAFETY: waits on no handles. Peeking answers what other windows send this thread
            // and leaves its posted messages in place.
            unsafe {
                MsgWaitForMultipleObjectsEx(None, 100, QS_SENDMESSAGE, MWMO_INPUTAVAILABLE);
                let _ = PeekMessageW(
                    &mut MSG::default(),
                    None,
                    0,
                    0,
                    PM_NOREMOVE | PM_QS_SENDMESSAGE,
                );
            }
        }
        if asked.elapsed() > Duration::from_millis(50)
            && let Ok(mut t) = self.tracker.lock()
        {
            t.paused_total += asked.elapsed();
        }
        Ok(match self.state.load(Ordering::Relaxed) {
            STATE_CANCELLED => PDOPS_CANCELLED,
            _ => PDOPS_RUNNING,
        })
    }
}

pub fn folder_label(path: &str) -> String {
    if crate::trash::is(path) {
        return "Recycle Bin".into();
    }
    Path::new(path)
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| path.to_owned())
}

pub fn draw_cards(
    f: &mut Frame<'_>,
    cards: &[TransferCard],
    area: Rect,
    actions: &mut Vec<CardAction>,
) {
    actions.clear();
    if cards.is_empty() {
        return;
    }
    let s = f.s;
    let px = |v: f32| (v * s).round();
    let c = f.theme.color;
    let card_w = px(332.0).min(area.width() - px(28.0));
    let card_h = px(92.0);
    let gap = px(10.0);
    let mut bottom = area.bottom - px(14.0);
    let left = area.right - px(14.0) - card_w;

    for card in cards
        .iter()
        .rev()
        .filter(|card| card.started.elapsed() > QUICK)
        .take(4)
    {
        let rect = Rect::new(left, bottom - card_h, card_w, card_h);
        if rect.top < area.top + px(12.0) {
            break;
        }
        bottom = rect.top - gap;

        f.push(Op::Shadow {
            rect,
            radius: px(12.0),
            spread: px(12.0),
            drop: px(4.0),
            color: c.shadow.with_alpha(c.shadow.a * 0.30),
        });
        f.fill(rect, px(12.0), c.elevated.with_alpha(0.98));

        let inner = rect.inset(Insets::xy(px(14.0), px(10.0)));
        let (top, rest) = inner.take_top(px(24.0), px(3.0));
        let (btns, title_r) = top.take_right(px(58.0), px(6.0));
        let (cancel_r, pause_r) = btns.take_right(px(26.0), px(6.0));

        let paused = card.paused();
        let pause_id = HIT_BASE + actions.len() as u32;
        actions.push(CardAction::TogglePause(card.id));
        f.quiet_icon_button(
            pause_id,
            pause_r,
            if paused { Icon::Play } else { Icon::Pause },
            if paused { "Resume" } else { "Pause" },
            !card.cancelled(),
            paused,
        );

        let cancel_id = HIT_BASE + actions.len() as u32;
        actions.push(CardAction::Cancel(card.id));
        f.quiet_icon_button(
            cancel_id,
            cancel_r,
            Icon::Close,
            "Cancel",
            !card.cancelled(),
            false,
        );

        let heading = if card.item.is_empty() {
            format!("{}…", card.verb)
        } else {
            format!("{} {}", card.verb, card.item)
        };
        f.text_in(title_r, &heading, TextRole::Headline, c.label, Align::Start);

        let (route_r, rest) = rest.take_top(px(18.0), px(7.0));
        let route = if !card.from.is_empty() && !card.to.is_empty() {
            format!("{}  →  {}", card.from, card.to)
        } else {
            card.to.clone()
        };
        f.text_in(
            route_r,
            &route,
            TextRole::Footnote,
            c.secondary,
            Align::Start,
        );

        let (bar_r, status_r) = rest.take_top(px(5.0), px(6.0));
        f.progress(
            bar_r,
            card.fraction(),
            if paused { Some(c.warning) } else { None },
        );
        f.text_in(
            status_r,
            &card.status_line(),
            TextRole::Footnote,
            c.tertiary,
            Align::Start,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn card_formats_progress_speed_eta_and_pause_states() {
        let state = Arc::new(AtomicU8::new(STATE_RUNNING));
        let mut card = TransferCard {
            id: 1,
            verb: "Copying",
            item: "North coast.mov".into(),
            from: "Projects".into(),
            to: "Exports".into(),
            done_bytes: 50 << 20,
            total_bytes: 100 << 20,
            done_items: 1,
            total_items: 2,
            speed_bps: (25 << 20) as f64,
            state: state.clone(),
            dirs: Vec::new(),
            started: Instant::now(),
        };
        assert!((card.fraction() - 0.5).abs() < 0.001);
        let line = card.status_line();
        assert!(line.contains("50.0 MB / 100.0 MB"), "{line}");
        assert!(line.contains("25.0 MB/s"), "{line}");
        assert!(line.contains("2 s left"), "{line}");
        state.store(STATE_PAUSED, Ordering::Relaxed);
        assert_eq!(card.status_line(), "Paused  ·  50.0 MB / 100.0 MB");
        state.store(STATE_CANCELLED, Ordering::Relaxed);
        assert_eq!(card.status_line(), "Canceling…");
        card.total_bytes = 0;
        card.speed_bps = 0.0;
        state.store(STATE_RUNNING, Ordering::Relaxed);
        assert_eq!(card.status_line(), "1 / 2 items");
        assert_eq!(format_eta(125), "2 min left");
        assert_eq!(format_eta(135), "2m 15s left");
    }

    #[test]
    fn a_real_copy_waits_while_paused_and_stops_when_cancelled() -> anyhow::Result<()> {
        const FILES: usize = 60;
        let root = std::env::temp_dir().join(format!("glaze-transfer-{}", std::process::id()));
        let from = root.join("from");
        std::fs::create_dir_all(&from)?;
        for i in 0..FILES {
            std::fs::write(from.join(format!("{i:02}.bin")), vec![i as u8; 3 << 20])?;
        }
        let copied =
            |name: &str| std::fs::read_dir(root.join(name)).map_or(0, |files| files.count());
        // Copies everything into `to`, putting `state` in force at the first sign of progress.
        let copy = |to: &str, then: u8| {
            let state = Arc::new(AtomicU8::new(STATE_RUNNING));
            let (seen, set) = (Arc::new(AtomicU8::new(0)), state.clone());
            let first = seen.clone();
            let emit = move |_| {
                if first.fetch_max(1, Ordering::Relaxed) == 0 {
                    set.store(then, Ordering::Relaxed);
                }
            };
            std::fs::create_dir_all(root.join(to)).unwrap();
            let operation = crate::shell::Operation::Copy {
                paths: (0..FILES)
                    .map(|i| {
                        from.join(format!("{i:02}.bin"))
                            .to_string_lossy()
                            .into_owned()
                    })
                    .collect(),
                destination: root.join(to).to_string_lossy().into_owned(),
                moving: false,
            };
            let worker = std::thread::spawn(move || {
                let _apartment = crate::shell::Apartment::new()?;
                let dialog = Dialog::new(
                    1,
                    "Copying",
                    String::new(),
                    String::new(),
                    state.clone(),
                    emit,
                );
                crate::shell::operate_with_dialog(operation, HWND::default(), Some(dialog))
            });
            (worker, seen)
        };

        let (worker, seen) = copy("cancelled", STATE_CANCELLED);
        assert!(worker.join().unwrap().is_err(), "a cancelled copy says so");
        assert_eq!(
            seen.load(Ordering::Relaxed),
            1,
            "Windows uses our progress dialog"
        );
        assert!(copied("cancelled") < FILES);

        let state = Arc::new(AtomicU8::new(STATE_PAUSED));
        std::fs::create_dir_all(root.join("paused"))?;
        let (worker_state, source, target) = (state.clone(), from.clone(), root.join("paused"));
        let worker = std::thread::spawn(move || {
            let _apartment = crate::shell::Apartment::new()?;
            let dialog = Dialog::new(
                2,
                "Copying",
                String::new(),
                String::new(),
                worker_state,
                |_| {},
            );
            let operation = crate::shell::Operation::Copy {
                paths: vec![source.to_string_lossy().into_owned()],
                destination: target.to_string_lossy().into_owned(),
                moving: false,
            };
            crate::shell::operate_with_dialog(operation, HWND::default(), Some(dialog))
        });
        std::thread::sleep(Duration::from_millis(1500));
        assert!(!worker.is_finished(), "a paused copy waits");
        assert!(copied("paused/from") < FILES);
        state.store(STATE_RUNNING, Ordering::Relaxed);
        worker.join().unwrap()?;
        assert_eq!(copied("paused/from"), FILES);
        std::fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn operations_progress_dialog_reports_status_and_emits_updates() -> windows_core::Result<()> {
        let state = Arc::new(AtomicU8::new(STATE_RUNNING));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = seen.clone();
        let dlg = Dialog::new(
            7,
            "Copying",
            "Left".into(),
            "Right".into(),
            state.clone(),
            move |snap| sink.lock().unwrap().push(snap),
        );
        // SAFETY: exercising our own COM object directly on this thread.
        unsafe {
            assert_eq!(dlg.GetOperationStatus()?, PDOPS_RUNNING);
            state.store(STATE_CANCELLED, Ordering::Relaxed);
            assert_eq!(dlg.GetOperationStatus()?, PDOPS_CANCELLED);
            dlg.UpdateProgress(50, 100, 1024, 2048, 1, 2)?;
        }
        let snaps = seen.lock().unwrap();
        assert_eq!(snaps.len(), 1);
        assert_eq!(
            (snaps[0].id, snaps[0].done_bytes, snaps[0].total_bytes),
            (7, 1024, 2048)
        );
        Ok(())
    }
}
