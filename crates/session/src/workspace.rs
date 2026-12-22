//! A host stays on Default. The shell and its independent watchdog run on the
//! private desktop. Only the watchdog can complete the startup handshake.
use anyhow::{Context, Result, ensure};
use std::{
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    sync::Arc,
};
use windows::{
    Win32::{
        Foundation::*,
        System::{Com::CoCreateGuid, StationsAndDesktops::*, Threading::*},
        UI::WindowsAndMessaging::*,
    },
    core::{BOOL, HSTRING, PWSTR, w},
};

const PREFIX: &str = "GlazeSession";
pub const PING: u32 = WM_APP + 531;
pub const ACK: usize = 0x474c;

fn valid(name: &str) -> bool {
    name.strip_prefix(PREFIX)
        .is_some_and(|id| id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()))
}

// Owned desktop handles are process-wide and may be used on any thread.
// GetThreadDesktop returns a borrowed handle and never goes in this type.
struct Desk(HDESK);
// SAFETY: no thread is attached to this handle and CloseDesktop runs only after the last use.
unsafe impl Send for Desk {}
// SAFETY: queries and switching do not mutate the handle.
unsafe impl Sync for Desk {}
impl Drop for Desk {
    fn drop(&mut self) {
        // SAFETY: this owns one successful open/create.
        let _ = unsafe { CloseDesktop(self.0) };
    }
}

fn desktop_name(desk: HDESK) -> Option<String> {
    let mut buf = [0u16; 256];
    // SAFETY: the local UTF-16 buffer is sized in bytes.
    unsafe {
        GetUserObjectInformationW(
            HANDLE(desk.0),
            UOI_NAME,
            Some(buf.as_mut_ptr().cast()),
            size_of_val(&buf) as u32,
            None,
        )
    }
    .ok()?;
    Some(String::from_utf16_lossy(
        &buf[..buf.iter().position(|c| *c == 0)?],
    ))
}

fn current() -> Option<String> {
    // SAFETY: borrowed only for this query.
    desktop_name(unsafe { GetThreadDesktop(GetCurrentThreadId()).ok()? })
}

pub fn input() -> Option<String> {
    // SAFETY: the query handle is closed by Desk.
    let desk =
        Desk(unsafe { OpenInputDesktop(Default::default(), false, DESKTOP_READOBJECTS).ok()? });
    desktop_name(desk.0)
}

fn default_desktop(name: Option<&str>) -> bool {
    name.is_some_and(|s| s.eq_ignore_ascii_case("Default"))
}

fn can_return(from: &str, active: Option<&str>) -> bool {
    valid(from) && active == Some(from)
}

pub fn back(from: &str) -> Result<()> {
    // SAFETY: only ever target Default and only while our own session owns input.
    unsafe {
        let home = Desk(OpenDesktopW(
            w!("Default"),
            Default::default(),
            false,
            DESKTOP_SWITCHDESKTOP.0,
        )?);
        ensure!(
            can_return(from, input().as_deref()),
            "Unlock Windows and try again."
        );
        SwitchDesktop(home.0).context("Windows declined the return. Try Ctrl+Alt+End again.")
    }
}

fn raw(h: &OwnedHandle) -> HANDLE {
    HANDLE(h.as_raw_handle())
}

fn process(pid: u32) -> Result<OwnedHandle> {
    // SAFETY: OpenProcess returns an owned process handle.
    unsafe {
        Ok(OwnedHandle::from_raw_handle(
            OpenProcess(PROCESS_SYNCHRONIZE, false, pid)?.0,
        ))
    }
}

fn alive(h: &OwnedHandle) -> bool {
    // SAFETY: h is borrowed for the wait.
    unsafe { WaitForSingleObject(raw(h), 0) == WAIT_TIMEOUT }
}

fn signal(name: &str, create: bool) -> Result<OwnedHandle> {
    let key = HSTRING::from(format!("Local\\{name}"));
    // SAFETY: both functions return owned event handles.
    unsafe {
        let event = if create {
            CreateEventW(None, true, false, &key)?
        } else {
            OpenEventW(
                EVENT_MODIFY_STATE | SYNCHRONIZATION_SYNCHRONIZE,
                false,
                &key,
            )?
        };
        Ok(OwnedHandle::from_raw_handle(event.0))
    }
}

struct Child {
    process: OwnedHandle,
    pid: u32,
}

fn spawn(name: &str, args: &str) -> Result<Child> {
    let path = std::env::current_exe()?;
    let exe = HSTRING::from(path.as_path());
    let mut cmd: Vec<u16> = format!("\"{}\" {args}\0", path.display())
        .encode_utf16()
        .collect();
    let mut desktop: Vec<u16> = name.encode_utf16().chain([0]).collect();
    let startup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        lpDesktop: PWSTR(desktop.as_mut_ptr()),
        ..Default::default()
    };
    let mut child = PROCESS_INFORMATION::default();
    // SAFETY: explicit executable, writable strings and out parameters live through CreateProcess.
    unsafe {
        CreateProcessW(
            &exe,
            Some(PWSTR(cmd.as_mut_ptr())),
            None,
            None,
            false,
            CREATE_NO_WINDOW,
            None,
            &HSTRING::from(path.parent().unwrap()),
            &startup,
            &mut child,
        )?;
        let _ = CloseHandle(child.hThread);
        Ok(Child {
            process: OwnedHandle::from_raw_handle(child.hProcess.0),
            pid: child.dwProcessId,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub app: String,
    pub title: String,
    pub hwnd: isize,
    pub pid: u32,
}

fn pid(hwnd: HWND) -> u32 {
    let mut pid = 0;
    // SAFETY: invalid/stale windows leave a zero process ID.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    pid
}

fn program(owner: u32) -> String {
    // SAFETY: read the image name on the inventory worker. The handle closes here.
    unsafe {
        if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, owner) {
            let h = OwnedHandle::from_raw_handle(h.0);
            let mut buf = [0; 2048];
            let mut len = buf.len() as u32;
            if QueryFullProcessImageNameW(
                raw(&h),
                Default::default(),
                PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
            .is_ok()
            {
                let path = String::from_utf16_lossy(&buf[..len as usize]);
                if let Some(name) = std::path::Path::new(&path).file_stem() {
                    return name.to_string_lossy().into_owned();
                }
            }
        }
        format!("App {owner}")
    }
}

impl Target {
    pub fn close(&self) -> Result<()> {
        let hwnd = HWND(self.hwnd as _);
        // SAFETY: request a normal close of a visible session window. The app may veto.
        unsafe {
            ensure!(
                self.pid != 0
                    && self.pid != std::process::id()
                    && pid(hwnd) == self.pid
                    && IsWindowVisible(hwnd).as_bool()
                    && hwnd != GetShellWindow(),
                "That window closed. Press F5 to refresh."
            );
            PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0))?;
        }
        Ok(())
    }
    pub fn activate(&self) -> Result<()> {
        let h = HWND(self.hwnd as _);
        // SAFETY: revalidate ownership before using a possibly recycled window handle.
        unsafe {
            ensure!(
                pid(h) == self.pid && IsWindowVisible(h).as_bool(),
                "That window closed. Press F5 to refresh."
            );
            if IsIconic(h).as_bool() {
                let _ = ShowWindowAsync(h, SW_RESTORE);
            }
            ensure!(
                SetForegroundWindow(h).as_bool(),
                "Windows declined the switch. Try again."
            );
        }
        Ok(())
    }
}

fn enumerate(desk: Option<HDESK>, shell: u32) -> Result<(Vec<Target>, Option<HWND>)> {
    struct Scan {
        shell: u32,
        visited: bool,
        windows: Vec<Target>,
        main: Option<HWND>,
    }
    unsafe extern "system" fn visit(hwnd: HWND, data: LPARAM) -> BOOL {
        // SAFETY: EnumDesktopWindows calls synchronously with the pointer below.
        unsafe {
            let scan = &mut *(data.0 as *mut Scan);
            scan.visited = true;
            if !IsWindowVisible(hwnd).as_bool()
                || GetWindow(hwnd, GW_OWNER).is_ok()
                || GetWindowLongW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0
            {
                return true.into();
            }
            let owner = pid(hwnd);
            let mut buf = [0u16; 1024];
            let len = GetWindowTextW(hwnd, &mut buf);
            if owner == scan.shell {
                if len > 0 {
                    scan.main = Some(hwnd);
                }
            } else if len > 0 {
                scan.windows.push(Target {
                    app: String::new(),
                    title: String::from_utf16_lossy(&buf[..len as usize]),
                    hwnd: hwnd.0 as _,
                    pid: owner,
                });
            }
        }
        true.into()
    }
    let mut scan = Scan {
        shell,
        visited: false,
        windows: vec![],
        main: None,
    };
    // A desktop with no windows returns FALSE without setting an error. Clear
    // stale thread errors first. A partial scan or a real error vetoes shutdown.
    // SAFETY: the callback never retains scan.
    unsafe {
        SetLastError(ERROR_SUCCESS);
        if let Err(error) = EnumDesktopWindows(desk, Some(visit), LPARAM(&raw mut scan as isize))
            && (scan.visited || error.code().is_err())
        {
            return Err(error.into());
        }
    }
    Ok((scan.windows, scan.main))
}

pub fn windows() -> Result<Vec<Target>> {
    let mut windows = enumerate(None, std::process::id())?.0;
    let mut names = std::collections::HashMap::new();
    for target in &mut windows {
        target.app = names
            .entry(target.pid)
            .or_insert_with(|| program(target.pid))
            .clone();
    }
    Ok(windows)
}

pub struct Session {
    name: String,
    desk: Desk,
    ready: OwnedHandle,
    probe: OwnedHandle,
    shell: Child,
}

impl Session {
    pub fn start(previous: Option<&Self>) -> Result<Arc<Self>> {
        ensure!(
            default_desktop(current().as_deref()) && default_desktop(input().as_deref()),
            "Start from your normal Windows desktop."
        );
        // Reopen a crashed session by name so its apps remain reachable.
        let name = match previous {
            Some(old) => old.name.clone(),
            // SAFETY: CoCreateGuid has no preconditions.
            None => format!("{PREFIX}{:032x}", unsafe { CoCreateGuid()? }.to_u128()),
        };
        let ready = signal(&name, true)?;
        let probe = signal(&format!("{name}-probe"), true)?;
        // SAFETY: no inherited handle, device or custom security descriptor.
        let desk = unsafe {
            ResetEvent(raw(&ready))?;
            Desk(CreateDesktopW(
                &HSTRING::from(&name),
                None,
                None,
                Default::default(),
                0x1ff,
                None,
            )?)
        };
        let shell = spawn(&name, &format!("--workspace {name} {}", std::process::id()))?;
        Ok(Arc::new(Self {
            name,
            desk,
            ready,
            probe,
            shell,
        }))
    }

    pub fn id(&self) -> u32 {
        self.shell.pid
    }
    pub fn running(&self) -> bool {
        alive(&self.shell.process)
    }

    pub fn watch(&self) {
        // SAFETY: the host retains the process handle through the wait.
        unsafe { WaitForSingleObject(raw(&self.shell.process), INFINITE) };
        let _ = back(&self.name);
    }

    pub fn windows(&self) -> Result<Vec<Target>> {
        Ok(enumerate(Some(self.desk.0), self.shell.pid)?.0)
    }

    pub fn prepare(&self) -> Result<()> {
        // A previous good frame is not evidence that the dispatcher can still
        // handle Ctrl+Alt+End. Require a fresh answer on every Resume as well.
        // SAFETY: the handles remain owned by this session.
        let wait = unsafe {
            ResetEvent(raw(&self.ready))?;
            SetEvent(raw(&self.probe))?;
            WaitForMultipleObjects(&[raw(&self.shell.process), raw(&self.ready)], false, 15_000)
        };
        ensure!(
            wait.0 == WAIT_OBJECT_0.0 + 1
                && self.running()
                && enumerate(Some(self.desk.0), self.shell.pid)?.1.is_some(),
            "The desktop or its return shortcuts aren’t ready. Windows stayed in place. Try again."
        );
        Ok(())
    }

    pub fn enter(&self, host: HWND) -> Result<()> {
        // SAFETY: after preparation, recheck the caller, both desktops and the live handshake.
        unsafe {
            ensure!(
                GetForegroundWindow() == host && !IsIconic(host).as_bool(),
                "Your session is ready. Choose Resume when you’re ready to switch."
            );
            ensure!(
                self.running()
                    && WaitForSingleObject(raw(&self.ready), 0) == WAIT_OBJECT_0
                    && default_desktop(current().as_deref())
                    && default_desktop(input().as_deref()),
                "Return to your normal Windows desktop and try again."
            );
            SwitchDesktop(self.desk.0).context("Windows declined the switch. Try Resume again.")?;
        }
        Ok(())
    }

    pub fn end(&self) -> Result<()> {
        if input().as_deref() == Some(&self.name) {
            back(&self.name)?;
        }
        let (apps, main) = enumerate(Some(self.desk.0), self.shell.pid)?;
        ensure!(
            apps.is_empty(),
            "Close the apps on the other desktop before ending the session."
        );
        if self.running() {
            let hwnd = main.context("The desktop isn’t ready to close. Try again.")?;
            // SAFETY: ask only the shell to close. It checks again for open apps.
            unsafe {
                ensure!(
                    pid(hwnd) == self.shell.pid,
                    "The desktop changed. Try again."
                );
                PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0))?;
                ensure!(
                    WaitForSingleObject(raw(&self.shell.process), 2300) == WAIT_OBJECT_0,
                    "The desktop is still in use. Close its apps and try again."
                );
            }
        }
        Ok(())
    }
}

pub fn validate(name: &str, host: u32) -> Result<()> {
    ensure!(
        valid(name) && current().as_deref() == Some(name),
        "Invalid session desktop"
    );
    // SAFETY: these lookups are confined to the caller’s desktop.
    unsafe {
        ensure!(
            FindWindowW(w!("Progman"), None).is_err()
                && FindWindowW(w!("Shell_TrayWnd"), None).is_err(),
            "Explorer is already running on this desktop"
        );
    }
    ensure!(alive(&process(host)?), "Preview has closed");
    signal(name, false)?;
    Ok(())
}

/// Called only after the first frame, hotkeys and all displays are ready.
pub fn arm(name: String, host: u32, hwnd: HWND) -> Result<()> {
    let shell = std::process::id();
    let address = hwnd.0 as isize;
    let ready = signal(&name, false)?;
    let guard = spawn(
        &name,
        &format!("--watchdog {name} {host} {shell} {address}"),
    )?;
    std::thread::Builder::new()
        .name("session-guard-exit".into())
        .spawn(move || {
            // SAFETY: the event and child handle are owned by this thread.
            unsafe {
                WaitForSingleObject(raw(&guard.process), INFINITE);
                let _ = ResetEvent(raw(&ready));
                let _ = back(&name);
                let _ = PostMessageW(Some(HWND(address as _)), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        })?;
    Ok(())
}

pub fn watchdog(name: &str, host: u32, shell: u32, address: isize) -> Result<()> {
    validate(name, host)?;
    let (parent, child, ready) = (process(host)?, process(shell)?, signal(name, false)?);
    let probe = signal(&format!("{name}-probe"), false)?;
    let hwnd = HWND(address as _);
    // SAFETY: validate the exact shell window before messaging it. A stalled UI cannot
    // block the guard indefinitely. It has no window, message loop or dependency on Glaze.
    unsafe {
        let responsive = || {
            let mut answer = 0;
            pid(hwnd) == shell
                && IsWindowVisible(hwnd).as_bool()
                && SendMessageTimeoutW(
                    hwnd,
                    PING,
                    WPARAM(0),
                    LPARAM(0),
                    SMTO_BLOCK | SMTO_ERRORONEXIT,
                    10_000,
                    Some(&mut answer),
                )
                .0 != 0
                && answer == ACK
        };
        loop {
            let wait =
                WaitForMultipleObjects(&[raw(&child), raw(&parent), raw(&probe)], false, 2000);
            if wait.0 == WAIT_OBJECT_0.0 + 2 {
                ResetEvent(raw(&probe))?;
                if responsive() && alive(&parent) && alive(&child) {
                    SetEvent(raw(&ready))?;
                }
            } else if wait != WAIT_TIMEOUT {
                let _ = back(name);
                break;
            } else if input().as_deref() == Some(name) && !responsive() {
                ResetEvent(raw(&ready))?;
                let _ = back(name);
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unopened_desktop_has_no_windows_and_cannot_signal_itself_ready() -> Result<()> {
        let before = input();
        // SAFETY: only create an unshown desktop object. No process, window or input change.
        let name = format!("{PREFIX}{:032x}", unsafe { CoCreateGuid()? }.to_u128());
        let event = signal(&name, true)?;
        // SAFETY: the temporary desktop has no windows or attached shell.
        let desk = Desk(unsafe {
            CreateDesktopW(
                &HSTRING::from(&name),
                None,
                None,
                Default::default(),
                0x1ff,
                None,
            )?
        });
        let (apps, shell) = enumerate(Some(desk.0), std::process::id())?;
        assert!(apps.is_empty() && shell.is_none());
        // SAFETY: a zero-time query of the test event.
        assert_eq!(unsafe { WaitForSingleObject(raw(&event), 0) }, WAIT_TIMEOUT);
        drop(desk);
        assert_eq!(input(), before);
        Ok(())
    }

    #[test]
    fn never_leave_the_lock_screen_or_someone_elses_desktop() {
        let name = "GlazeSession0123456789abcdef0123456789abcdef";
        assert!(can_return(name, Some(name)));
        for other in [
            None,
            Some("Winlogon"),
            Some("Default"),
            Some("GlazeSessionaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
        ] {
            assert!(!can_return(name, other));
        }
        assert!(!can_return("GlazeSession", Some("GlazeSession")));
        assert!(!default_desktop(Some("Winlogon")));
        assert!(!default_desktop(None));
        assert!(default_desktop(Some("DEFAULT")));
    }
}
