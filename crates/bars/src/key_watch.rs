//! A registry key under `HKEY_CURRENT_USER` whose changes signal an event the main loop waits on.
//! Nothing polls.

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_NOTIFY, KEY_READ, REG_NOTIFY_CHANGE_LAST_SET,
    REG_NOTIFY_CHANGE_NAME, RegCloseKey, RegNotifyChangeKeyValue, RegOpenKeyExW,
};
use windows::Win32::System::Threading::{CreateEventW, ResetEvent};
use windows::core::PCWSTR;

pub struct KeyWatch {
    key: HKEY,
    event: HANDLE,
}

impl KeyWatch {
    /// Watches `path` and everything under it.
    pub fn open(path: PCWSTR) -> windows::core::Result<Self> {
        let mut key = HKEY::default();
        // SAFETY: a plain registry open; the key is owned by the watch from here.
        unsafe {
            RegOpenKeyExW(HKEY_CURRENT_USER, path, None, KEY_READ | KEY_NOTIFY, &mut key).ok()?;
        }
        Self::from_key(key)
    }

    /// Takes ownership of an open notification key.
    pub fn from_key(key: HKEY) -> windows::core::Result<Self> {
        // SAFETY: the owned handles are closed together on drop.
        let event = unsafe {
            CreateEventW(None, true, false, PCWSTR::null()).inspect_err(|_| {
                let _ = RegCloseKey(key);
            })?
        };
        let watch = Self { key, event };
        watch.arm();
        Ok(watch)
    }

    pub fn key(&self) -> HKEY {
        self.key
    }

    /// Signaled when something changed; call [`rearm`](Self::rearm) then, before reading.
    pub fn event(&self) -> HANDLE {
        self.event
    }

    fn arm(&self) {
        // SAFETY: our open key and event; asynchronous, so it returns at once.
        let _ = unsafe {
            RegNotifyChangeKeyValue(
                self.key,
                true,
                REG_NOTIFY_CHANGE_LAST_SET | REG_NOTIFY_CHANGE_NAME,
                Some(self.event),
                true,
            )
        };
    }

    /// The outer message wait must not consume the notification before its owner reads the key.
    /// Reset before rearming, so a change during the read stays signaled for the next pass.
    pub fn rearm(&self) {
        // SAFETY: the event belongs to this watch and stays open through the read.
        let _ = unsafe { ResetEvent(self.event) };
        self.arm();
    }
}

impl Drop for KeyWatch {
    fn drop(&mut self) {
        // SAFETY: handles we opened.
        unsafe {
            let _ = RegCloseKey(self.key);
            let _ = CloseHandle(self.event);
        }
    }
}
