//! The shell starts Files and registers recovery before masking a file dialog.
//! Files and the shell can each restore it independently.
use crate::win_events::Subscription;
use std::{os::windows::io::AsRawHandle, process::Child, time::Duration};
use windows::{
    Win32::{Foundation::*, Security::*, System::Threading::*, UI::WindowsAndMessaging::*},
    core::{BOOL, w},
};

const MARK: windows::core::PCWSTR = w!("glaze.picker");
const FRONT: windows::core::PCWSTR = w!("glaze.picker.window");

pub fn watch() -> Subscription {
    Subscription::new(|event| {
        let window = HWND(event.window as _);
        // SAFETY: read-only class and property queries. Ignore stale handles.
        unsafe {
            match event.event {
                EVENT_OBJECT_CREATE
                    if GetClassWord(window, GCW_ATOM.0) == 32770
                        && GetAncestor(window, GA_ROOT) == window =>
                {
                    let _ = std::thread::Builder::new()
                        .name("file-dialog".into())
                        .spawn(move || start(HWND(event.window as _)));
                }
                EVENT_SYSTEM_FOREGROUND => {
                    let front = HWND(GetPropW(window, FRONT).0);
                    if !front.is_invalid()
                        && owner(window) == pid(front)
                        && GetForegroundWindow() == window
                    {
                        let _ = ShowWindowAsync(front, SW_RESTORE);
                        let _ = SetForegroundWindow(front);
                    }
                }
                _ => {}
            }
        }
    })
}

fn pid(h: HWND) -> u32 {
    let mut pid = 0;
    // SAFETY: the writable process id lives through the call.
    unsafe {
        GetWindowThreadProcessId(h, Some(&mut pid));
    }
    pid
}

fn owner(h: HWND) -> u32 {
    // SAFETY: a process id stored by start, never dereferenced.
    unsafe { GetPropW(h, MARK).0 as u32 }
}

fn ordinary(id: u32) -> bool {
    // SAFETY: both handles are local and closed after their last use.
    unsafe {
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id) else {
            return false;
        };
        let mut token = HANDLE::default();
        let opened = OpenProcessToken(process, TOKEN_QUERY, &mut token);
        let _ = CloseHandle(process);
        if opened.is_err() {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut size = 0;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some((&raw mut elevation).cast()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut size,
        );
        let _ = CloseHandle(token);
        ok.is_ok() && elevation.TokenIsElevated == 0
    }
}

fn start(dialog: HWND) {
    let id = pid(dialog);
    if id == 0 || owner(dialog) != 0 || !ordinary(id) || crate::fullscreen_app_in_front() {
        return;
    }
    // These hidden controls survive the switch from the shared template to
    // Save or Folder. The original filename and type controls can vanish in 1 ms.
    for _ in 0..12 {
        // SAFETY: query only. Never change the dialog on a tentative match.
        unsafe {
            if pid(dialog) != id || IsWindowVisible(dialog).as_bool() {
                return;
            }
            if [1120, 1093, 1095]
                .iter()
                .all(|&id| GetDlgItem(Some(dialog), id).is_ok())
            {
                let Ok(exe) = std::env::current_exe() else {
                    return;
                };
                let Ok(child) = std::process::Command::new(exe.with_file_name("glaze-files.exe"))
                    .arg("--pick")
                    .arg((dialog.0 as usize).to_string())
                    .spawn()
                else {
                    return;
                };
                guard(dialog, id, child);
                return;
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

struct Wait {
    child: Child,
    dialog: usize,
    registered: std::sync::mpsc::Receiver<usize>,
}

fn guard(dialog: HWND, id: u32, child: Child) {
    let handle = HANDLE(child.as_raw_handle());
    let picker = child.id();
    let (send, registered) = std::sync::mpsc::channel();
    let context = Box::into_raw(Box::new(Wait {
        child,
        dialog: dialog.0 as usize,
        registered,
    }));
    let mut wait = HANDLE::default();
    // SAFETY: the one-shot callback takes ownership of the child (and its
    // handle). Even an immediate process exit waits for publication of MARK.
    unsafe {
        if RegisterWaitForSingleObject(
            &mut wait,
            handle,
            Some(exited),
            Some(context.cast()),
            INFINITE,
            WT_EXECUTEONLYONCE,
        )
        .is_err()
        {
            drop(Box::from_raw(context));
            return;
        }
        if pid(dialog) == id
            && owner(dialog) == 0
            && SetPropW(dialog, MARK, Some(HANDLE(picker as _))).is_ok()
            && !conceal(dialog, picker)
        {
            restore(dialog, picker);
        }
        let _ = send.send(wait.0 as usize);
    }
}

unsafe extern "system" fn exited(raw: *mut core::ffi::c_void, _: bool) {
    // SAFETY: WT_EXECUTEONLYONCE transfers this allocation exactly once.
    let wait = unsafe { Box::from_raw(raw.cast::<Wait>()) };
    if let Ok(handle) = wait.registered.recv() {
        // SAFETY: nonblocking unregistration of this callback's wait.
        let _ = unsafe { UnregisterWait(HANDLE(handle as _)) };
    }
    restore(HWND(wait.dialog as _), wait.child.id());
}

pub fn recover() {
    unsafe extern "system" fn inspect(h: HWND, _: LPARAM) -> BOOL {
        let id = owner(h);
        if id != 0 {
            // SAFETY: the process handle is used for a nonblocking liveness check only.
            let alive = unsafe {
                OpenProcess(PROCESS_SYNCHRONIZE, false, id).is_ok_and(|process| {
                    let running = WaitForSingleObject(process, 0) == WAIT_TIMEOUT;
                    let _ = CloseHandle(process);
                    running
                })
            };
            if !alive {
                restore(h, id)
            }
        }
        true.into()
    }
    // SAFETY: synchronous enumeration on this desktop with no borrowed data.
    let _ = unsafe { EnumWindows(Some(inspect), LPARAM(0)) };
}

pub fn claimed(h: HWND) -> bool {
    owner(h) == std::process::id()
}

fn conceal(h: HWND, picker: u32) -> bool {
    // SAFETY: only change a marked, originally non-layered window. Both the
    // picker and the waiting shell know how to undo this exact change.
    unsafe {
        let style = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        if style & WS_EX_LAYERED.0 != 0 || IsWindowVisible(h).as_bool() {
            return false;
        }
        if SetPropW(h, w!("glaze.picker.layer"), Some(HANDLE(1usize as _))).is_err() {
            return false;
        }
        SetWindowLongW(h, GWL_EXSTYLE, (style | WS_EX_LAYERED.0) as i32);
        owner(h) == picker && SetLayeredWindowAttributes(h, COLORREF(0), 0, LWA_ALPHA).is_ok()
    }
}

pub fn ready(dialog: HWND, files: HWND) -> bool {
    // SAFETY: only a window handle owned by this picker is published.
    claimed(dialog) && unsafe { SetPropW(dialog, FRONT, Some(HANDLE(files.0))).is_ok() }
}

pub fn release(h: HWND) {
    restore(h, std::process::id())
}

fn restore(h: HWND, id: u32) {
    if id == 0 || owner(h) != id {
        return;
    }
    // SAFETY: leave every style bit we didn't set alone. Keep MARK until
    // visibility is restored so recovery is possible even during cleanup.
    unsafe {
        if !GetPropW(h, w!("glaze.picker.layer")).is_invalid() {
            let _ = SetLayeredWindowAttributes(h, COLORREF(0), 255, LWA_ALPHA);
            let style = GetWindowLongW(h, GWL_EXSTYLE) as u32;
            SetWindowLongW(h, GWL_EXSTYLE, (style & !WS_EX_LAYERED.0) as i32);
            let _ = RemovePropW(h, w!("glaze.picker.layer"));
            let _ = SetForegroundWindow(h);
        }
        let _ = RemovePropW(h, FRONT);
        let _ = RemovePropW(h, MARK);
    }
}
