//! Keeps the PC and its displays awake while someone asked for it. The request is the process's
//! own, so it ends with the shell and no power plan changes.

use std::sync::Mutex;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Power::{
    PowerClearRequest, PowerCreateRequest, PowerRequestDisplayRequired, PowerRequestSystemRequired, PowerSetRequest,
};
use windows::Win32::System::Threading::{POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT, REASON_CONTEXT_0};
use windows::core::PWSTR;

/// The open request's handle.
static REQUEST: Mutex<Option<isize>> = Mutex::new(None);

pub fn on() -> bool {
    REQUEST.lock().is_ok_and(|request| request.is_some())
}

/// Turns it on or off; whether it is on now.
pub fn toggle() -> bool {
    let Ok(mut request) = REQUEST.lock() else { return false };
    *request = match request.take() {
        Some(handle) => {
            let handle = HANDLE(handle as *mut _);
            // SAFETY: our own request's handle, closed once.
            unsafe {
                let _ = PowerClearRequest(handle, PowerRequestDisplayRequired);
                let _ = PowerClearRequest(handle, PowerRequestSystemRequired);
                let _ = CloseHandle(handle);
            }
            None
        }
        None => start(),
    };
    request.is_some()
}

fn start() -> Option<isize> {
    let mut reason: Vec<u16> = "Asked for in Glaze\0".encode_utf16().collect();
    let context = REASON_CONTEXT {
        Version: 0,
        Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
        Reason: REASON_CONTEXT_0 { SimpleReasonString: PWSTR(reason.as_mut_ptr()) },
    };
    // SAFETY: the text outlives the call, which copies it; the handle is kept until it is closed.
    unsafe {
        let handle = PowerCreateRequest(&context).inspect_err(|e| log::warn!("staying awake: {e}")).ok()?;
        let set = PowerSetRequest(handle, PowerRequestSystemRequired).and_then(|()| PowerSetRequest(handle, PowerRequestDisplayRequired));
        if let Err(e) = set {
            log::warn!("staying awake: {e}");
            let _ = CloseHandle(handle);
            return None;
        }
        Some(handle.0 as isize)
    }
}
