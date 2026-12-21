include!("../app/resource.rs");

fn main() {
    let custom = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap())
        .join("../../assets/logo/glaze-media.ico");
    println!("cargo:rerun-if-changed={}", custom.display());
    let icon = if custom.is_file() {
        "glaze-media.ico"
    } else {
        "glaze.ico"
    };
    embed("glaze-media", "Glaze Media", icon);
}
