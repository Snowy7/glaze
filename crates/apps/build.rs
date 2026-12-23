include!("resource.rs");

/// Libraries only some apps need. Loading them on first use keeps every start as quick, and every
/// process as small, as when each app had a program of its own.
const LATER: &[&str] = &[
    "bcrypt", "cfgmgr32", "comdlg32", "credui", "d3d11", "dbghelp", "dcomp", "dxva2", "input", "iphlpapi", "ktmw32",
    "mfplat", "mfreadwrite", "newdev", "pdh", "powrprof", "prntvpt", "propsys", "rstrtmgr", "secur32", "setupapi",
    "shlwapi", "userenv", "version", "wevtapi", "windows.data.pdf", "winhttp", "wininet", "winmm", "wintrust", "wlanapi",
    "ws2_32", "wtsapi32",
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
    // The shell has a package identity (scripts/package), which its manifest names.
    println!("cargo:rerun-if-changed=glaze-shell.manifest");
    embed_with("glaze-shell", "Glaze Shell", "glaze.ico", include_str!("glaze-shell.manifest"));
    println!("cargo:rustc-link-arg-cdylib=/DEFAULTLIB:delayimp.lib");
    for library in LATER {
        println!("cargo:rustc-link-arg-cdylib=/DELAYLOAD:{library}.dll");
    }
}
