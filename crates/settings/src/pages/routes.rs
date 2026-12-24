//! Per-app device preferences. Only the Windows 11 layout identified by EarTrumpet
//! is supported. Unknown builds and failed reads leave the regular mixer alone.
use crate::{app::App, reg::{self, Hive}, ui};
use anyhow::{Context, Result, ensure};
use glaze_bars::{apps::file_stem, flyouts::mixer::Device, icons::version_description};
use serde_json::{Value, json};
use std::{collections::BTreeSet, ffi::c_void, os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle}};
use windows::{
    Win32::{
        Foundation::{FILETIME, HANDLE, S_FALSE},
        Media::Audio::*,
        System::{
            Com::{CLSCTX_ALL, CoCreateInstance},
            Threading::{GetProcessTimes, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
            WinRT::RoGetActivationFactory,
        },
    },
    core::{GUID, HRESULT, HSTRING, IInspectable_Vtbl, IUnknown, Interface, PWSTR, Ref},
};

#[repr(transparent)]
#[derive(Clone)]
struct Factory(IUnknown);

#[repr(C)]
struct Methods {
    base: IInspectable_Vtbl,
    unused: [usize; 19],
    set: unsafe extern "system" fn(*mut c_void, u32, EDataFlow, ERole, Ref<'_, HSTRING>) -> HRESULT,
    get: unsafe extern "system" fn(*mut c_void, u32, EDataFlow, ERole, *mut HSTRING) -> HRESULT,
}

// SAFETY: transparent COM pointer, with the 21H2 IAudioPolicyConfigFactory IID and slots.
// https://github.com/File-New-Project/EarTrumpet/tree/0e647c0fd44654bbff47973d7a4c51f9a1b53bac/EarTrumpet/Interop/MMDeviceAPI
unsafe impl Interface for Factory {
    type Vtable = Methods;
    const IID: GUID = GUID::from_u128(0xab3d4648_e242_459f_b02f_541c70306324);
}

impl Factory {
    fn open() -> Option<Self> {
        let build = reg::text(Hive::Machine, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "CurrentBuild")?;
        match build.as_str() {
            "22000" | "22621" | "22631" | "26100" | "26200" | "26300" => {}
            _ => return None,
        }
        // SAFETY: only request the exact supported interface. No downlevel fallback.
        unsafe { RoGetActivationFactory(&HSTRING::from("Windows.Media.Internal.AudioPolicyConfig")).ok() }
    }

    fn get(&self, pid: u32, flow: EDataFlow, role: ERole) -> windows::core::Result<HSTRING> {
        let mut raw = HSTRING::new();
        // SAFETY: Windows returns an owned HSTRING or null for the system default.
        unsafe { (self.vtable().get)(self.as_raw(), pid, flow, role, &mut raw).ok()?; }
        Ok(raw)
    }

    fn set(&self, pid: u32, flow: EDataFlow, role: ERole, device: &HSTRING) -> windows::core::Result<()> {
        // SAFETY: borrowed HSTRING, from a freshly enumerated endpoint or the null default.
        unsafe { (self.vtable().set)(self.as_raw(), pid, flow, role, device.into()).ok() }
    }
}

const FLOWS: [EDataFlow; 2] = [eRender, eCapture];
const LABELS: [&str; 2] = ["Output", "Microphone"];
const DEFAULT: &str = "Default";
const PREFIX: &str = r"\\?\SWD#MMDEVAPI#";
const SUFFIX: [&str; 2] = ["#{e6327cad-dcec-4949-ae8a-991e976a79d2}", "#{2eef81be-33fa-4800-9670-1cd474972c3f}"];

fn endpoint(at: usize, id: &str) -> HSTRING {
    if id == DEFAULT { HSTRING::new() } else { HSTRING::from(format!("{PREFIX}{id}{}", SUFFIX[at])) }
}

fn preference(at: usize, raw: &HSTRING) -> Option<String> {
    if raw.is_empty() {
        return Some(DEFAULT.into());
    }
    Some(raw.to_string().strip_prefix(PREFIX)?.strip_suffix(SUFFIX[at])?.to_owned())
}

fn process(pid: u32) -> Option<(OwnedHandle, u64)> {
    // SAFETY: take ownership of one query-only handle and keep it through the operation.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let owned = OwnedHandle::from_raw_handle(h.0);
        let mut created = FILETIME::default();
        let mut exited = FILETIME::default();
        GetProcessTimes(h, &mut created, &mut exited, &mut FILETIME::default(), &mut FILETIME::default()).ok()?;
        if exited.dwHighDateTime != 0 || exited.dwLowDateTime != 0 { return None; }
        Some((owned, (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime)))
    }
}

fn sessions(device: &IMMDevice, pids: &mut BTreeSet<u32>) -> windows::core::Result<()> {
    // SAFETY: enumerate live sessions in the worker's COM apartment. No stream is opened.
    unsafe {
        let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
        let list = manager.GetSessionEnumerator()?;
        for i in 0..list.GetCount()? {
            let Ok(control) = list.GetSession(i).and_then(|s| s.cast::<IAudioSessionControl2>()) else { continue };
            if control.IsSystemSoundsSession() == S_FALSE
                && control.GetState().is_ok_and(|state| state != AudioSessionStateExpired)
                && let Ok(pid) = control.GetProcessId()
                && pid != 0
            {
                pids.insert(pid);
            }
        }
    }
    Ok(())
}

#[derive(Clone)]
pub struct Route {
    pid: u32,
    created: u64,
    name: String,
    at: usize,
    pub current: String,
}

pub fn read(devices: [&[Device]; 2]) -> Vec<Route> {
    let Some(factory) = Factory::open() else { return vec![] };
    let mut pids = BTreeSet::new();
    // SAFETY: COM is initialized and the endpoint strings outlive GetDevice.
    unsafe {
        let Ok(audio): windows::core::Result<IMMDeviceEnumerator> = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
            else { return vec![] };
        for device in devices.into_iter().flatten() {
            if let Ok(endpoint) = audio.GetDevice(&HSTRING::from(&device.id)) {
                let _ = sessions(&endpoint, &mut pids);
            }
        }
    }
    let mut rows = Vec::new();
    for pid in pids {
        let Some((handle, created)) = process(pid) else { continue };
        let mut path = [0; 1024];
        let mut len = path.len() as u32;
        // SAFETY: process is still held, and len is measured in UTF-16 units.
        if unsafe { QueryFullProcessImageNameW(HANDLE(handle.as_raw_handle()), PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()), &mut len) }.is_err() { continue; }
        let path = String::from_utf16_lossy(&path[..len as usize]);
        let name = version_description(&path).unwrap_or_else(|| file_stem(&path));
        for (at, flow) in FLOWS.into_iter().enumerate() {
            if let Ok(raw) = factory.get(pid, flow, eMultimedia)
                && let Some(current) = preference(at, &raw)
                && (!devices[at].is_empty() || current != DEFAULT)
            {
                rows.push(Route { pid, created, name: name.clone(), at, current });
            }
        }
    }
    rows.sort_by_cached_key(|row| row.name.to_lowercase());
    rows
}

impl Route {
    pub fn id(&self) -> String {
        format!("audio/{}/{}/{}", self.pid, self.created, self.at)
    }

    pub fn setting(&self, devices: [&[Device]; 2]) -> Value {
        let mut choices = vec![json!({"id":DEFAULT, "name":DEFAULT})];
        choices.extend(devices[self.at].iter().map(|dev| json!({"id":dev.id, "name":dev.name})));
        json!({"id":self.id(), "name":self.name, "page":"Sound", "device":LABELS[self.at],
            "value":self.current, "choices":choices})
    }

    pub fn change(&self, id: &str, devices: [&[Device]; 2]) -> Result<()> {
        ensure!(id == DEFAULT || devices[self.at].iter().any(|d| d.id == id), "Choose an available device or Default.");
        let factory = Factory::open().context("App audio settings are unavailable.")?;
        let (_handle, created) = process(self.pid).context("This app has closed.")?;
        ensure!(created == self.created, "This app has restarted. Refresh first.");
        let flow = FLOWS[self.at];
        let old = factory.get(self.pid, flow, eMultimedia)?;
        ensure!(preference(self.at, &old).as_ref() == Some(&self.current), "The device changed. Refresh first.");
        let device = endpoint(self.at, id);
        // Match the two ordinary mixer roles. Leave the dedicated calls role alone.
        factory.set(self.pid, flow, eMultimedia, &device)?;
        if let Err(e) = factory.set(self.pid, flow, eConsole, &device) {
            factory.set(self.pid, flow, eMultimedia, &old)?;
            return Err(e.into());
        }
        ensure!(factory.get(self.pid, flow, eMultimedia)? == device, "Windows didn’t keep this device.");
        Ok(())
    }

    /// Whether a mixer session, by its identifier, belongs to this app.
    pub fn owns(&self, session: &str) -> bool {
        session.rsplit_once("%b").and_then(|(_, pid)| pid.parse().ok()) == Some(self.pid)
    }

    /// The choice as a row: under its app, which then needs no name again, or by itself.
    pub fn row(&self, app: &App, devices: [&[Device]; 2], under: bool) -> ui::V {
        let mut ids = vec![DEFAULT.to_owned()];
        let mut names = ids.clone();
        for device in devices[self.at] {
            names.push(device.name.clone());
            ids.push(device.id.clone());
        }
        let at = ids.iter().position(|id| *id == self.current).unwrap_or_else(|| {
            names.push("Unavailable".into());
            ids.len()
        });
        let route = self.clone();
        let row = if under { ui::Row::new(LABELS[self.at]) } else { ui::Row::new(self.name.clone()).detail(LABELS[self.at]) };
        row.key(self.id())
            .choice(app, names, at, move |app, at| {
                if let Some(id) = ids.get(at) {
                    super::sound::route(app, route.clone(), id.clone());
                }
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_belongs_to_the_app_whose_process_ends_its_name() {
        let route = Route { pid: 4312, created: 0, name: String::new(), at: 0, current: DEFAULT.into() };
        assert!(route.owns(r"{0.0.0.00000000}.{a}|\Device\HarddiskVolume3\music.exe%b{00000000-0000-0000-0000-000000000000}|1%b4312"));
        assert!(!route.owns(r"{0.0.0.00000000}.{a}|#%b{A9EF3FD9-4240-455E-A4D5-F2B3301887B2}"));
    }
    #[test]
    fn default_is_null_and_input_cannot_be_mistaken_for_output() {
        assert!(endpoint(0, DEFAULT).is_empty());
        assert_eq!(preference(1, &HSTRING::new()).as_deref(), Some(DEFAULT));
        let mic = endpoint(1, "mic");
        assert_eq!(preference(1, &mic).as_deref(), Some("mic"));
        assert!(preference(0, &mic).is_none());
    }
}
