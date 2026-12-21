//! Native event-driven watcher for Steam registry keys (`RunningAppID`, `SteamPath`) and
//! game library manifest directories. Sleeps on `WaitForMultipleObjects(..., INFINITE)` with
//! zero polling timers; coalesces burst manifest writes during downloads.

use std::path::PathBuf;
use std::sync::Arc;
use tokio::sync::Notify;

/// Owns a sleeping watcher thread. Dropping it signals cancellation and joins cleanly.
pub struct Watcher {
    #[cfg(windows)]
    stop: isize,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl Watcher {
    pub fn start(dirs: Vec<PathBuf>, notify: Arc<Notify>) -> Self {
        #[cfg(windows)]
        {
            match spawn_windows(dirs, notify) {
                Ok(w) => w,
                Err(e) => {
                    log::warn!("games watcher unavailable: {e:#}");
                    Self {
                        stop: 0,
                        worker: None,
                    }
                }
            }
        }
        #[cfg(not(windows))]
        {
            let _ = (dirs, notify);
            Self { worker: None }
        }
    }
}

impl Drop for Watcher {
    fn drop(&mut self) {
        #[cfg(windows)]
        if self.stop != 0 {
            use windows::Win32::Foundation::{CloseHandle, HANDLE};
            use windows::Win32::System::Threading::SetEvent;
            // SAFETY: stop event remains valid until after the worker joins below.
            let _ = unsafe { SetEvent(HANDLE(self.stop as *mut _)) };
            if let Some(worker) = self.worker.take() {
                let _ = worker.join();
            }
            // SAFETY: worker has exited, so we own the last reference to the stop event.
            let _ = unsafe { CloseHandle(HANDLE(self.stop as *mut _)) };
            self.stop = 0;
        }
    }
}

#[cfg(windows)]
fn spawn_windows(dirs: Vec<PathBuf>, notify: Arc<Notify>) -> anyhow::Result<Watcher> {
    use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0, WAIT_TIMEOUT};
    use windows::Win32::Storage::FileSystem::{
        FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
        FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification,
    };
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CURRENT_USER, KEY_NOTIFY, REG_NOTIFY_CHANGE_LAST_SET, REG_NOTIFY_CHANGE_NAME,
        RegCloseKey, RegNotifyChangeKeyValue, RegOpenKeyExW,
    };
    use windows::Win32::System::Threading::{
        CreateEventW, INFINITE, WaitForMultipleObjects, WaitForSingleObject,
    };
    use windows::core::{HSTRING, PCWSTR};

    // SAFETY: creates an owned manual-reset stop event.
    let stop_handle = unsafe { CreateEventW(None, true, false, None)? };
    let stop_raw = stop_handle.0 as isize;

    let worker = std::thread::Builder::new()
        .name("games-watch".into())
        .stack_size(256 * 1024)
        .spawn(move || {
            let stop = HANDLE(stop_raw as *mut _);
            let mut handles: Vec<HANDLE> = vec![stop];

            // Optional registry watch on HKCU\Software\Valve\Steam (RunningAppID, SteamPath).
            let subkey: Vec<u16> = r"Software\Valve\Steam".encode_utf16().chain([0]).collect();
            let mut reg_key = HKEY::default();
            // SAFETY: valid UTF-16 subkey and output handle.
            let has_reg_key = unsafe {
                RegOpenKeyExW(
                    HKEY_CURRENT_USER,
                    PCWSTR(subkey.as_ptr()),
                    Some(0),
                    KEY_NOTIFY,
                    &mut reg_key,
                )
                .is_ok()
            };
            let reg_event = if has_reg_key {
                // SAFETY: auto-reset event used exclusively by this thread.
                unsafe { CreateEventW(None, false, false, None).ok() }
            } else {
                None
            };
            let arm_registry = |ev: HANDLE| -> bool {
                // SAFETY: `reg_key` and `ev` stay live for the lifetime of this worker.
                unsafe {
                    RegNotifyChangeKeyValue(
                        reg_key,
                        false,
                        REG_NOTIFY_CHANGE_LAST_SET | REG_NOTIFY_CHANGE_NAME,
                        Some(ev),
                        true,
                    )
                    .is_ok()
                }
            };
            let mut reg_index = None;
            if let Some(ev) = reg_event
                && arm_registry(ev)
            {
                reg_index = Some(handles.len());
                handles.push(ev);
            }

            // Directory change notifications (bounded well under MAXIMUM_WAIT_OBJECTS = 64).
            let mut dir_handles = Vec::new();
            for dir in dirs.into_iter().take(48) {
                if !dir.is_dir() {
                    continue;
                }
                // SAFETY: valid HSTRING directory path; handle closed on exit.
                let res = unsafe {
                    FindFirstChangeNotificationW(
                        &HSTRING::from(dir.as_os_str()),
                        false,
                        FILE_NOTIFY_CHANGE_FILE_NAME
                            | FILE_NOTIFY_CHANGE_LAST_WRITE
                            | FILE_NOTIFY_CHANGE_SIZE,
                    )
                };
                if let Ok(h) = res {
                    dir_handles.push((handles.len(), h));
                    handles.push(h);
                }
            }

            // Sleep until stopped or a real registry/directory change arrives.
            loop {
                // SAFETY: every handle in `handles` is valid until cleanup below.
                let waited = unsafe { WaitForMultipleObjects(&handles, false, INFINITE) };
                let Some(index) = waited.0.checked_sub(WAIT_OBJECT_0.0).map(|i| i as usize) else {
                    break;
                };
                if index == 0 || index >= handles.len() {
                    break;
                }
                // Rearm the signalled handle immediately so writes during coalescing are kept.
                if reg_index == Some(index) {
                    if let Some(ev) = reg_event
                        && !arm_registry(ev)
                    {
                        break;
                    }
                } else if let Some(&(_, h)) = dir_handles.iter().find(|&&(i, _)| i == index) {
                    // SAFETY: valid change notification handle.
                    let _ = unsafe { FindNextChangeNotification(h) };
                }

                // Coalesce burst manifest writes (e.g., during Steam downloads) while still
                // waking immediately if stop is signalled.
                // SAFETY: `stop` stays live until after this thread returns.
                if unsafe { WaitForSingleObject(stop, 250) } != WAIT_TIMEOUT {
                    break;
                }
                notify.notify_one();
            }

            for (_, h) in dir_handles {
                // SAFETY: closes each directory notification handle once.
                let _ = unsafe { FindCloseChangeNotification(h) };
            }
            if let Some(ev) = reg_event {
                // SAFETY: closes the registry notification event once.
                let _ = unsafe { CloseHandle(ev) };
            }
            if has_reg_key {
                // SAFETY: closes the opened registry key once.
                let _ = unsafe { RegCloseKey(reg_key) };
            }
        })
        .inspect_err(|_| {
            // SAFETY: thread failed to spawn; release stop event immediately.
            let _ = unsafe { CloseHandle(stop_handle) };
        })?;

    Ok(Watcher {
        stop: stop_raw,
        worker: Some(worker),
    })
}
