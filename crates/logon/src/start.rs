//! The part Windows starts at sign-in. It starts the desktop in a process of its own, starts it
//! again when it ends, and goes back to Explorer when that keeps happening: whatever goes wrong,
//! the person gets a desktop.

use std::os::windows::io::AsRawHandle;
use std::process::{Child, Command};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use windows::Win32::Foundation::*;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SHIFT};
use windows::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetSystemMetrics, SM_SHUTTINGDOWN};
use windows::core::{PCWSTR, w};

use crate::state::{self, State};

/// Set by the desktop process once the desktop is there.
pub const READY: PCWSTR = w!("Local\\glaze-logon-ready");
/// Set by `glaze-logon --explorer`.
const EXPLORER: PCWSTR = w!("Local\\glaze-logon-explorer");
const ONE: PCWSTR = w!("Local\\glaze-logon");

const WINLOGON: PCWSTR = w!("Software\\Microsoft\\Windows NT\\CurrentVersion\\Winlogon");
const SHELL: PCWSTR = w!("Shell");

/// A desktop that isn't there by then isn't coming.
const APPEARS: Duration = Duration::from_secs(15);
/// A start is trusted after this long; what fails in Windows' own parts fails within a minute.
const LASTS: Duration = Duration::from_secs(120);
const HOUR: Duration = Duration::from_secs(3600);

#[derive(Debug, PartialEq, Eq)]
enum Next {
    Everything,
    /// Settings and other Store apps won't open, all else works.
    WithoutStoreApps,
    Explorer,
}

/// Decides how to go on after the desktop ended.
#[derive(Debug, Default)]
struct Ends {
    /// Starts in a row that didn't last.
    early: u32,
    /// When the others ended, within the last hour.
    late: Vec<Duration>,
}

impl Ends {
    fn next(&self) -> Next {
        match self.early {
            0 => Next::Everything,
            1 => Next::WithoutStoreApps,
            _ => Next::Explorer,
        }
    }

    /// It ended `now`, after it had `run` so long.
    fn ended(&mut self, now: Duration, run: Duration) {
        if run < LASTS {
            self.early += 1;
            return;
        }
        self.late.retain(|at| now - *at < HOUR);
        self.late.push(now);
        if self.late.len() > 3 {
            self.early = 2;
        }
    }
}

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: ours, closed once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn event(name: PCWSTR) -> Result<Handle> {
    // SAFETY: an event that resets itself.
    Ok(Handle(unsafe { CreateEventW(None, false, false, name) }.context("making an event")?))
}

/// Which of these is set or has ended, if one is in time.
fn wait(handles: &[HANDLE], time: Option<Duration>) -> Option<usize> {
    let time = time.map_or(INFINITE, |t| t.as_millis() as u32);
    // SAFETY: open handles.
    let first = unsafe { WaitForMultipleObjects(handles, false, time) }.0;
    (first < handles.len() as u32).then_some(first as usize)
}

/// The whole session: starts the desktop and stays until the person signs out.
pub fn run() -> Result<()> {
    // SAFETY: a mutex held until this process ends.
    let _one = Handle(unsafe { CreateMutexW(None, true, ONE) }?);
    // SAFETY: queries.
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        log::info!("already running for this session");
        return Ok(());
    }
    // SAFETY: a query.
    if !unsafe { GetShellWindow() }.is_invalid() {
        log::info!("a desktop is there already");
        return Ok(());
    }
    // SAFETY: a query.
    if unsafe { GetAsyncKeyState(VK_SHIFT.0 as i32) } < 0 {
        log::info!("Shift is held: Explorer this time");
        let ours = our_value();
        explorer()?;
        if let Some(value) = ours {
            write_value(&value);
        }
        return Ok(());
    }
    let (ready, back) = (event(READY)?, event(EXPLORER)?);
    let begin = Instant::now();
    let mut ends = Ends::default();
    if let State::Tried(n) = state::read() {
        ends.early = n;
    }
    let mut programs_started = false;
    loop {
        let store_apps = match ends.next() {
            Next::Explorer => {
                log::error!("the desktop keeps ending: going back to Explorer");
                state::write(State::WentBack);
                return explorer();
            }
            next => next == Next::Everything,
        };
        state::write(State::Tried(ends.early + 1));
        let start = Instant::now();
        let mut desktop = desktop_process(store_apps)?;
        let process = HANDLE(desktop.as_raw_handle());
        let mut event = wait(&[process, back.0, ready.0], Some(APPEARS));
        if event == Some(2) {
            log::info!("the desktop is there after {} ms, Store apps: {store_apps}", start.elapsed().as_millis());
            if !std::mem::replace(&mut programs_started, true) {
                std::thread::spawn(|| {
                    if let Err(error) = crate::startup::run() {
                        log::warn!("starting the programs that start with Windows: {error:#}");
                    }
                });
            }
            event = wait(&[process, back.0], Some(LASTS));
            if event.is_none() {
                // Without Store apps it stays that way until the next version.
                state::write(State::Tried(ends.early));
                event = wait(&[process, back.0], None);
            }
        }
        // SAFETY: a query.
        if unsafe { GetSystemMetrics(SM_SHUTTINGDOWN) } != 0 {
            return Ok(());
        }
        let _ = desktop.kill();
        let code = desktop.wait().ok().and_then(|s| s.code());
        if event == Some(1) {
            log::info!("asked to go back to Explorer");
            state::write(State::Tried(0));
            return explorer();
        }
        log::error!("the desktop ended after {} s ({:#x})", start.elapsed().as_secs(), code.unwrap_or(0));
        ends.ended(begin.elapsed(), start.elapsed());
    }
}

/// Gives the desktop back to Explorer now and at the next sign-in.
pub fn go_back() -> Result<()> {
    // SAFETY: opened, set and closed here.
    let running = unsafe {
        OpenEventW(EVENT_MODIFY_STATE, false, EXPLORER).map(Handle).is_ok_and(|event| SetEvent(event.0).is_ok())
    };
    if running {
        return wait_for_desktop();
    }
    explorer()
}

fn desktop_process(store_apps: bool) -> Result<Child> {
    let mut command = Command::new(std::env::current_exe()?);
    command.arg("--desktop");
    if !store_apps {
        command.arg("--no-store-apps");
    }
    command.spawn().context("starting the desktop")
}

/// Explorer takes the desktop only when it is the sign-in program, so ours goes first.
fn explorer() -> Result<()> {
    // SAFETY: a value in the person's own part of the registry; the names are literals.
    if our_value().is_some() {
        let _ = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, WINLOGON, SHELL) };
    }
    // SAFETY: a query.
    if !unsafe { GetShellWindow() }.is_invalid() {
        return Ok(());
    }
    let windows = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
    Command::new(std::path::Path::new(&windows).join("explorer.exe")).spawn().context("starting Explorer")?;
    wait_for_desktop()
}

fn wait_for_desktop() -> Result<()> {
    let begin = Instant::now();
    while begin.elapsed() < Duration::from_secs(20) {
        // SAFETY: a query.
        if !unsafe { GetShellWindow() }.is_invalid() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    anyhow::bail!("Explorer showed no desktop")
}

/// The sign-in program, if it is this one.
fn our_value() -> Option<Vec<u16>> {
    let mut text = [0u16; 1024];
    let mut size = size_of_val(&text) as u32;
    // SAFETY: a buffer of the size given.
    let read = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, WINLOGON, SHELL, RRF_RT_REG_SZ, None, Some(text.as_mut_ptr().cast()), Some(&mut size))
    };
    let text = text.get(..size as usize / 2).filter(|_| read.is_ok())?;
    String::from_utf16_lossy(text).to_lowercase().contains("glaze-logon").then(|| text.to_vec())
}

fn write_value(text: &[u16]) {
    // SAFETY: the text with its end, as it was read.
    let written = unsafe {
        RegSetKeyValueW(HKEY_CURRENT_USER, WINLOGON, SHELL, REG_SZ.0, Some(text.as_ptr().cast()), size_of_val(text) as u32)
    };
    if written.is_err() {
        log::warn!("keeping the sign-in program: {written:?}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(seconds: u64) -> Duration {
        Duration::from_secs(seconds)
    }

    #[test]
    fn two_starts_that_do_not_last_lead_to_explorer() {
        let mut ends = Ends::default();
        assert_eq!(ends.next(), Next::Everything);
        ends.ended(s(66), s(66));
        assert_eq!(ends.next(), Next::WithoutStoreApps);
        ends.ended(s(70), s(4));
        assert_eq!(ends.next(), Next::Explorer);
    }

    #[test]
    fn a_desktop_that_lasted_comes_back_but_not_forever() {
        let mut ends = Ends::default();
        for hour in 1..10 {
            ends.ended(s(hour * 4000), s(4000));
            assert_eq!(ends.next(), Next::Everything, "once in more than an hour is no pattern");
        }
        for minutes in [5, 10, 15] {
            assert_eq!(ends.next(), Next::Everything);
            ends.ended(s(36_000 + minutes * 60), s(300));
        }
        assert_eq!(ends.next(), Next::Explorer);
    }
}
