//! Fetches what the wallpapers in use still need: Setup leaves their big files out
//! (`glaze_theme::media`). The worker sleeps until the settings name another wallpaper.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

use glaze_config::Config;
use glaze_theme::media;

pub struct Fetcher {
    wishes: Option<Sender<Vec<String>>>,
    worker: Option<JoinHandle<()>>,
}

impl Fetcher {
    pub fn new(config: &Config) -> Self {
        let (wishes, asked) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            media::clean();
            run(&asked, find, |dir, wanted| media::get(dir, wanted), pause);
        });
        let fetcher = Self {
            wishes: Some(wishes),
            worker: Some(worker),
        };
        fetcher.follow(config);
        fetcher
    }

    pub fn follow(&self, config: &Config) {
        let names = if config.wallpaper_enabled {
            std::iter::once(&config.theme)
                .chain(config.display_themes.values())
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        if self
            .wishes
            .as_ref()
            .is_some_and(|wishes| wishes.send(names).is_err())
        {
            log::warn!("the wallpaper downloads stopped");
        }
    }
}

impl Drop for Fetcher {
    fn drop(&mut self) {
        // It also ends a download, which starts over next time.
        self.wishes = None;
        if let Some(worker) = self.worker.take() {
            crate::finish_worker(worker, Duration::from_millis(600));
        }
    }
}

/// The folder of a wallpaper that still needs files.
fn find(name: &str) -> Option<PathBuf> {
    glaze_theme::locate(Some(name))
        .ok()
        .filter(|dir| !media::missing(dir).is_empty())
}

/// How long to wait after the `failed`th failure in a row: a PC that just started is often online
/// a little later, and one without a connection shouldn't be woken all day.
fn pause(failed: u32) -> Duration {
    Duration::from_secs(if failed <= 10 { 20 } else { 5 * 60 })
}

fn run(
    asked: &Receiver<Vec<String>>,
    find: impl Fn(&str) -> Option<PathBuf>,
    get: impl Fn(&std::path::Path, &mut dyn FnMut() -> bool) -> anyhow::Result<()>,
    pause: impl Fn(u32) -> Duration,
) {
    let Ok(mut names) = asked.recv() else { return };
    let mut failed = 0;
    loop {
        for newer in asked.try_iter() {
            names = newer;
        }
        let Some((name, dir)) = names
            .iter()
            .find_map(|name| Some((name.clone(), find(name)?)))
        else {
            failed = 0;
            match asked.recv() {
                Ok(newer) => names = newer,
                Err(_) => return,
            }
            continue;
        };
        let mut over = false;
        let result = get(&dir, &mut || {
            match asked.try_recv() {
                Ok(newer) => names = newer,
                Err(mpsc::TryRecvError::Disconnected) => over = true,
                Err(mpsc::TryRecvError::Empty) => {}
            }
            !over && names.contains(&name)
        });
        match result {
            _ if over => return,
            Ok(()) => {
                failed = 0;
                log::info!("got the files of {name}");
            }
            // Another wallpaper was chosen meanwhile.
            Err(_) if !names.contains(&name) => {}
            Err(error) => {
                failed += 1;
                log::warn!("getting the files of {name}: {error:#}");
                match asked.recv_timeout(pause(failed)) {
                    Ok(newer) => (names, failed) = (newer, 0),
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// Runs the worker over `wishes`, all sent before it starts. `get` gets the number of the
    /// call; the wallpaper is complete once it succeeds.
    fn fetched(
        wishes: &[&[&str]],
        get: impl Fn(usize, &Sender<Vec<String>>, &mut dyn FnMut() -> bool) -> bool,
    ) -> Vec<String> {
        let (send, asked) = mpsc::channel();
        for names in wishes {
            send.send(names.iter().map(|&name| name.into()).collect())
                .unwrap();
        }
        let send = RefCell::new(Some(send));
        let (tried, have) = (
            RefCell::new(Vec::new()),
            RefCell::new(vec!["here".to_owned()]),
        );
        run(
            &asked,
            |name| {
                let missing = !have.borrow().iter().any(|have| have == name);
                // Nothing left to do ends the test, as quitting does.
                missing.then(|| name.into()).or_else(|| {
                    send.borrow_mut().take_if(|_| tried.borrow().len() > 1);
                    None
                })
            },
            |dir, wanted| {
                let name = dir.display().to_string();
                let n = tried.borrow().len();
                tried.borrow_mut().push(name.clone());
                let sender = send.borrow().clone().unwrap();
                anyhow::ensure!(get(n, &sender, wanted), "no connection");
                have.borrow_mut().push(name);
                Ok(())
            },
            |_| Duration::ZERO,
        );
        tried.into_inner()
    }

    #[test]
    fn it_gets_every_wallpaper_in_use_and_only_those() {
        assert_eq!(
            fetched(
                &[&["old"], &["here", "sea", "city"]],
                |_, _, wanted| wanted()
            ),
            ["sea", "city"]
        );
    }

    #[test]
    fn it_tries_again_and_goes_with_the_last_choice() {
        assert_eq!(
            fetched(&[&["sea"]], |n, _, wanted| n == 1 && wanted()),
            ["sea", "sea"]
        );
        let changed_mind =
            |n: usize, send: &Sender<Vec<String>>, wanted: &mut dyn FnMut() -> bool| {
                if n == 0 {
                    send.send(vec!["city".into()]).unwrap();
                }
                wanted()
            };
        assert_eq!(fetched(&[&["sea"]], changed_mind), ["sea", "city"]);
    }
}
