//! Opening things through Windows' shell.

use std::path::Path;

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{
    ASSOCF_NONE, ASSOCSTR_FRIENDLYAPPNAME, AssocQueryStringW, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW,
    SHOpenFolderAndSelectItems, SHParseDisplayName, ShellExecuteExW,
};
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

/// Whether a program is there for addresses that begin with `scheme`. Without one, opening such an
/// address only offers the Store.
pub fn has_program(scheme: &str) -> bool {
    let mut size = 0;
    // SAFETY: only asks for the name's length; the scheme outlives the call.
    let _ = unsafe { AssocQueryStringW(ASSOCF_NONE, ASSOCSTR_FRIENDLYAPPNAME, &HSTRING::from(scheme), PCWSTR::null(), None, &mut size) };
    size > 0
}

/// Shows a file or folder selected in the folder it is in: in the window that has the folder open
/// already, or in a new one of the person's file manager. Returns once that window is there: not
/// on a thread that draws.
pub fn show_in_folder(path: &Path) -> Result<(), Error> {
    let _com = Apartment::enter();
    let mut id = std::ptr::null_mut();
    // SAFETY: the item list lives through the call and is freed once, whatever it returned.
    unsafe {
        SHParseDisplayName(&HSTRING::from(path), None, &mut id, 0, None)?;
        let shown = SHOpenFolderAndSelectItems(id, None, 0);
        CoTaskMemFree(Some(id.cast()));
        shown
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn schemes_without_a_program_are_told_from_those_with_one() {
        assert!(super::has_program("ms-settings"));
        assert!(!super::has_program("glaze-no-such-scheme"));
    }
}
