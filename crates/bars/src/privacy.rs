//! Which apps use the camera or the microphone right now, from the record Windows keeps for its
//! own privacy sign: `CapabilityAccessManager\ConsentStore\{webcam,microphone}`, one key per app
//! with when it last started and stopped. A stop of zero means it is still going.

use windows::Win32::Foundation::{ERROR_SUCCESS, HANDLE};
use windows::Win32::System::Registry::{
    HKEY, KEY_READ, REG_VALUE_TYPE, RRF_RT_REG_QWORD, RegCloseKey, RegEnumKeyExW, RegGetValueW,
    RegOpenKeyExW,
};
use windows::core::{HSTRING, PCWSTR, PWSTR, w};

use crate::key_watch::KeyWatch;

const STORE: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore");
/// Desktop programs, by path, are one level further down.
const DESKTOP: &str = "NonPackaged";

/// An app that watches or listens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InUse {
    pub app: String,
    pub camera: bool,
    pub microphone: bool,
}

pub struct Privacy(KeyWatch);

impl Privacy {
    pub fn watch() -> Option<Self> {
        KeyWatch::open(STORE)
            .inspect_err(|e| log::info!("not watching the camera and microphone: {e}"))
            .ok()
            .map(Self)
    }

    pub fn event(&self) -> HANDLE {
        self.0.event()
    }

    /// Re-arm before dispatching a background read so changes during it are retained.
    pub fn rearm(&self) {
        self.0.rearm();
    }

    /// The event fired: watch again and read.
    pub fn changed(&self) -> Vec<InUse> {
        self.0.rearm();
        self.read()
    }

    pub fn read(&self) -> Vec<InUse> {
        let mut found: Vec<InUse> = Vec::new();
        for (device, camera) in [("webcam", true), ("microphone", false)] {
            for app in busy(self.0.key(), device) {
                let known = found.iter().position(|use_| use_.app == app).unwrap_or_else(|| {
                    found.push(InUse { app, camera: false, microphone: false });
                    found.len() - 1
                });
                if camera {
                    found[known].camera = true;
                } else {
                    found[known].microphone = true;
                }
            }
        }
        found
    }
}

/// The apps that use `device` now, by name.
fn busy(store: HKEY, device: &str) -> Vec<String> {
    let mut apps = Vec::new();
    for key in children(store, device) {
        if key == DESKTOP {
            let folder = format!(r"{device}\{DESKTOP}");
            apps.extend(
                children(store, &folder)
                    .into_iter()
                    .filter(|app| in_use(store, &format!(r"{folder}\{app}")))
                    .map(|app| name(&app)),
            );
        } else if in_use(store, &format!(r"{device}\{key}")) {
            apps.push(name(&key));
        }
    }
    apps
}

/// `C:#Program Files#Zoom#Zoom.exe` is Zoom, `Microsoft.WindowsCamera_8wekyb3d8bbwe` is
/// WindowsCamera.
pub fn name(key: &str) -> String {
    if let Some(file) = key.rsplit('#').next().filter(|_| key.contains('#')) {
        let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
        let mut letters = stem.chars();
        return letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect());
    }
    let package = key.split('_').next().unwrap_or(key);
    package.rsplit('.').next().unwrap_or(package).to_owned()
}

fn children(store: HKEY, path: &str) -> Vec<String> {
    let mut names = Vec::new();
    let path = HSTRING::from(path);
    // SAFETY: a key opened and closed here; the buffer holds the longest key name Windows allows.
    unsafe {
        let mut key = HKEY::default();
        if RegOpenKeyExW(store, &path, None, KEY_READ, &mut key) != ERROR_SUCCESS {
            return names;
        }
        let mut buffer = [0u16; 256];
        for index in 0.. {
            let mut len = buffer.len() as u32;
            let done = RegEnumKeyExW(key, index, Some(PWSTR(buffer.as_mut_ptr())), &mut len, None, None, None, None);
            if done != ERROR_SUCCESS {
                break;
            }
            names.push(String::from_utf16_lossy(&buffer[..len as usize]));
        }
        let _ = RegCloseKey(key);
    }
    names
}

fn in_use(store: HKEY, path: &str) -> bool {
    let time = |value: PCWSTR| {
        let (mut time, mut size, mut kind) = (0u64, size_of::<u64>() as u32, REG_VALUE_TYPE::default());
        // SAFETY: the out-pointers outlive the call and `size` is the buffer's.
        unsafe {
            RegGetValueW(
                store,
                &HSTRING::from(path),
                value,
                RRF_RT_REG_QWORD,
                Some(&mut kind),
                Some((&raw mut time).cast()),
                Some(&mut size),
            )
        }
        .ok()
        .ok()
        .map(|()| time)
    };
    time(w!("LastUsedTimeStop")) == Some(0) && time(w!("LastUsedTimeStart")).is_some_and(|start| start > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_are_called_by_their_own_name() {
        assert_eq!(name("C:#Program Files#Zoom#bin#Zoom.exe"), "Zoom");
        assert_eq!(name("D:#Apps#obs64.exe"), "Obs64");
        assert_eq!(name("Microsoft.WindowsCamera_8wekyb3d8bbwe"), "WindowsCamera");
    }
}
