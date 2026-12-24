//! One snapshot on entry or F5. Count private commit, not the shared working set.
use anyhow::Result;
use serde::Serialize;
use windows::{
    Win32::{
        Foundation::{CloseHandle, ERROR_NO_MORE_FILES, FILETIME, HANDLE},
        Storage::Packaging::Appx::GetPackageFamilyName,
        System::{
            Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS},
            ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
            RemoteDesktop::ProcessIdToSessionId,
            Threading::{GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION},
        },
    },
    core::PWSTR,
};

#[derive(Clone, Copy, Default, Serialize)]
pub struct Cost {
    pub processes: usize,
    pub private_bytes: u64,
    pub cpu_seconds: f64,
    pub incomplete: bool,
}

impl Cost {
    pub fn summary(self) -> String {
        if self.processes == 0 {
            return "Not running".into();
        }
        if self.incomplete {
            return "Running · some counts unavailable".into();
        }
        let time = match self.cpu_seconds {
            s if s < 60. => format!("{s:.0} s"),
            s if s < 3600. => format!("{:.0} min", s / 60.),
            s => format!("{:.1} h", s / 3600.),
        };
        format!("{} · {time} of processor time", glaze_app::files::size(self.private_bytes))
    }
}

struct Owned(HANDLE);
impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: owned handles are closed exactly once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

struct Process {
    file: String,
    family: String,
    counts: Option<(u64, f64)>,
}

fn seconds(time: FILETIME) -> f64 {
    ((u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)) as f64 / 10_000_000.
}

fn process(entry: &PROCESSENTRY32W) -> Process {
    let mut item = Process {
        file: super::super::wide(&entry.szExeFile).to_ascii_lowercase(),
        family: String::new(),
        counts: None,
    };
    // SAFETY: read-only handle and local buffers, with lengths supplied in the API's units.
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, entry.th32ProcessID) else { return item };
        let handle = Owned(handle);
        let mut family = [0; 128];
        let mut len = family.len() as u32;
        if GetPackageFamilyName(handle.0, &mut len, Some(PWSTR(family.as_mut_ptr()))).is_ok() {
            item.family = super::super::wide(&family);
        }
        let mut mem = PROCESS_MEMORY_COUNTERS_EX { cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32, ..Default::default() };
        let [mut born, mut end, mut kernel, mut user] = [FILETIME::default(); 4];
        if GetProcessMemoryInfo(handle.0, (&raw mut mem).cast(), mem.cb).is_ok()
            && GetProcessTimes(handle.0, &mut born, &mut end, &mut kernel, &mut user).is_ok()
        {
            item.counts = Some((mem.PrivateUsage as u64, seconds(kernel) + seconds(user)));
        }
    }
    item
}

pub struct Snapshot(Vec<Process>);

impl Snapshot {
    pub fn read() -> Result<Self> {
        let mut rows = Vec::new();
        // SAFETY: entries are copied before advancing and the snapshot outlives enumeration.
        unsafe {
            let mut session = 0;
            ProcessIdToSessionId(std::process::id(), &mut session)?;
            let snap = Owned(CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)?);
            let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            Process32FirstW(snap.0, &mut entry)?;
            loop {
                let mut other = 0;
                if ProcessIdToSessionId(entry.th32ProcessID, &mut other).is_ok() && other == session {
                    rows.push(process(&entry));
                }
                if let Err(e) = Process32NextW(snap.0, &mut entry) {
                    if e.code() != ERROR_NO_MORE_FILES.to_hresult() {
                        return Err(e.into());
                    }
                    break;
                }
            }
        }
        Ok(Self(rows))
    }

    pub fn cost(&self, family: &str, files: &[&str]) -> Cost {
        let mut sum = Cost::default();
        for p in &self.0 {
            if (!family.is_empty() && family.eq_ignore_ascii_case(&p.family)) || files.contains(&p.file.as_str()) {
                sum.processes += 1;
                if let Some((bytes, seconds)) = p.counts {
                    sum.private_bytes += bytes;
                    sum.cpu_seconds += seconds;
                } else {
                    sum.incomplete = true;
                }
            }
        }
        sum
    }
}
