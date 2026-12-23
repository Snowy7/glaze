//! One owner for the taskbar journal, Explorer calls and hidden appbar windows.
//! The UI publishes complete layouts, so a burst needs only its last request.
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use anyhow::Result;
use glaze_bars::{
    TaskbarMode,
    appbar::Edge,
    events::{APPBAR, Reservation},
    taskbar::{JournalLease, Taskbar, Wanted},
    wake::Waker,
};
use glaze_desktop::Rect;
use windows::Win32::{
    Foundation::{HANDLE, WAIT_FAILED, WPARAM},
    System::Threading::{CreateEventW, GetCurrentThreadId, INFINITE, SetEvent},
    UI::WindowsAndMessaging::*,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Band {
    pub monitor: Rect,
    pub edge: Edge,
    pub thickness: i32,
}

struct Layout {
    serial: u64,
    explorer: u64,
    wanted: Wanted,
    bands: Vec<Band>,
}

pub(super) struct Applied {
    serial: u64,
    pub grants: Vec<Option<Rect>>,
    pub retry: Option<Instant>,
}

pub(super) struct Owner {
    signal: Arc<OwnedHandle>,
    send: mpsc::Sender<Option<Layout>>,
    results: mpsc::Receiver<Applied>,
    stopped: mpsc::Receiver<()>,
    serial: u64,
    pub explorer: u64,
    bands: Vec<Band>,
    pub wanted: Option<Wanted>,
}

impl Owner {
    pub fn start(wake: Waker) -> Result<Self> {
        // SAFETY: transfer this fresh auto-reset event into one shared owner.
        let signal = Arc::new(unsafe {
            OwnedHandle::from_raw_handle(CreateEventW(None, false, false, None)?.0)
        });
        let event = signal.clone();
        let (send, requests) = mpsc::channel();
        let (reply, results) = mpsc::channel();
        let (done, stopped) = mpsc::channel();
        // SAFETY: the caller owns the UI message queue.
        let ui = unsafe { GetCurrentThreadId() };
        std::thread::Builder::new()
            .name("Explorer bars".into())
            .spawn(move || {
                if let Err(error) = serve(ui, &event, requests, reply, wake) {
                    log::error!("Explorer bars: {error:#}");
                    // SAFETY: fail closed if we could not take ownership or replay the journal.
                    let _ =
                        unsafe { PostThreadMessageW(ui, WM_QUIT, WPARAM(1), Default::default()) };
                }
                let _ = done.send(());
            })?;
        Ok(Self {
            signal,
            send,
            results,
            stopped,
            serial: 0,
            explorer: 0,
            bands: Vec::new(),
            wanted: None,
        })
    }

    pub fn sync(&mut self, wanted: Wanted, bands: impl Iterator<Item = Band> + Clone, force: bool) {
        if !force && self.wanted == Some(wanted) && bands.clone().eq(self.bands.iter().copied()) {
            return;
        }
        self.bands.clear();
        self.bands.extend(bands);
        self.wanted = Some(wanted);
        self.serial += 1;
        self.post(Some(Layout {
            serial: self.serial,
            explorer: self.explorer,
            wanted,
            bands: self.bands.clone(),
        }));
    }

    fn post(&self, request: Option<Layout>) {
        let _ = self.send.send(request);
        // SAFETY: the owner keeps the event alive.
        let _ = unsafe { SetEvent(HANDLE(self.signal.as_raw_handle())) };
    }

    pub fn take(&self) -> Option<Applied> {
        self.results
            .try_iter()
            .last()
            .filter(|r| r.serial == self.serial)
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        self.post(None);
        if self
            .stopped
            .recv_timeout(Duration::from_millis(900))
            .is_err()
        {
            log::warn!("Explorer cleanup timed out; core will replay the journal after exit");
        }
    }
}

fn serve(
    ui: u32,
    event: &OwnedHandle,
    requests: mpsc::Receiver<Option<Layout>>,
    reply: mpsc::Sender<Applied>,
    wake: Waker,
) -> Result<()> {
    // Core may still be giving the taskbar back after a crash, for as long as Explorer hangs.
    let mut waiting = None;
    let _lease = loop {
        if let Some(lease) = JournalLease::try_acquire(Duration::from_secs(1))? {
            break lease;
        }
        waiting = requests.try_iter().last().or(waiting);
        if matches!(waiting, Some(None)) {
            return Ok(());
        }
    };
    let mut taskbar = Taskbar::native()?;
    // The journal keeps the originals, for the next change or for when the taskbar is there.
    if let Err(error) = taskbar.restore() {
        log::warn!("the last run's changes: {error:#}");
    }
    let mut active: Vec<(Band, Reservation)> = Vec::new();
    let mut explorer = 0;
    let mut applied = None;
    let mut failures = 0u32;
    let mut wait_failed = false;
    let handles = [HANDLE(event.as_raw_handle())];
    loop {
        // SAFETY: pump the hidden windows on their creating thread. Only APPBAR is forwarded.
        unsafe {
            if MsgWaitForMultipleObjectsEx(
                Some(&handles),
                INFINITE,
                QS_ALLINPUT,
                MWMO_INPUTAVAILABLE,
            ) == WAIT_FAILED
            {
                wait_failed = true;
                break;
            }
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.hwnd.is_invalid() && msg.message == APPBAR {
                    let _ = PostThreadMessageW(ui, APPBAR, msg.wParam, msg.lParam);
                } else {
                    DispatchMessageW(&msg);
                }
            }
        }
        let Some(request) = requests.try_iter().last().or_else(|| waiting.take()) else {
            continue;
        };
        let Some(layout) = request else { break };
        if explorer != layout.explorer {
            active.clear();
            applied = None;
            explorer = layout.explorer;
            failures = 0;
        }
        let mut retry = None;
        if applied != Some(layout.wanted)
            || (layout.wanted.mode == TaskbarMode::Hide && !glaze_bars::taskbar::hide_visible().1)
        {
            match taskbar.apply(layout.wanted) {
                Ok(()) => applied = Some(layout.wanted),
                Err(error) => {
                    log::warn!("native taskbar: {error:#}");
                    applied = None;
                }
            }
        }
        // Remove obsolete bands before asking Explorer for space. Reuse HWNDs on resize.
        let mut old = std::mem::take(&mut active);
        let kept: Vec<_> = layout
            .bands
            .iter()
            .map(|band| {
                old.iter()
                    .position(|(prev, _)| prev.monitor == band.monitor && prev.edge == band.edge)
                    .map(|i| old.swap_remove(i).1)
            })
            .collect();
        drop(old);
        let mut grants = Vec::new();
        for (band, existing) in layout.bands.into_iter().zip(kept) {
            let mut grant = None;
            if let Some(mut slot) = existing.or_else(|| Reservation::new(band.edge).ok()) {
                grant = slot.try_reserve(band.monitor, band.thickness);
                retry = retry.into_iter().chain(slot.next_repair()).min();
                active.push((band, slot));
            }
            grants.push(grant);
        }
        // Retry transient startup failures, then wait for the next Windows notification.
        if grants.iter().any(Option::is_none) || applied.is_none() {
            if let Some(delay) = [1, 2, 8].get(failures as usize) {
                retry = retry
                    .into_iter()
                    .chain([Instant::now() + Duration::from_secs(*delay)])
                    .min();
                failures += 1;
            }
        } else {
            failures = 0;
        }
        if reply
            .send(Applied {
                serial: layout.serial,
                grants,
                retry,
            })
            .is_err()
        {
            break;
        }
        wake.wake();
    }
    // ABM_REMOVE, DestroyWindow, restore taskbar, release lease, in that order.
    drop(active);
    taskbar.restore()?;
    anyhow::ensure!(!wait_failed, "appbar message wait failed");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn superseded_grants_and_retry_deadlines_never_reach_a_new_layout() {
        // This owner talks to a fake worker, never Explorer.
        let (send, requests) = mpsc::channel();
        let (reply, results) = mpsc::channel();
        let (done, stopped) = mpsc::channel();
        // SAFETY: the owner takes sole ownership of an unnamed test event.
        let signal = Arc::new(unsafe {
            OwnedHandle::from_raw_handle(CreateEventW(None, false, false, None).unwrap().0)
        });
        let mut owner = Owner {
            signal,
            send,
            results,
            stopped,
            serial: 0,
            explorer: 0,
            bands: vec![],
            wanted: None,
        };
        done.send(()).unwrap();
        let mut band = Band {
            monitor: Rect {
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
            },
            edge: Edge::Top,
            thickness: 30,
        };
        owner.sync(Wanted::default(), [band].into_iter(), false);
        let old = requests.try_recv().unwrap().unwrap();
        owner.sync(Wanted::default(), [band].into_iter(), false);
        assert!(requests.try_recv().is_err());
        band.thickness = 60;
        owner.sync(Wanted::default(), [band].into_iter(), false);
        reply
            .send(Applied {
                serial: old.serial,
                grants: vec![None],
                retry: Some(Instant::now()),
            })
            .unwrap();
        assert!(owner.take().is_none());
        let current = requests.try_recv().unwrap().unwrap();
        reply
            .send(Applied {
                serial: current.serial,
                grants: vec![Some(band.monitor)],
                retry: None,
            })
            .unwrap();
        assert_eq!(owner.take().unwrap().grants, [Some(band.monitor)]);
    }
}
