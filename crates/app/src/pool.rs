//! A few threads for many small jobs, newest first: what the person looks at now matters more
//! than what they scrolled past.
use crate::{Handle, Working};
use std::sync::{Arc, Condvar, Mutex};

struct Shared<J> {
    waiting: Mutex<Waiting<J>>,
    ready: Condvar,
}
struct Waiting<J> {
    jobs: Vec<(J, Working)>,
    closed: bool,
}

/// Named worker threads that sleep until there is a job, and end with the pool.
pub struct Pool<J> {
    shared: Arc<Shared<J>>,
    working: Box<dyn Fn() -> Working>,
}
impl<J: Send + 'static> Pool<J> {
    /// `threads` workers that each `run` one job at a time and report through the handle.
    pub fn new<T: Send + 'static>(
        handle: &Handle<T>,
        name: &str,
        threads: usize,
        run: impl Fn(J, &Handle<T>) + Send + Sync + 'static,
    ) -> Self {
        let shared = Arc::new(Shared {
            waiting: Mutex::new(Waiting {
                jobs: Vec::new(),
                closed: false,
            }),
            ready: Condvar::new(),
        });
        let run = Arc::new(run);
        for _ in 0..threads {
            let (shared, run, handle) = (shared.clone(), run.clone(), handle.clone());
            let started = std::thread::Builder::new().name(name.into()).spawn(move || {
                while let Some((job, _working)) = shared.next() {
                    run(job, &handle);
                }
            });
            if let Err(error) = started {
                log::error!("starting {name}: {error}");
            }
        }
        let handle = handle.clone();
        Self {
            shared,
            working: Box::new(move || handle.working()),
        }
    }
    /// Queues a job ahead of those already waiting.
    pub fn push(&self, job: J) {
        let working = (self.working)();
        self.shared.waiting.lock().unwrap().jobs.push((job, working));
        self.shared.ready.notify_one();
    }
    /// Forgets all but the newest `count` waiting jobs, and says which.
    pub fn keep(&self, count: usize) -> Vec<J> {
        let mut waiting = self.shared.waiting.lock().unwrap();
        let old = waiting.jobs.len().saturating_sub(count);
        waiting.jobs.drain(..old).map(|(job, _)| job).collect()
    }
}
impl<J> Drop for Pool<J> {
    fn drop(&mut self) {
        let mut waiting = self.shared.waiting.lock().unwrap();
        waiting.closed = true;
        waiting.jobs.clear();
        self.shared.ready.notify_all();
    }
}
impl<J> Shared<J> {
    fn next(&self) -> Option<(J, Working)> {
        let mut waiting = self.waiting.lock().unwrap();
        loop {
            if waiting.closed {
                return None;
            }
            if let Some(job) = waiting.jobs.pop() {
                return Some(job);
            }
            waiting = self.ready.wait(waiting).unwrap();
        }
    }
}
