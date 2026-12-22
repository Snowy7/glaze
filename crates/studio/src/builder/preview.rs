//! A dedicated headless engine child: it never shares the desktop engine's active theme.
use anyhow::{Context, Result};
use std::{
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::SystemTime,
};

#[derive(Default)]
pub struct Preview {
    child: Option<Child>,
    reaped: Option<std::sync::mpsc::Receiver<()>>,
    attempted: Option<(PathBuf, Option<SystemTime>)>,
    pub error: Option<String>,
    options: Option<((u32, u32), u32)>,
    /// Where the engine's pictures arrive, and the name it was given for that.
    frames: Option<(glaze_glass_ipc::Frames, String)>,
}
impl std::fmt::Debug for Preview {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Preview").field("options", &self.options).field("error", &self.error).finish_non_exhaustive()
    }
}
impl Preview {
    /// The engine's newest picture, once.
    pub fn picture(&mut self) -> Option<glaze_ui::Image> {
        let ((width, height), _) = self.options?;
        let pixels = self.frames.as_mut()?.0.read()?;
        Some(glaze_ui::Image { width, height, pixels })
    }
    /// Match the canvas, bucketed by the caller so resizing does not churn children.
    pub fn configure(&mut self, size: (u32, u32), fps: u32) {
        if self.options == Some((size, fps)) { return; }
        self.stop();
        static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let name = format!("Local\\glaze.draft.{}.{}", std::process::id(), NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
        self.frames = match glaze_glass_ipc::Frames::open(&name, size) {
            Ok(frames) => Some((frames, name)),
            Err(error) => {
                self.error = Some(format!("Engine preview: {error:#}"));
                None
            }
        };
        self.options = Some((size, fps));
        self.attempted = None;
    }
    pub fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let (tx, rx) = std::sync::mpsc::channel();
            self.reaped = Some(rx);
            std::thread::spawn(move || {
                let _ = child.kill();
                let _ = child.wait();
                let _ = tx.send(());
            });
            self.attempted = None;
        }
    }
    pub fn reaping(&mut self) -> Option<std::sync::mpsc::Receiver<()>> {
        self.stop();
        self.reaped.take()
    }

    /// Restart after an engine update; an older engine is tried only once per executable.
    pub fn tick(&mut self, dir: &Path) {
        if let Some(child) = &mut self.child {
            match child.try_wait() {
                Ok(Some(status)) => {
                    self.error = Some(format!(
                        "Engine preview stopped ({status}). Update Glaze to preview this draft."
                    ));
                    self.child = None;
                }
                Err(error) => {
                    self.error = Some(error.to_string());
                    self.child = None;
                }
                Ok(None) => return,
            }
        }
        let Some(exe) = engine_exe() else {
            self.error = Some("Start the latest Glaze engine to preview this draft.".into());
            return;
        };
        let stamp = std::fs::metadata(&exe).ok().and_then(|m| m.modified().ok());
        if self.attempted.as_ref() == Some(&(exe.clone(), stamp)) {
            return;
        }
        self.attempted = Some((exe.clone(), stamp));
        let (size, fps) = self.options.unwrap_or(((1280, 720), 10));
        let frames = self.frames.as_ref().map(|(_, name)| name.as_str());
        match spawn(&exe, dir, size, fps, frames) {
            Ok(child) => {
                self.child = Some(child);
                self.error = None;
            }
            Err(error) => self.error = Some(format!("Engine preview: {error:#}")),
        }
    }
}
impl Drop for Preview {
    fn drop(&mut self) {
        self.stop();
    }
}

fn engine_exe() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("GLAZE_PREVIEW_ENGINE")
        .map(PathBuf::from)
        .filter(|p| p.is_file())
    {
        return Some(path);
    }
    let mut paths = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        for parent in exe.ancestors().skip(1) {
            paths.push(parent.join("glaze-wallpaper.exe"));
        }
    }
    #[cfg(debug_assertions)]
    paths.push(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/release/glaze-wallpaper.exe"),
    );
    paths.into_iter().find(|p| p.is_file())
}

fn spawn(exe: &Path, dir: &Path, size: (u32, u32), fps: u32, frames: Option<&str>) -> Result<Child> {
    let log = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .context("LOCALAPPDATA is unavailable")?
        .join("glaze/preview");
    std::fs::create_dir_all(&log)?;
    let name = dir.file_name().context("draft has no folder name")?;
    let stderr = std::fs::File::create(log.join(name).with_extension("log"))?;
    Command::new(exe)
        .arg("--preview")
        .arg(dir)
        .arg("--out")
        .arg(dir.join("preview.jpg"))
        .args(["--size", &format!("{}x{}", size.0, size.1), "--fps", &fps.to_string()])
        .args(frames.into_iter().flat_map(|name| ["--frames", name]))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(stderr)
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW: even a console dev build stays hidden.
        .spawn()
        .context("starting the headless engine")
}
