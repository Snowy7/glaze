include!("resource.rs");

/// Libraries only some apps need. Loading them on first use keeps every start as quick, and every
/// process as small, as when each app had a program of its own.
const LATER: &[&str] = &[
    "bcrypt", "credui", "d3d11", "dbghelp", "dcomp", "dxva2", "iphlpapi", "mfplat", "mfreadwrite", "pdh", "powrprof",
    "prntvpt", "propsys", "rstrtmgr", "setupapi", "shlwapi", "userenv", "version", "windows.data.pdf", "winhttp", "winmm", "wintrust", "wevtapi", "wlanapi", "ws2_32", "wtsapi32",
];

fn main() {
    for (exe, title, icon) in [
        ("glaze-calculator", "Glaze Calculator", "glaze-calculator.ico"),
        ("glaze-capture", "Glaze Capture", "glaze-capture.ico"),
        ("glaze-clock", "Glaze Clock", "glaze-clock.ico"),
        ("glaze-desktop", "Glaze Desktop Preview", "glaze-desktop.ico"),
        ("glaze-files", "Glaze Files", "glaze-files.ico"),
        ("glaze-media", "Glaze Media", "glaze-media.ico"),
        ("glaze-notes", "Glaze Notes", "glaze-notes.ico"),
        ("glaze-photos", "Glaze Photos", "glaze-photos.ico"),
        ("glaze-settings", "Glaze Settings", "glaze-settings.ico"),
        ("glaze-studio", "Glaze Studio", "glaze.ico"),
        ("glaze-tasks", "Glaze Task Manager", "glaze-tasks.ico"),
        ("glaze-tools", "Glaze System Tools", "glaze-tools.ico"),
    ] {
        embed(exe, title, icon);
    }
    println!("cargo:rustc-link-arg-cdylib=/DEFAULTLIB:delayimp.lib");
    for library in LATER {
        println!("cargo:rustc-link-arg-cdylib=/DELAYLOAD:{library}.dll");
    }
}
