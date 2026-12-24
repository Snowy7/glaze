//! Opening things through Windows' shell.

use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::{SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{Error, HSTRING, PCWSTR};

use crate::desktop_wallpaper::Apartment;

/// Runs `verb` ("open", "runas") on a path, a `shell:` path or an address, as Explorer would.
/// Returns once Windows has passed it on, which a slow share or a shell extension can delay: not
/// on a thread that draws.
///
/// COM is on for this call only. A thread that ends with it still on leaves Windows' menu of the
/// opened thing behind, with some 50 registry keys, until the process ends.
pub fn open(verb: &str, file: &str, args: Option<&str>, folder: Option<&HSTRING>) -> Result<(), Error> {
    let _com = Apartment::enter();
    let (verb, file, args) = (HSTRING::from(verb), HSTRING::from(file), args.map(HSTRING::from));
    let text = |t: Option<&HSTRING>| t.map_or(PCWSTR::null(), |t| PCWSTR(t.as_ptr()));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        // The thread may end right after this, so nothing may be left for later.
        fMask: SEE_MASK_NOASYNC,
        hwnd: HWND::default(),
        lpVerb: text(Some(&verb)),
        lpFile: text(Some(&file)),
        lpParameters: text(args.as_ref()),
        lpDirectory: text(folder),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: a struct of the size it says; its strings outlive the call, which waits.
    unsafe { ShellExecuteExW(&mut info) }
}
