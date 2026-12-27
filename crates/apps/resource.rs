// For a build.rs: `include!("resource.rs");`, then `embed("glaze-photos", "Glaze Photos", "glaze-photos.ico")`
// for each program of the package.
// Embeds the icon (resource 101, which the window and the taskbar use), what Explorer and Task
// Manager show as the program's name, and the manifest every Glaze app has. A background program
// takes only the first two: `describe("glaze-index", "Glaze Search Index")`.
use std::path::PathBuf;

const MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <assemblyIdentity version="1.0.0.0" processorArchitecture="*" name="NAME" type="win32"/>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application><supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/></application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
      <longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware>
      <heapType xmlns="http://schemas.microsoft.com/SMI/2020/WindowsSettings">SegmentHeap</heapType>
    </windowsSettings>
  </application>
  <!-- Today's look for Windows' own dialogs and for those of the menu entries other programs add. -->
  <dependency>
    <dependentAssembly>
      <assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/>
    </dependentAssembly>
  </dependency>
</assembly>
"#;

#[allow(dead_code)]
fn embed(exe: &str, title: &str, icon: &str) {
    embed_with(exe, title, icon, &MANIFEST.replace("NAME", &exe.replace('-', ".")));
}

#[allow(dead_code)]
fn embed_with(exe: &str, title: &str, icon: &str, identity: &str) {
    let manifest = folder(exe).join("app.manifest");
    std::fs::write(&manifest, identity).unwrap();
    println!("cargo:rustc-link-arg-bin={exe}=/MANIFEST:EMBED");
    println!("cargo:rustc-link-arg-bin={exe}=/MANIFESTINPUT:{}", manifest.display());
    resources(exe, title, icon);
}

#[allow(dead_code)]
fn describe(exe: &str, title: &str) {
    resources(exe, title, "glaze.ico");
}

/// Where the files of one program are made.
fn folder(exe: &str) -> PathBuf {
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join(exe);
    std::fs::create_dir_all(&out).unwrap();
    out
}

fn resources(exe: &str, title: &str, icon: &str) {
    let logo = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("../../assets/logo").join(icon);
    let out = folder(exe);
    println!("cargo:rerun-if-changed=../apps/resource.rs");
    println!("cargo:rerun-if-changed={}", logo.display());
    println!("cargo:rerun-if-env-changed=RC");

    let version = std::env::var("CARGO_PKG_VERSION").unwrap();
    let numbers = version.split(['.', '-']).filter_map(|n| n.parse::<u16>().ok()).chain([0; 4]).take(4);
    let numbers = numbers.map(|n| n.to_string()).collect::<Vec<_>>().join(",");
    let logo = logo.display().to_string().replace('\\', "/");
    let script = out.join("app.rc");
    std::fs::write(
        &script,
        format!(
            r#"101 ICON "{logo}"
1 VERSIONINFO FILEVERSION {numbers} PRODUCTVERSION {numbers} FILETYPE 1
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "CompanyName", "Glaze"
      VALUE "FileDescription", "{title}"
      VALUE "FileVersion", "{version}"
      VALUE "ProductName", "Glaze"
      VALUE "ProductVersion", "{version}"
      VALUE "OriginalFilename", "{exe}.exe"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
        ),
    )
    .unwrap();
    let resource = out.join("app.res");
    let status = std::process::Command::new(compiler())
        .arg("/nologo")
        .arg(format!("/fo{}", resource.display()))
        .arg(&script)
        .status()
        .expect("running rc.exe");
    assert!(status.success(), "compiling the resources of {exe} failed");
    println!("cargo:rustc-link-arg-bin={exe}={}", resource.display());
}

/// Cargo finds MSVC's linker by itself but not the Windows SDK's resource compiler.
fn compiler() -> PathBuf {
    std::env::var_os("RC").map(PathBuf::from).unwrap_or_else(|| {
        let kits = PathBuf::from(std::env::var_os("ProgramFiles(x86)").unwrap()).join("Windows Kits/10/bin");
        let mut found: Vec<_> = std::fs::read_dir(kits)
            .expect("Windows SDK bin directory")
            .filter_map(|entry| Some(entry.ok()?.path().join("x64/rc.exe")))
            .filter(|path| path.is_file())
            .collect();
        found.sort();
        found.pop().expect("Windows SDK resource compiler (rc.exe)")
    })
}
