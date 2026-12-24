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
    pid: u32,
    parent: u32,
    born: u64,
    file: String,
    family: String,
    counts: Option<(u64, f64)>,
}

fn seconds(time: FILETIME) -> f64 {
    ((u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)) as f64 / 10_000_000.
}

fn process(entry: &PROCESSENTRY32W) -> Process {
    let mut item = Process {
        pid: entry.th32ProcessID,
        parent: entry.th32ParentProcessID,
        born: 0,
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
            item.born = (u64::from(born.dwHighDateTime) << 32) | u64::from(born.dwLowDateTime);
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
        self.sum(|p| (!family.is_empty() && family.eq_ignore_ascii_case(&p.family)) || files.contains(&p.file.as_str()))
    }

    /// The programs `files` with the WebView2 processes they started, by an unbroken chain.
    /// Require strictly older parents so a reused process id cannot claim a child.
    pub fn with_web_views(&self, files: &[&str]) -> Cost {
        self.sum(|item| {
            let mut p = item;
            while p.file == "msedgewebview2.exe" {
                let Some(parent) = self.0.iter().find(|q| q.pid == p.parent && q.born != 0 && q.born < p.born)
                    else { return false };
                p = parent;
            }
            files.contains(&p.file.as_str())
        })
    }

    fn sum(&self, include: impl Fn(&Process) -> bool) -> Cost {
        let mut sum = Cost::default();
        for p in self.0.iter().filter(|p| include(p)) {
            sum.processes += 1;
            if let Some((bytes, seconds)) = p.counts {
                sum.private_bytes += bytes;
                sum.cpu_seconds += seconds;
            } else {
                sum.incomplete = true;
            }
        }
        sum
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_only_counts_its_own_web_views() {
        let process = |pid, parent, born, file: &str| Process {
            pid, parent, born, file: file.into(), family: String::new(), counts: Some((1, 1.)),
        };
        let web = "msedgewebview2.exe";
        let snapshot = Snapshot(vec![
            process(1, 0, 10, "searchhost.exe"),
            process(2, 1, 11, web),
            process(3, 2, 12, web),
            process(4, 1, 9, web),
            process(5, 0, 8, "other.exe"),
            process(6, 5, 11, web),
            process(7, 1, 12, "browser.exe"),
        ]);
        assert_eq!(snapshot.with_web_views(&["searchhost.exe"]).private_bytes, 3);
    }
}
