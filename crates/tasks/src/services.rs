use crate::sample::{Id, Owned, ticks};
use anyhow::{Result, ensure};
use std::time::{Duration, Instant};
use windows::{
    Win32::{
        Foundation::*,
        System::{Services::*, SystemInformation::GetSystemTimeAsFileTime, Threading::*},
        UI::{Shell::*, WindowsAndMessaging::SW_SHOWNORMAL},
    },
    core::{HSTRING, PCWSTR, w},
};

#[derive(Clone)]
pub struct Service {
    pub name: String,
    pub title: String,
    pub state: &'static str,
    pub mode: &'static str,
    pub user: String,
    pub dependencies: String,
    pub pid: u32,
    pub as_of: u64,
}
impl Service {
    pub fn hosts(&self, id: Id) -> bool {
        self.pid != 0 && id.0 == self.pid && id.1 > 0 && id.1 <= self.as_of
    }
}
struct Sc(SC_HANDLE);
impl Drop for Sc {
    fn drop(&mut self) {
        // SAFETY: exactly one owner of each manager/service handle.
        unsafe {
            let _ = CloseServiceHandle(self.0);
        }
    }
}

fn config(manager: &Sc, name: &str) -> Option<(&'static str, String, String)> {
    let mut data = [0u64; 1024];
    let p = data.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>();
    // SAFETY: 8 KiB is SCM's maximum config size. Strings are copied before data goes away.
    unsafe {
        let s = Sc(OpenServiceW(manager.0, &HSTRING::from(name), SERVICE_QUERY_CONFIG).ok()?);
        QueryServiceConfigW(s.0, Some(p), 8192, &mut 0).ok()?;
        let mode = match (*p).dwStartType {
            SERVICE_AUTO_START => "Automatic",
            SERVICE_DEMAND_START => "Manual",
            SERVICE_DISABLED => "Disabled",
            _ => "System",
        };
        let mut dependencies = vec![];
        let mut ptr = (*p).lpDependencies;
        while !ptr.is_null() && *ptr.0 != 0 {
            dependencies.push(ptr.to_string().ok()?);
            ptr.0 = ptr.0.add(ptr.len() + 1);
        }
        Some((
            mode,
            (*p).lpServiceStartName.to_string().unwrap_or_default(),
            dependencies.join(", "),
        ))
    }
}
pub fn list(details: bool) -> Result<Vec<Service>> {
    let mut data = vec![0u64; 32768];
    let mut resume = 0;
    let mut rows = Vec::new();
    // SAFETY: SCM returns packed records and strings in this aligned 256 KiB buffer.
    unsafe {
        let as_of = ticks(GetSystemTimeAsFileTime());
        let manager = Sc(OpenSCManagerW(
            None,
            None,
            SC_MANAGER_ENUMERATE_SERVICE | SC_MANAGER_CONNECT,
        )?);
        loop {
            let mut count = 0;
            let buf =
                std::slice::from_raw_parts_mut(data.as_mut_ptr().cast::<u8>(), data.len() * 8);
            let result = EnumServicesStatusExW(
                manager.0,
                SC_ENUM_PROCESS_INFO,
                SERVICE_WIN32,
                SERVICE_STATE_ALL,
                Some(buf),
                &mut 0,
                &mut count,
                Some(&mut resume),
                None,
            );
            if let Err(e) = &result
                && (e.code() != ERROR_MORE_DATA.to_hresult() || count == 0)
            {
                return Err(e.clone().into());
            }
            for item in std::slice::from_raw_parts(
                data.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>(),
                count as usize,
            ) {
                let status = item.ServiceStatusProcess;
                let state = match status.dwCurrentState {
                    SERVICE_RUNNING => "Running",
                    SERVICE_STOPPED => "Stopped",
                    SERVICE_PAUSED => "Paused",
                    SERVICE_START_PENDING => "Starting",
                    SERVICE_STOP_PENDING => "Stopping",
                    _ => "Changing",
                };
                if !details && state != "Running" {
                    continue;
                }
                let name = item.lpServiceName.to_string()?;
                let (mode, user, dependencies) = if details {
                    config(&manager, &name)
                } else {
                    None
                }
                .unwrap_or(("—", String::new(), String::new()));
                rows.push(Service {
                    name,
                    title: item.lpDisplayName.to_string()?,
                    state,
                    mode,
                    dependencies,
                    user,
                    pid: status.dwProcessId,
                    as_of,
                });
            }
            if result.is_ok() {
                break;
            }
        }
    }
    Ok(rows)
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Verb {
    Start,
    Stop,
    Restart,
    Automatic,
    Manual,
    Disabled,
}
impl Verb {
    pub fn label(self) -> &'static str {
        match self {
            Self::Start => "Start",
            Self::Stop => "Stop",
            Self::Restart => "Restart",
            Self::Automatic => "Automatic",
            Self::Manual => "Manual",
            Self::Disabled => "Disabled",
        }
    }
}

pub fn parse(args: &[String]) -> Result<(Verb, &str)> {
    let [flag, verb, name] = args else {
        anyhow::bail!("Invalid service request")
    };
    ensure!(
        flag == "--service"
            && !name.is_empty()
            && name.encode_utf16().count() <= 256
            && name
                .chars()
                .all(|c| c.is_alphanumeric() || " _-.()$".contains(c)),
        "Invalid service name"
    );
    let verb = match verb.as_str() {
        "Start" => Verb::Start,
        "Stop" => Verb::Stop,
        "Restart" => Verb::Restart,
        "Automatic" => Verb::Automatic,
        "Manual" => Verb::Manual,
        "Disabled" => Verb::Disabled,
        _ => anyhow::bail!("Invalid service action"),
    };
    Ok((verb, name))
}
pub fn execute(verb: Verb, name: &str) -> windows::core::Result<()> {
    let access = match verb {
        Verb::Automatic | Verb::Manual | Verb::Disabled => SERVICE_CHANGE_CONFIG,
        Verb::Start => SERVICE_START,
        Verb::Stop => SERVICE_STOP,
        Verb::Restart => SERVICE_STOP | SERVICE_START,
    };
    // SAFETY: only this service's handle is passed to SCM. Never invoke a command interpreter.
    unsafe {
        let manager = Sc(OpenSCManagerW(None, None, SC_MANAGER_CONNECT)?);
        let s = Sc(OpenServiceW(
            manager.0,
            &HSTRING::from(name),
            access | SERVICE_QUERY_STATUS,
        )?);
        if access == SERVICE_CHANGE_CONFIG {
            let start = match verb {
                Verb::Automatic => SERVICE_AUTO_START,
                Verb::Manual => SERVICE_DEMAND_START,
                _ => SERVICE_DISABLED,
            };
            return ChangeServiceConfigW(
                s.0,
                ENUM_SERVICE_TYPE(SERVICE_NO_CHANGE),
                start,
                SERVICE_ERROR(SERVICE_NO_CHANGE),
                None,
                None,
                None,
                None,
                None,
                None,
                None,
            );
        }
        let mut status = SERVICE_STATUS::default();
        let wait = |status: &mut SERVICE_STATUS, target| -> windows::core::Result<()> {
            let start = Instant::now();
            loop {
                QueryServiceStatus(s.0, status)?;
                if status.dwCurrentState == target {
                    return Ok(());
                }
                if start.elapsed() > Duration::from_secs(30) {
                    return Err(ERROR_TIMEOUT.into());
                }
                std::thread::sleep(Duration::from_millis(250));
            }
        };
        if verb != Verb::Start {
            ControlService(s.0, SERVICE_CONTROL_STOP, &mut status)?;
            wait(&mut status, SERVICE_STOPPED)?;
        }
        if verb != Verb::Stop {
            StartServiceW(s.0, None)?;
            wait(&mut status, SERVICE_RUNNING)?;
        }
    }
    Ok(())
}
pub fn change(verb: Verb, name: &str) -> Result<()> {
    let args = ["--service".into(), verb.label().into(), name.to_string()];
    parse(&args)?;
    match execute(verb, name) {
        Err(e) if e.code() == ERROR_ACCESS_DENIED.to_hresult() => {}
        result => return Ok(result?),
    }
    let exe = HSTRING::from(std::env::current_exe()?.as_path());
    let params = HSTRING::from(format!("--service {} \"{}\"", verb.label(), name));
    let mut launch = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(exe.as_ptr()),
        lpParameters: PCWSTR(params.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: only the exact validated arguments above, to our own executable, on a worker.
    unsafe {
        ShellExecuteExW(&mut launch)?;
        let h = Owned(launch.hProcess);
        ensure!(
            WaitForSingleObject(h.0, 70000) == WAIT_OBJECT_0,
            "Service change is still pending. Refresh to check."
        );
        let mut exit = 0;
        GetExitCodeProcess(h.0, &mut exit)?;
        ensure!(
            exit == 0,
            "Windows declined the service change. Refresh to check its state."
        );
    }
    Ok(())
}

#[test]
fn only_exact_service_requests() {
    for (s, ok) in [
        ("Start|Print Spooler", true),
        ("Restart|OneSyncSvc_12", true),
        ("Stop|", false),
        ("start|Print", false),
        ("Stop|A\" B", false),
        ("Start|a|b", false),
        ("Stop|..\\x", false),
    ] {
        let a = format!("--service|{s}")
            .split('|')
            .map(str::to_owned)
            .collect::<Vec<_>>();
        assert_eq!(parse(&a).is_ok(), ok);
    }
}
#[test]
fn live_services() -> Result<()> {
    assert!(list(true)?.iter().any(|s| s.pid > 0 && s.mode != "—"));
    Ok(())
}
