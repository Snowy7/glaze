//! The one worker that talks to Windows, in the order the person did things. A change that still
//! waits when the same control moves again is replaced, so a dragged slider never runs behind.
use crate::{
    app::{App, Message},
    pages::{self, Page},
};
use glaze_app::{Handle, Working};
use glaze_bars::wake::Waker;
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex, PoisonError,
        mpsc::{self, Sender},
    },
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};

type Job = (Box<dyn FnOnce() + Send>, Working);

pub struct Lane {
    order: Sender<String>,
    waiting: Arc<Mutex<HashMap<String, Job>>>,
}

/// COM for this thread, for its whole life.
pub fn com() {
    // SAFETY: plain per-thread initialization; a thread that has it already keeps it.
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
}

impl Lane {
    pub fn new() -> Self {
        let (order, jobs) = mpsc::channel::<String>();
        let waiting: Arc<Mutex<HashMap<String, Job>>> = Arc::default();
        let work = waiting.clone();
        let started = std::thread::Builder::new().name("settings".into()).spawn(move || {
            com();
            for key in jobs {
                let job = work.lock().unwrap_or_else(PoisonError::into_inner).remove(&key);
                if let Some((run, _working)) = job {
                    run();
                }
            }
        });
        if let Err(error) = started {
            log::error!("starting the settings worker: {error}");
        }
        Self { order, waiting }
    }

    pub fn push<T: Send + 'static>(&self, handle: &Handle<T>, key: String, run: impl FnOnce() + Send + 'static) {
        let job: Job = (Box::new(run), handle.working());
        let waits = self.waiting.lock().unwrap_or_else(PoisonError::into_inner).insert(key.clone(), job).is_some();
        if !waits && self.order.send(key).is_err() {
            log::error!("the settings worker has stopped");
        }
    }
}

/// Wakes the page when what it shows changes outside of this window. It lives as long as
/// something holds the waker.
pub fn waker(handle: &Handle<Message>, page: Page) -> Waker {
    let (tell, told) = mpsc::channel();
    let handle = handle.clone();
    let started = std::thread::Builder::new().name("settings-watch".into()).spawn(move || {
        while told.recv().is_ok() {
            // A dragged slider elsewhere says so many times a second.
            std::thread::sleep(std::time::Duration::from_millis(60));
            while told.try_recv().is_ok() {}
            handle.send(Box::new(move |app: &mut App| {
                if app.page == page {
                    pages::load(app);
                }
            }));
        }
    });
    if let Err(error) = started {
        log::error!("watching for changes: {error}");
    }
    Waker::new(tell, 0)
}
