//! All disk access, process inspection and hashing stays on the measurement worker.
use super::*;
use anyhow::{Context, ensure};
use glaze_index::{Request, pipe};
use std::{
    collections::HashMap, fs, io::Read, os::windows::fs::MetadataExt, path::PathBuf,
    time::SystemTime,
};
use windows::{
    Win32::{
        Foundation::CloseHandle,
        System::{ProcessStatus::K32EnumProcesses, Threading::*},
        UI::Shell::*,
    },
    core::{PCWSTR, PWSTR},
};

pub const DAY: u32 = 86400;
pub fn seconds(t: SystemTime) -> u32 {
    t.duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        .min(u32::MAX as u64) as u32
}
pub fn kind(name: &str) -> usize {
    match name
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "jpg" | "jpeg" | "png" | "heic" | "raw" | "tiff" | "webp" | "gif" | "svg" | "avif"
        | "psd" => 0,
        "mp4" | "mkv" | "mov" | "webm" | "avi" | "m4v" | "wmv" => 1,
        "mp3" | "aac" | "flac" | "wav" | "ogg" | "m4a" => 2,
        "txt" | "pdf" | "doc" | "docx" | "odt" | "md" | "pptx" | "xlsx" | "csv" => 3,
        "rs" | "js" | "ts" | "tsx" | "html" | "css" | "py" | "cpp" | "cs" | "java" | "go"
        | "json" | "c" | "h" => 4,
        "zip" | "rar" | "7z" | "gz" | "tar" | "xz" | "iso" => 5,
        "msi" | "exe" | "msix" | "dll" | "appx" => 6,
        "sys" | "drv" | "efi" | "cat" => 7,
        _ => 8,
    }
}

fn lower(p: &Path) -> PathBuf {
    PathBuf::from(p.to_string_lossy().to_lowercase())
}
#[derive(Default)]
pub struct Guard {
    profile: PathBuf,
    protected: Vec<PathBuf>,
    running: Vec<PathBuf>,
    unknown: bool,
}
impl Guard {
    pub fn current() -> Self {
        let profile = lower(&PathBuf::from(
            std::env::var_os("USERPROFILE").unwrap_or_default(),
        ));
        let mut protected: Vec<_> = [
            "SystemRoot",
            "ProgramFiles",
            "ProgramFiles(x86)",
            "ProgramW6432",
            "ProgramData",
        ]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(|p| lower(Path::new(&p)))
        .collect();
        for dir in ["APPDATA", "LOCALAPPDATA"]
            .into_iter()
            .filter_map(std::env::var_os)
        {
            protected.push(lower(&Path::new(&dir).join("glaze")));
        }
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            protected.push(lower(dir));
        }
        let mut ids = vec![0u32; 16384];
        let mut bytes = 0;
        // SAFETY: buffers are sized in bytes for process IDs and UTF-16 units for image paths.
        let ok = unsafe { K32EnumProcesses(ids.as_mut_ptr(), (ids.len() * 4) as u32, &mut bytes) };
        let unknown =
            !ok.as_bool() || bytes as usize >= ids.len() * 4 || profile.as_os_str().is_empty();
        let mut running = Vec::new();
        let mut buf = vec![0; 32768];
        for &pid in ids.iter().take(bytes as usize / 4) {
            // SAFETY: only query image names. Close each acquired process handle immediately.
            unsafe {
                let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                    continue;
                };
                let mut len = buf.len() as u32;
                let read = QueryFullProcessImageNameW(
                    h,
                    PROCESS_NAME_WIN32,
                    PWSTR(buf.as_mut_ptr()),
                    &mut len,
                );
                let _ = CloseHandle(h);
                if read.is_ok() {
                    running.push(PathBuf::from(
                        String::from_utf16_lossy(&buf[..len as usize]).to_lowercase(),
                    ));
                }
            }
        }
        Self {
            profile,
            protected,
            running,
            unknown,
        }
    }
    pub fn reason(&self, path: &str) -> Option<&'static str> {
        let p = lower(Path::new(path));
        if !p.is_absolute()
            || p.parent().is_none()
            || path.starts_with(['\\', '/'])
            || p.components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Some("Only local items below a drive root can be recycled");
        }
        if self.unknown {
            return Some("Couldn’t check running apps");
        }
        if self.profile.starts_with(&p)
            || (self.profile.parent().is_some_and(|u| p.starts_with(u))
                && !p.starts_with(&self.profile))
        {
            return Some("This is a profile root or another person’s folder");
        }
        let mut parts = p.iter().skip(2).filter_map(|s| s.to_str());
        let first = parts.next().unwrap_or("");
        if matches!(
            first,
            "windows"
                | "program files"
                | "program files (x86)"
                | "programdata"
                | "system volume information"
                | "$recycle.bin"
                | "pagefile.sys"
                | "hiberfil.sys"
                | "swapfile.sys"
        ) || (first == "users"
            && (self.profile.as_os_str().is_empty() || !p.starts_with(&self.profile)))
            || self
                .protected
                .iter()
                .any(|dir| p.starts_with(dir) || dir.starts_with(&p))
            || p.iter().any(|s| s == "glaze")
        {
            return Some("Windows or Glaze needs this location");
        }
        if self.running.iter().any(|exe| exe.starts_with(&p)) {
            return Some("Close the running app first");
        }
        None
    }
    fn cache_running(&self, p: &str) -> bool {
        self.running
            .iter()
            .filter_map(|e| e.file_stem()?.to_str())
            .any(|stem| {
                p.split('\\').any(|s| {
                    s == stem
                        || s.strip_prefix('m') == Some(stem)
                        || s.strip_prefix(stem).is_some_and(|r| r.starts_with('-'))
                        || (stem == "msedge" && s == "edge")
                })
            })
    }
}

pub fn plain(p: &Path) -> Result<()> {
    let raw = p.to_string_lossy();
    ensure!(
        p.is_absolute() && !raw.starts_with(['\\', '/']),
        "Choose a local drive"
    );
    for part in p.ancestors() {
        let meta = fs::symlink_metadata(part)?;
        ensure!(
            meta.file_attributes() & 0x400 == 0,
            "Links and junctions are skipped"
        );
    }
    let full = fs::canonicalize(p)?;
    let expected = raw.replace('/', "\\");
    let expected = if shell::drive_root(&expected) {
        expected.as_str()
    } else {
        expected.trim_end_matches('\\')
    };
    ensure!(
        full.to_string_lossy()
            .trim_start_matches(r"\\?\")
            .eq_ignore_ascii_case(expected),
        "Choose the original path"
    );
    Ok(())
}

fn old_tree(path: String, depth: usize, left: &mut usize, cancel: &AtomicBool) -> Option<SizeTree> {
    if cancel.load(Ordering::Relaxed) || *left == 0 {
        return None;
    }
    *left -= 1;
    let mut hits = pipe::request(&Request::Sizes { path, limit: 100 }, 250)
        .ok()?
        .hits
        .into_iter();
    let mut tree = leaf(hits.next()?);
    for hit in hits {
        if tree.children.len() >= 18 {
            tree.remaining += 1;
            tree.remaining_bytes += hit.size;
            continue;
        }
        let expanded = (depth > 1 && hit.directory && !hit.excluded)
            .then(|| old_tree(hit.path.clone(), depth - 1, left, cancel))
            .flatten();
        tree.children.push(expanded.unwrap_or_else(|| leaf(hit)));
    }
    tree.remaining_bytes = tree
        .entry
        .size
        .saturating_sub(tree.children.iter().map(|n| n.entry.size).sum());
    Some(tree)
}

fn indexed(root: &str, cancel: &AtomicBool) -> Option<Report> {
    let path = root.to_owned();
    let tree = match pipe::request(
        &Request::Tree {
            path: path.clone(),
            depth: 4,
            limit: 20,
        },
        550,
    ) {
        Ok(r) => r.tree?,
        Err(_) => old_tree(path.clone(), 4, &mut 48, cancel)?,
    };
    if tree.entry.excluded || tree.entry.size == 0 && tree.entry.size_unknown {
        return None;
    }
    let largest = pipe::request(&Request::Largest { path, limit: 64 }, 450)
        .map(|r| r.hits)
        .unwrap_or_default();
    Some(Report {
        tree: Some(tree),
        largest,
        ..Report::default()
    })
}

#[derive(Default)]
pub struct Report {
    pub tree: Option<SizeTree>,
    pub largest: Vec<Hit>,
    pub suggestions: Vec<Suggestion>,
    pub kinds: [u64; 9],
    pub guard: Guard,
    pub space: Option<crate::model::DriveSpace>,
    pub bin: u64,
    pub scanned: bool,
    pub accessed: HashMap<String, u32>,
    pub note: String,
    pub blocked: HashMap<String, &'static str>,
}
#[derive(Clone)]
pub struct Suggestion {
    pub hit: Hit,
    pub safe: bool,
    pub why: String,
}

struct Scan<'a> {
    report: Report,
    now: u32,
    downloads: PathBuf,
    temp: PathBuf,
    count: usize,
    progress: &'a dyn Fn(usize),
    stop: &'a AtomicBool,
    duplicates: Option<HashMap<u64, Vec<PathBuf>>>,
    kept: usize,
    last: Instant,
}

fn leaf(entry: Hit) -> SizeTree {
    SizeTree {
        entry,
        children: vec![],
        remaining: 0,
        remaining_bytes: 0,
    }
}
fn keep<T>(rows: &mut Vec<T>, item: T, limit: usize, size: impl Fn(&T) -> u64) -> Option<T> {
    if rows.len() == limit && size(rows.last()?) >= size(&item) {
        return Some(item);
    }
    let i = rows.partition_point(|x| size(x) >= size(&item));
    rows.insert(i, item);
    if rows.len() > limit { rows.pop() } else { None }
}

fn project(dir: &Path) -> bool {
    [
        "Cargo.toml",
        "package.json",
        "pyproject.toml",
        "build.gradle",
        "pom.xml",
        "global.json",
        "CMakeLists.txt",
    ]
    .iter()
    .any(|name| dir.join(name).is_file())
        || fs::read_dir(dir).is_ok_and(|files| {
            files.flatten().any(|e| {
                matches!(
                    e.path().extension().and_then(|s| s.to_str()),
                    Some("csproj" | "sln" | "fsproj")
                )
            })
        })
}

impl Scan<'_> {
    fn offer(&mut self, hit: &Hit, safe: bool, why: String) {
        if hit.size == 0 || hit.size_unknown || self.report.guard.reason(&hit.path).is_some() {
            return;
        }
        let list = &mut self.report.suggestions;
        keep(
            list,
            Suggestion {
                hit: hit.clone(),
                safe,
                why,
            },
            256,
            |s| s.hit.size,
        );
    }
    fn suggest(&mut self, h: &Hit, latest: u32, parent_project: bool) {
        let path = Path::new(&h.path);
        let p_path = lower(path);
        let p = p_path.to_string_lossy();
        let age = self.now.saturating_sub(latest) / DAY;
        let name = h.name.to_ascii_lowercase();
        let k = kind(&name);
        let (safe, why) = if h.directory {
            if [
                r"\.npm\_cacache",
                r"\npm-cache",
                r"\pnpm\store",
                r"\pnpm-store",
                r"\.bun\install\cache",
                r"\.cargo\registry\cache",
                r"\.cargo\registry\src",
                r"\pip\cache",
                r"\.nuget\packages",
                r"\.gradle\caches",
            ]
            .iter()
            .any(|s| p.ends_with(s))
            {
                (true, "Package cache · downloads again")
            } else if matches!(
                name.as_str(),
                "cache" | "code cache" | "gpucache" | "cache2" | "shadercache"
            ) && p.contains(r"\appdata\")
                && !self.report.guard.cache_running(&p)
            {
                (true, "App cache · rebuilds automatically")
            } else if parent_project && age >= 60 {
                (false, "Inactive project · rebuild or reinstall")
            } else {
                return;
            }
        } else if age > 7 && p_path.starts_with(&self.temp) {
            (true, "Temporary · over a week old")
        } else if name.ends_with(".dmp") || name.ends_with(".mdmp") {
            (false, "Crash report · keep for debugging")
        } else if k == 5 && path.with_extension("").is_dir() {
            (false, "Matching folder · check extraction")
        } else if p_path.starts_with(&self.downloads)
            && (k == 5
                || name.ends_with(".msi")
                || name.ends_with(".exe")
                || name.ends_with(".msix"))
            && age > 30
        {
            (false, "Old download · keep if needed")
        } else if k == 1 && h.size >= 500_000_000 {
            (false, "Large video · check your backup")
        } else if age >= 365
            && h.size >= 10_000_000
            && fs::symlink_metadata(path)
                .and_then(|m| m.accessed())
                .is_ok_and(|t| self.now.saturating_sub(seconds(t)) / DAY >= 365)
        {
            (false, "Untouched for a year · check first")
        } else {
            return;
        };
        self.offer(h, safe, why.into());
    }

    fn visit(&mut self, path: &Path, depth: usize) -> Result<SizeTree> {
        ensure!(!self.stop.load(Ordering::Relaxed), "Canceled");
        let m = fs::symlink_metadata(path)?;
        ensure!(
            m.file_attributes() & 0x400 == 0 && depth < 96,
            "Skipped link or deep folder"
        );
        let full = path.to_str().context("Unsupported name")?;
        let modified = m.modified().map(seconds).unwrap_or(self.now);
        let mut tree = leaf(Hit {
            name: path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(full)
                .into(),
            path: full.into(),
            directory: m.is_dir(),
            size: 0,
            files: 0,
            modified,
            size_unknown: false,
            excluded: false,
        });
        let h = &mut tree.entry;
        if !m.is_dir() {
            h.files = 1;
            h.size = m.len();
            self.count += 1;
            if self.last.elapsed().as_millis() > 150 {
                (self.progress)(self.count);
                self.last = Instant::now();
            }
            self.report.kinds[kind(&h.name)] += h.size;
            if self.report.largest.len() < 64
                || self.report.largest.last().is_some_and(|e| e.size < h.size)
            {
                keep(&mut self.report.largest, h.clone(), 64, |e| e.size);
            }
            if let Some(groups) = &mut self.duplicates
                && h.size > 0
                && m.file_attributes() & (0x1000 | 0x40000 | 0x400000) == 0
            {
                if self.kept < 150_000 {
                    groups.entry(h.size).or_default().push(path.into());
                    self.kept += 1;
                } else {
                    self.report.note = "Compared the first 150,000 files. Zoom in for more.".into();
                }
            }
            self.suggest(h, modified, false);
            return Ok(tree);
        }
        let mut builds = Vec::new();
        for entry in fs::read_dir(path)? {
            ensure!(!self.stop.load(Ordering::Relaxed), "Canceled");
            let Ok(e) = entry else {
                h.size_unknown = true;
                continue;
            };
            let child = e.path();
            // A link or junction takes no space here, and what it points to is measured there.
            if e.file_type().is_ok_and(|t| t.is_symlink()) {
                continue;
            }
            if e.file_name().eq_ignore_ascii_case("$Recycle.Bin") {
                h.size_unknown = true;
                continue;
            }
            let Ok(branch) = self.visit(&child, depth + 1) else {
                h.size_unknown = true;
                continue;
            };
            let item = &branch.entry;
            h.modified = h.modified.max(item.modified);
            h.size += item.size;
            h.files = h.files.saturating_add(item.files);
            h.size_unknown |= item.size_unknown;
            if item.directory
                && matches!(
                    item.name.to_ascii_lowercase().as_str(),
                    "node_modules" | "target" | "bin" | "obj" | ".next" | "dist"
                )
            {
                builds.push(item.clone());
            }
            if depth < 4
                && let Some(small) = keep(&mut tree.children, branch, [32, 14, 7, 4][depth], |n| {
                    n.entry.size
                }) {
                    tree.remaining += 1;
                    tree.remaining_bytes += small.entry.size;
                }
        }
        if !builds.is_empty() && !h.size_unknown && project(path) {
            for b in builds {
                self.suggest(&b, h.modified, true);
            }
        }
        self.suggest(h, h.modified, false);
        Ok(tree)
    }

    fn duplicates(&mut self) -> Result<()> {
        let groups = self.duplicates.take().unwrap_or_default();
        let mut n = 0;
        for (size, paths) in groups.into_iter().filter(|(_, g)| g.len() > 1) {
            let mut prefixes: HashMap<_, Vec<_>> = HashMap::new();
            for path in paths {
                ensure!(!self.stop.load(Ordering::Relaxed), "Canceled");
                if let Ok(hash) = digest(&path, 65536, self.stop) {
                    prefixes.entry(hash).or_default().push(path);
                }
                n += 1;
                if self.last.elapsed().as_millis() > 150 {
                    (self.progress)(n);
                    self.last = Instant::now();
                }
            }
            for group in prefixes.into_values().filter(|g| g.len() > 1) {
                let mut seen: HashMap<[u8; 32], String> = HashMap::new();
                for path in group {
                    ensure!(!self.stop.load(Ordering::Relaxed), "Canceled");
                    let Ok(hash) = digest(&path, size, self.stop) else {
                        continue;
                    };
                    if let Some(original) = seen.get(&hash) {
                        let modified = fs::symlink_metadata(&path)?
                            .modified()
                            .map(seconds)
                            .unwrap_or(0);
                        let hit = Hit {
                            path: path.to_string_lossy().into(),
                            name: path
                                .file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into(),
                            size,
                            modified,
                            directory: false,
                            files: 1,
                            excluded: false,
                            size_unknown: false,
                        };
                        let label = Path::new(original)
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or(original.as_str());
                        self.offer(&hit, false, format!("Same contents as {label}"));
                    } else {
                        seen.insert(hash, path.display().to_string());
                    }
                }
            }
        }
        Ok(())
    }
}

fn digest(path: &Path, limit: u64, stop: &AtomicBool) -> Result<[u8; 32]> {
    use sha2::{Digest, Sha256};
    plain(path)?;
    let mut input = fs::File::open(path)?.take(limit);
    let mut sha = Sha256::new();
    let mut buf = [0; 65536];
    loop {
        ensure!(!stop.load(Ordering::Relaxed), "Canceled");
        let n = input.read(&mut buf)?;
        if n == 0 {
            return Ok(sha.finalize().into());
        }
        sha.update(&buf[..n]);
    }
}

pub fn measure(
    root: &str,
    mode: Mode,
    stop: &AtomicBool,
    progress: &dyn Fn(usize),
) -> Result<Report> {
    // SAFETY: lower only this disposable worker's priority.
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
    plain(Path::new(root))?;
    let mut report = if mode == Mode::Map {
        indexed(root, stop)
    } else {
        None
    }
    .unwrap_or_default();
    report.guard = Guard::current();
    report.space = shell::drive_space(root);
    let mut bin = SHQUERYRBINFO {
        cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: ask for the current person's bin across all drives, as in the Empty dialog.
    if unsafe { SHQueryRecycleBinW(PCWSTR::null(), &mut bin) }.is_ok() {
        report.bin = bin.i64Size.max(0) as u64;
    }
    if report.tree.is_none() {
        let norm = |p: PathBuf| {
            let p = fs::canonicalize(&p)
                .map(|c| PathBuf::from(c.to_string_lossy().trim_start_matches(r"\\?\")))
                .unwrap_or(p);
            lower(&p)
        };
        let mut scan = Scan {
            report,
            now: seconds(SystemTime::now()),
            downloads: shell::known_folder(&FOLDERID_Downloads)
                .map(|p| norm(PathBuf::from(p)))
                .unwrap_or_else(|| PathBuf::from(r"?:\")),
            temp: norm(std::env::temp_dir()),
            count: 0,
            stop,
            progress,
            duplicates: (mode == Mode::Duplicates).then(HashMap::new),
            kept: 0,
            last: Instant::now(),
        };
        let tree = scan.visit(Path::new(root), 0)?;
        if mode == Mode::Duplicates {
            scan.duplicates()?;
        }
        report = scan.report;
        report.tree = Some(tree);
        report.scanned = true;
        report.suggestions.sort_by_key(|s| !s.safe);
    } else if let Some(tree) = &report.tree {
        fn tally(n: &SizeTree, kinds: &mut [u64; 9]) {
            if !n.entry.directory {
                kinds[kind(&n.entry.name)] += n.entry.size;
            } else {
                for c in &n.children {
                    tally(c, kinds);
                }
            }
        }
        tally(tree, &mut report.kinds);
    }
    fn times(
        n: &SizeTree,
        map: &mut HashMap<String, u32>,
        stop: &AtomicBool,
        guard: &Guard,
        blocked: &mut HashMap<String, &'static str>,
    ) {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        if let Some(reason) = guard.reason(&n.entry.path) {
            blocked.insert(n.entry.path.clone(), reason);
        }
        if let Ok(m) = fs::symlink_metadata(&n.entry.path)
            && let Ok(t) = m.accessed()
        {
            map.insert(n.entry.path.clone(), seconds(t));
        }
        for child in &n.children {
            times(child, map, stop, guard, blocked);
        }
    }
    if let Some(tree) = &report.tree {
        times(
            tree,
            &mut report.accessed,
            stop,
            &report.guard,
            &mut report.blocked,
        );
    }
    for h in &report.largest {
        if let Some(reason) = report.guard.reason(&h.path) {
            report.blocked.insert(h.path.clone(), reason);
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scan_skips_junctions_and_guard_blocks_protected_and_running_locations() -> Result<()> {
        let root = PathBuf::from(r"D:\glaze-targets\round8\storage-junction-test")
            .join(format!("p-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let real = root.join("real");
        let target = root.join("outside");
        fs::create_dir_all(&real)?;
        fs::create_dir_all(&target)?;
        fs::write(real.join("inside.bin"), vec![1u8; 4096])?;
        fs::write(target.join("big.bin"), vec![2u8; 900_000])?;
        let link = real.join("link");
        let status = std::process::Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                link.to_str().unwrap(),
                target.to_str().unwrap(),
            ])
            .output()?;
        assert!(status.status.success(), "mklink /J failed");
        let stop = AtomicBool::new(false);
        let report = measure(real.to_str().unwrap(), Mode::Scan, &stop, &|_| {})?;
        assert_eq!(
            report.tree.as_ref().unwrap().entry.size,
            4096,
            "junction target bytes must never be counted"
        );
        assert!(
            !report.tree.as_ref().unwrap().entry.size_unknown,
            "a folder with links in it can still be cleared"
        );
        assert!(plain(&link).is_err(), "junction itself must be rejected");
        let guard = Guard::current();
        let exe = std::env::current_exe()?;
        assert!(guard.reason(exe.to_str().unwrap()).is_some());
        assert!(
            guard
                .reason(exe.parent().unwrap().to_str().unwrap())
                .is_some()
        );
        if let Ok(profile) = std::env::var("USERPROFILE") {
            assert!(guard.reason(&profile).is_some());
        }
        for p in [
            r"C:\",
            r"C:\Windows",
            r"C:\Program Files",
            r"C:\Program Files (x86)",
            r"C:\ProgramData",
            r"C:\pagefile.sys",
            r"C:\hiberfil.sys",
            r"\\server\share\file.txt",
            r"C:\Users\me\..\Windows",
        ] {
            assert!(guard.reason(p).is_some(), "{p}");
        }
        // Remove the junction directory entry (not target) before cleaning up.
        fs::remove_dir(&link)?;
        fs::remove_dir_all(&root)?;
        Ok(())
    }

    #[test]
    fn scan_counts_real_bytes_and_checks_both_hash_passes() -> Result<()> {
        let root = PathBuf::from(r"D:\glaze-targets\round8\storage-measure-test")
            .join(format!("p-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root)?;
        let mut bytes = vec![7; 65537];
        fs::write(root.join("one.bin"), &bytes)?;
        fs::write(root.join("two.bin"), &bytes)?;
        bytes[65536] = 8;
        fs::write(root.join("three.bin"), &bytes)?;
        let stop = AtomicBool::new(false);
        let report = measure(root.to_str().unwrap(), Mode::Duplicates, &stop, &|_| {})?;
        assert_eq!(report.tree.unwrap().entry.size, 65537 * 3);
        assert_eq!(report.suggestions.len(), 1);
        assert!(!report.suggestions[0].safe);
        stop.store(true, Ordering::Relaxed);
        assert!(digest(&root.join("one.bin"), 65537, &stop).is_err());
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
