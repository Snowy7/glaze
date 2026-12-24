include!("../apps/resource.rs");

fn main() {
    let manifest = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap())
        .join("glaze-core.manifest");
    println!("cargo:rerun-if-changed={}", manifest.display());
    println!("cargo:rustc-link-arg-bin=glaze-core=/MANIFEST:EMBED");
    println!(
        "cargo:rustc-link-arg-bin=glaze-core=/MANIFESTINPUT:{}",
        manifest.display()
    );
    for (exe, title) in [
        ("glaze-core", "Glaze"),
        ("glaze-guard", "Glaze Guard"),
        ("glaze-ctl", "Glaze Command Line"),
        ("glaze-compat", "Glaze Compatibility Check"),
    ] {
        describe(exe, title);
    }
}
