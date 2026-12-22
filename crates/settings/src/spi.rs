//! `SystemParametersInfo`, which keeps most of what the mouse, the keyboard and help do.
use anyhow::{Context, Result};
use std::ffi::c_void;
use windows::Win32::UI::WindowsAndMessaging::{
    HWND_BROADCAST, SMTO_ABORTIFHUNG, SPIF_SENDCHANGE, SPIF_UPDATEINIFILE, SYSTEM_PARAMETERS_INFO_ACTION as Action, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    SendMessageTimeoutW, SystemParametersInfoW, WM_SETTINGCHANGE,
};
use windows::{Win32::Foundation::{LPARAM, WPARAM}, core::HSTRING};

/// Saved for good, and every window hears of it.
const SAVE: SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS =
    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(SPIF_UPDATEINIFILE.0 | SPIF_SENDCHANGE.0);

/// Reads into a plain value of the kind `action` fills (a `u32`, or its own structure).
pub fn get<T: Copy>(action: Action, size: u32, mut value: T) -> Option<T> {
    // SAFETY: `T` is the structure or number this action writes, alive for the call.
    unsafe { SystemParametersInfoW(action, size, Some((&raw mut value).cast()), Default::default()) }.ok()?;
    Some(value)
}
pub fn number(action: Action) -> Option<u32> {
    get(action, 0, 0u32)
}
pub fn on(action: Action) -> Option<bool> {
    number(action).map(|value| value != 0)
}

fn save(action: Action, size: u32, value: Option<*mut c_void>) -> Result<()> {
    // SAFETY: `value` is a live structure of this action, or a number that Windows takes in the
    // pointer's place.
    unsafe { SystemParametersInfoW(action, size, value, SAVE) }.context("Windows did not save this")
}
/// For actions that take their value in the first number.
pub fn set_first(action: Action, value: u32) -> Result<()> {
    save(action, value, None)
}
/// For actions that take their value in the pointer's place.
pub fn set_second(action: Action, value: u32) -> Result<()> {
    save(action, 0, Some(value as usize as *mut c_void))
}
/// For actions that take a structure.
pub fn set<T: Copy>(action: Action, size: u32, mut value: T) -> Result<()> {
    save(action, size, Some((&raw mut value).cast()))
}

/// Tells every window that something changed which only the registry holds.
pub fn tell(section: &str) {
    let section = HSTRING::from(section);
    // SAFETY: the text outlives the call, which leaves windows that don't answer.
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(section.as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            200,
            None,
        );
    }
}

/// A number between two others, as a share of the way, and back.
pub const fn share(value: u32, from: u32, to: u32) -> f32 {
    (value.saturating_sub(from)) as f32 / (to - from) as f32
}
pub fn along(share: f32, from: u32, to: u32) -> u32 {
    from + (share.clamp(0.0, 1.0) * (to - from) as f32).round() as u32
}
