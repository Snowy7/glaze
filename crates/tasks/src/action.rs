use crate::sample::{self, Owned, Task};
use anyhow::{Context, Result, ensure};
use windows::{
    Win32::{
        Foundation::*,
        System::{RemoteDesktop::ProcessIdToSessionId, Threading::*},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::{BOOL, HSTRING, w},
};

pub const PRIORITIES: [(&str, PROCESS_CREATION_FLAGS); 5] = [
    ("High", HIGH_PRIORITY_CLASS),
    ("Above normal", ABOVE_NORMAL_PRIORITY_CLASS),
    ("Normal", NORMAL_PRIORITY_CLASS),
    ("Below normal", BELOW_NORMAL_PRIORITY_CLASS),
    ("Low", IDLE_PRIORITY_CLASS),
];

#[derive(Clone, Copy)]
pub enum Action {
    Switch,
    Close,
    Reveal,
    Properties,
    Search,
    Copy,
    Efficiency(bool),
    Priority(usize),
}

fn verified_window(t: &Task) -> Result<HWND> {
    let (window, _) = t.window.as_ref().context("Choose an app with a window")?;
    let hwnd = HWND(*window as *mut _);
    let mut pid = 0;
    // SAFETY: never use the cached window before checking its current owner.
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        ensure!(
            pid == t.id.0 && IsWindowVisible(hwnd).as_bool(),
            "That window has closed"
        );
    }
    Ok(hwnd)
}

fn allowed(t: &Task, session: u32, critical: bool) -> bool {
    !critical
        && !t.info.protected
        && t.id.0 > 4
        && t.id.0 != std::process::id()
        && session != 0
        && session == t.info.session
        && t.id.1 != 0
}

fn writable(t: &Task, access: PROCESS_ACCESS_RIGHTS) -> Result<Owned> {
    let h = sample::checked(t.id, access)?;
    let exe = sample::path(h.0).context("Cannot verify executable")?;
    ensure!(
        sample::owner_is_me(h.0) && exe.eq_ignore_ascii_case(&t.info.path),
        "This process belongs to Windows or another account"
    );
    let mut session = 0;
    let mut critical = BOOL::default();
    // SAFETY: deny on any failed check, including an unknown critical-process flag.
    unsafe {
        ProcessIdToSessionId(std::process::id(), &mut session)?;
        IsProcessCritical(h.0, &mut critical)?;
    }
    ensure!(
        allowed(t, session, critical.as_bool()),
        "Protected process or another session"
    );
    Ok(h)
}

/// Ends a process, or an app's processes together, whether or not they have a window.
pub fn end(tasks: &[Task]) -> Result<()> {
    let root = tasks.first().context("No app selected")?;
    let mut handles = Vec::new();
    for task in tasks {
        ensure!(
            task.info.path.eq_ignore_ascii_case(&root.info.path)
                && task.info.user == root.info.user
                && (tasks.len() == 1 || task.info.user != "Unavailable"),
            "App ownership changed"
        );
        handles.push(writable(task, PROCESS_TERMINATE)?);
    }
    // Hold every verified handle before ending any member. Never re-open a PID to terminate.
    for h in handles {
        // SAFETY: creation time, owner, session, image and critical status checked.
        unsafe {
            if let Err(why) = TerminateProcess(h.0, 1) {
                // The app's other processes often go with its first one.
                let mut code = 0;
                GetExitCodeProcess(h.0, &mut code)?;
                ensure!(code != STILL_ACTIVE.0 as u32, why);
            }
        }
    }
    Ok(())
}

pub fn perform(t: &Task, action: Action) -> Result<String> {
    use Action::*;
    let info = &t.info;
    if matches!(action, Copy) {
        use glaze_app::glaze_ui::el::{Clipboard, SystemClipboard};
        SystemClipboard.set(&format!(
            "{}  PID {}\r\n{}\r\n{}\r\n{}\r\n{} threads, {} handles, {} resident, {} private",
            info.name,
            t.id.0,
            info.user,
            info.path,
            info.command,
            t.threads,
            t.handles,
            glaze_app::files::size(t.usage.memory),
            glaze_app::files::size(t.private)
        ));
        return Ok("Details copied".into());
    }
    if matches!(action, Search) {
        let escaped = info
            .name
            .bytes()
            .map(|b| format!("%{b:02X}"))
            .collect::<String>();
        // SAFETY: fixed HTTPS origin, only the encoded executable name is sent.
        unsafe {
            ensure!(
                ShellExecuteW(
                    None,
                    w!("open"),
                    &HSTRING::from(format!("https://www.bing.com/search?q={escaped}")),
                    None,
                    None,
                    SW_SHOWNORMAL
                )
                .0 as isize
                    > 32,
                "Unable to open the browser"
            );
        }
        return Ok(String::new());
    }
    let h = match action {
        Priority(_) | Efficiency(_) => writable(t, PROCESS_SET_INFORMATION)?,
        Close => writable(t, Default::default())?,
        _ => sample::checked(t.id, Default::default())?,
    };
    // SAFETY: h is the same live process for the duration of this operation.
    unsafe {
        match action {
            Close => {
                PostMessageW(Some(verified_window(t)?), WM_CLOSE, WPARAM(0), LPARAM(0))?;
                return Ok("Close requested".into());
            }
            Switch => {
                let hwnd = verified_window(t)?;
                if IsIconic(hwnd).as_bool() {
                    let _ = ShowWindowAsync(hwnd, SW_RESTORE);
                }
                ensure!(
                    SetForegroundWindow(hwnd).as_bool(),
                    "Windows could not activate the window"
                );
            }
            Reveal | Properties => {
                let path = sample::path(h.0).context("File location unavailable")?;
                if matches!(action, Reveal) {
                    glaze_app::files::reveal(path.as_ref())?;
                } else {
                    SHObjectProperties(None, SHOP_FILEPATH, &HSTRING::from(path), None).ok()?;
                }
            }
            Priority(i) => {
                SetPriorityClass(h.0, PRIORITIES[i].1)?;
                return Ok(format!("Priority set to {}", PRIORITIES[i].0));
            }
            Efficiency(on) => {
                let state = PROCESS_POWER_THROTTLING_STATE {
                    Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
                    ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
                    StateMask: if on {
                        PROCESS_POWER_THROTTLING_EXECUTION_SPEED
                    } else {
                        0
                    },
                };
                SetProcessInformation(
                    h.0,
                    ProcessPowerThrottling,
                    (&raw const state).cast(),
                    size_of_val(&state) as u32,
                )?;
                return Ok(if on {
                    "Efficiency mode on"
                } else {
                    "Efficiency mode off"
                }
                .into());
            }
            Copy | Search => unreachable!(),
        }
    }
    Ok(String::new())
}

pub fn run(program: &str, args: &str, admin: bool) -> Result<()> {
    let program = program.trim().trim_matches('"');
    ensure!(
        !program.is_empty() && !program.contains(['"', '\0']) && !args.contains('\0'),
        "Enter a program name"
    );
    if admin {
        ensure!(
            program.to_ascii_lowercase().ends_with(".exe"),
            "Choose an .exe file to run as administrator"
        );
        // SAFETY: explicit user action. The executable and arguments remain separate.
        unsafe {
            ensure!(
                ShellExecuteW(
                    None,
                    w!("runas"),
                    &HSTRING::from(program),
                    &HSTRING::from(args),
                    None,
                    SW_SHOWNORMAL
                )
                .0 as isize
                    > 32,
                "Windows declined the launch"
            );
        }
    } else {
        use std::os::windows::process::CommandExt;
        std::process::Command::new(program).raw_arg(args).spawn()?;
    }
    Ok(())
}

#[test]
fn protected_targets_are_never_eligible() {
    use crate::sample::{Id, Info};
    let task = |protected| Task {
        id: Id(10001, 1),
        info: Info {
            session: 2,
            protected,
            ..Default::default()
        }
        .into(),
        ..Default::default()
    };
    let normal = task(false);
    assert!(allowed(&normal, 2, false));
    assert!(!allowed(&normal, 2, true));
    assert!(!allowed(&normal, 3, false));
    assert!(!allowed(&task(true), 2, false));
    assert!(verified_window(&normal).is_err());
}

/// The one place a process really ends in the tests: a child of our own, without a window.
#[test]
fn a_background_process_ends_and_another_identity_does_not() -> Result<()> {
    use std::{os::windows::process::CommandExt, process::Command, time::Duration};
    let mut child = Command::new("cmd.exe")
        .args(["/c", "pause"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn()?;
    let sample = sample::Sampler::default().read()?;
    let task = sample.tasks.iter().find(|t| t.id.0 == child.id()).context("Not sampled")?;
    assert!(task.window.is_none() && !task.info.protected, "{:?}", task.info);
    let mut stale = task.clone();
    stale.id.1 -= 1;
    assert!(end(&[stale]).is_err(), "an older process with the same PID");
    std::thread::sleep(Duration::from_millis(20));
    assert!(child.try_wait()?.is_none());
    end(std::slice::from_ref(task))?;
    assert_eq!(child.wait()?.code(), Some(1));
    Ok(())
}
