fn main() {
    // Layered child windows require a Windows 8+ process. The app launcher already
    // declares Windows 10 support, but Cargo's independent test executable doesn't.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let dir = std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("crate directory"));
        println!("cargo:rerun-if-changed=tests.manifest");
        println!("cargo:rustc-link-arg=/MANIFEST:EMBED");
        println!("cargo:rustc-link-arg=/MANIFESTINPUT:{}", dir.join("tests.manifest").display());
    }
}
