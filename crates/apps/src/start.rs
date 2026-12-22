// The whole program of a Glaze app: load glaze_apps.dll from this program's folder and call the
// app's function. Included by each file in src/bin, so it uses nothing that would link more code.

use windows::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_APPLICATION_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW};
use windows::core::{PCSTR, w};

fn start(name: PCSTR) -> std::process::ExitCode {
    // SAFETY: `name` is a function of our own library, which takes nothing and never returns
    // (lib.rs). Only this program's folder and System32 are searched, never the current folder.
    unsafe {
        let library = LoadLibraryExW(
            w!("glaze_apps.dll"),
            None,
            LOAD_LIBRARY_SEARCH_APPLICATION_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
        if let Ok(library) = library
            && let Some(app) = GetProcAddress(library, name)
        {
            app();
        }
        MessageBoxW(
            None,
            w!("Part of Glaze is missing or from another version. Run Glaze Setup again to repair it."),
            w!("Glaze"),
            MB_ICONERROR,
        );
    }
    std::process::ExitCode::FAILURE
}
