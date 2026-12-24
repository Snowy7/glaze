//! Archive operations run on the Files worker. Never merge into an existing folder.
mod windows_tar;
use anyhow::{Context, Result, bail, ensure};
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

const MAX_ITEMS: usize = 50_000;
const MAX_BYTES: u64 = 8 << 30;

fn relative(name: &str) -> Result<PathBuf> {
    let mut path = PathBuf::new();
    for (n, part) in name
        .strip_suffix('/')
        .unwrap_or(name)
        .split('/')
        .enumerate()
    {
        ensure!(
            n < 96 && !part.is_empty() && !part.contains(['\\', ':']),
            "Invalid archive path"
        );
        crate::shell::validate_name(part)?;
        path.push(part);
    }
    ensure!(
        !path.as_os_str().is_empty() && path.is_relative(),
        "Invalid archive path"
    );
    Ok(path)
}

fn plain(path: &Path) -> Result<fs::Metadata> {
    let meta = path.symlink_metadata()?;
    ensure!(
        meta.file_attributes() & 0x400 == 0,
        "Links and junctions are not supported"
    );
    Ok(meta)
}

struct Input {
    path: PathBuf,
    name: String,
    len: u64,
}

impl Input {
    fn write(&self, zip: &mut ZipWriter<impl io::Write + io::Seek>) -> Result<()> {
        let reader = File::open(&self.path)?;
        zip.start_file(&self.name, SimpleFileOptions::default())?;
        let written = io::copy(&mut reader.take(self.len + 1), zip)?;
        ensure!(written == self.len, "A file changed during compression");
        Ok(())
    }
}

// Compress independent batches in memory, then append the completed streams in
// order. Large files go straight to disk so memory never scales with ZIP size.
fn flush_batch(zip: &mut ZipWriter<File>, batch: &mut Vec<Input>) -> Result<()> {
    let cores = std::thread::available_parallelism().map_or(1, usize::from).min(32);
    if cores == 1 || batch.len() < 2 {
        for entry in batch.drain(..) {
            entry.write(zip)?;
        }
        return Ok(());
    }
    std::thread::scope(|scope| -> Result<()> {
        let mut workers = Vec::new();
        for group in batch.chunks(batch.len().div_ceil(cores)) {
            workers.push(std::thread::Builder::new().name("files-zip".into())
                .spawn_scoped(scope, move || -> Result<_> {
                    let mut part = ZipWriter::new(io::Cursor::new(Vec::new()));
                    for entry in group {
                        entry.write(&mut part)?;
                    }
                    Ok(ZipArchive::new(part.finish()?)?)
                })?);
        }
        for worker in workers {
            let part = worker.join().map_err(|_| anyhow::anyhow!("ZIP worker stopped"))??;
            zip.merge_archive(part)?;
        }
        Ok(())
    })?;
    batch.clear();
    Ok(())
}

fn compress(paths: &[String], file: File) -> Result<()> {
    let mut zip = ZipWriter::new(file);
    let mut pending = Vec::new();
    let mut seen = HashSet::new();
    for path in paths {
        let path = Path::new(path);
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .context("Select files or folders, not a drive")?;
        pending.push((path.to_owned(), name.to_owned()));
    }
    let mut bytes = 0;
    let mut batch = Vec::new();
    let mut buffered = 0;
    let options = SimpleFileOptions::default();
    while let Some((path, name)) = pending.pop() {
        relative(&name)?;
        ensure!(
            seen.insert(name.to_lowercase()),
            "Duplicate name in selection"
        );
        ensure!(
            seen.len() + pending.len() <= MAX_ITEMS,
            "Too many items for a ZIP"
        );
        let meta = plain(&path)?;
        if meta.is_dir() {
            zip.add_directory(format!("{name}/"), options)?;
            for entry in fs::read_dir(&path)? {
                let entry = entry?;
                let leaf = entry
                    .file_name()
                    .into_string()
                    .map_err(|_| anyhow::anyhow!("Invalid filename"))?;
                pending.push((entry.path(), format!("{name}/{leaf}")));
                ensure!(
                    pending.len() + seen.len() <= MAX_ITEMS,
                    "Too many items for a ZIP"
                );
            }
        } else {
            let len = meta.len();
            ensure!(len <= MAX_BYTES - bytes, "ZIP input exceeds 8 GiB");
            bytes += len;
            if buffered + len > 16 << 20 || batch.len() >= 2048 {
                flush_batch(&mut zip, &mut batch)?;
                buffered = 0;
            }
            let entry = Input { path, name, len };
            if len > 8 << 20 {
                entry.write(&mut zip)?;
            } else {
                batch.push(entry);
                buffered += len;
            }
        }
    }
    flush_batch(&mut zip, &mut batch)?;
    zip.finish()?.sync_all()?;
    Ok(())
}

pub fn supported(path: &str) -> bool {
    crate::shell::zip(path) || windows_tar::supported(Path::new(path))
}

#[derive(serde::Serialize)]
pub struct Member {
    name: String,
    folder: bool,
    bytes: u64,
}

pub fn list(path: &Path) -> Result<Vec<Member>> {
    ensure!(path.is_absolute() && plain(path)?.is_file(), "Choose an archive");
    if windows_tar::supported(path) {
        return windows_tar::list(path);
    }
    let mut zip = ZipArchive::new(File::open(path)?)?;
    ensure!(zip.len() <= MAX_ITEMS, "Too many ZIP entries");
    let mut left = 8usize << 20;
    (0..zip.len()).map(|i| {
        let entry = zip.by_index_raw(i)?;
        left = left.checked_sub(entry.name().len()).context("Too many archive names")?;
        Ok(Member { name: entry.name().into(), folder: entry.is_dir(), bytes: entry.size() })
    }).collect()
}

/// A virtual folder inside a non-ZIP archive. Probe paths only on the folder worker.
pub fn source(path: &Path) -> Option<&Path> {
    path.ancestors().find(|p| windows_tar::supported(p) && p.is_file())
}

pub fn virtual_path(path: &str) -> bool {
    Path::new(path).ancestors().any(windows_tar::supported)
}

pub fn browse(source: &Path, path: &Path) -> Result<Vec<crate::model::Entry>> {
    use crate::model::{Entry, Size};
    let inside = path.strip_prefix(source)?;
    let mut rows = Vec::new();
    let mut seen = HashSet::new();
    let mut found = inside.as_os_str().is_empty();
    for member in list(source)? {
        let relative = relative(&member.name)?;
        let Ok(rest) = relative.strip_prefix(inside) else { continue };
        let mut parts = rest.iter();
        let Some(name) = parts.next() else {
            found |= member.folder;
            continue;
        };
        found = true;
        let name = name.to_string_lossy();
        if !seen.insert(name.to_lowercase()) { continue; }
        let directory = member.folder || parts.next().is_some();
        rows.push(Entry {
            path: path.join(name.as_ref()).to_string_lossy().into_owned(),
            name: name.into_owned(), directory,
            size: (!directory).then_some(Size::Exact(member.bytes)),
            modified: 0, kind: if directory { "Folder" } else { "File" }.into(),
            hidden: false, from: None,
        });
    }
    ensure!(found, "Folder not found in archive");
    Ok(rows)
}

fn output(root: &Path, name: &str, zone: Option<&[u8]>) -> Result<File> {
    let target = root.join(relative(name)?);
    fs::create_dir_all(target.parent().context("Missing parent")?)?;
    let output = File::create_new(&target)?;
    if let Some(mark) = zone {
        fs::write(format!("{}:Zone.Identifier", target.display()), mark)?;
    }
    Ok(output)
}

fn unpack(source: &Path, root: &Path) -> Result<()> {
    plain(source)?;
    let zone = match File::open(format!("{}:Zone.Identifier", source.display())) {
        Ok(input) => {
            let mut data = Vec::new();
            input.take(65537).read_to_end(&mut data)?;
            ensure!(data.len() <= 65536, "Invalid zone information");
            Some(data)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e.into()),
    };
    if windows_tar::supported(source) {
        return windows_tar::unpack(source, root, zone.as_deref());
    }
    let mut zip = ZipArchive::new(File::open(source)?)?;
    ensure!(zip.len() <= MAX_ITEMS, "Too many ZIP entries");
    let mut bytes = 0;
    for i in 0..zip.len() {
        let entry = zip.by_index(i)?;
        ensure!(!entry.is_symlink(), "Links are not supported");
        if entry.is_dir() {
            fs::create_dir_all(root.join(relative(entry.name())?))?;
            continue;
        }
        let len = entry.size();
        ensure!(len <= MAX_BYTES - bytes, "Expanded ZIP exceeds 8 GiB");
        let mut output = output(root, entry.name(), zone.as_deref())?;
        let actual = io::copy(&mut entry.take(len + 1), &mut output)?;
        ensure!(actual == len, "Invalid ZIP entry size");
        bytes += actual;
    }
    Ok(())
}

/// A recently written file or one of a new folder's children can still be open
/// without delete sharing. Wait only on the operation worker, for at most 575 ms.
/// A concurrent creator wins the name and the caller selects the next one.
fn publish_new(source: &Path, target: &Path) -> Result<bool> {
    use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION};
    use windows::{Win32::Storage::FileSystem::MoveFileW, core::HSTRING};

    let from = HSTRING::from(source.as_os_str());
    let to = HSTRING::from(target.as_os_str());
    let mut delays = [15, 35, 75, 150, 300].into_iter();
    loop {
        // SAFETY: the paths live through this call. MoveFileW never replaces the target.
        let Err(error) = (unsafe { MoveFileW(&from, &to) }) else {
            return Ok(true);
        };
        if target.try_exists()? {
            return Ok(false);
        }
        if (error.code() == ERROR_ACCESS_DENIED.to_hresult()
            || error.code() == ERROR_SHARING_VIOLATION.to_hresult())
            && let Some(delay) = delays.next()
        {
            std::thread::sleep(std::time::Duration::from_millis(delay));
            continue;
        }
        return Err(error)
            .context("Could not move the finished archive or extracted folder into place");
    }
}

pub fn run(paths: &[String], extract: bool) -> Result<PathBuf> {
    let first = Path::new(paths.first().context("Select a file or folder")?);
    let parent = first
        .parent()
        .filter(|_| first.is_absolute())
        .context("Choose a local folder")?;
    ensure!(
        paths.iter().all(|p| Path::new(p).parent() == Some(parent)),
        "Choose items in one folder"
    );
    let base = if paths.len() > 1 {
        "Archive"
    } else if !extract && first.is_dir() {
        first
            .file_name()
            .and_then(|s| s.to_str())
            .context("Missing folder name")?
    } else {
        first
            .file_stem()
            .and_then(|s| s.to_str())
            .context("Missing filename")?
    };
    let base = if extract && base.to_ascii_lowercase().ends_with(".tar") && windows_tar::supported(first) {
        &base[..base.len()-4]
    } else { base };
    crate::shell::validate_name(base)?;
    let id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_nanos();
    let stage = parent.join(format!(".glaze-{}-{id}.part", std::process::id()));
    let result = if extract {
        ensure!(paths.len() == 1 && supported(&paths[0]), "Choose one supported archive");
        fs::create_dir(&stage)?;
        unpack(first, &stage)
    } else {
        compress(paths, File::create_new(&stage)?)
    };
    let publish = || -> Result<PathBuf> {
        result?;
        // Archives made from a single folder already contain their enclosing directory.
        let inner = stage.join(base);
        let unwrap = extract && inner.is_dir() && fs::read_dir(&stage)?.nth(1).is_none();
        let item = if unwrap { &inner } else { &stage };
        let ext = if extract { "" } else { ".zip" };
        for i in 1..=999 {
            let target = parent.join(if i == 1 {
                format!("{base}{ext}")
            } else {
                format!("{base} ({i}){ext}")
            });
            if target.try_exists()? || !publish_new(item, &target)? {
                continue;
            }
            if unwrap {
                let _ = fs::remove_dir(&stage);
            }
            return Ok(target);
        }
        bail!("No unused output name")
    };
    let done = publish();
    if done.is_err() {
        if extract {
            let _ = fs::remove_dir_all(&stage);
        } else {
            let _ = fs::remove_file(&stage);
        }
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn zip_roundtrip_preserves_empty_folders_and_existing_targets() -> Result<()> {
        let root = std::env::temp_dir().join(format!(
            "glaze-zip-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        fs::create_dir(&root)?;
        let folder = root.join("Example.v1");
        fs::create_dir_all(folder.join("empty"))?;
        fs::write(folder.join("notes.txt"), "one")?;
        for i in 0..50 {
            fs::write(folder.join(format!("{i}.txt")), format!("note {i}"))?;
        }
        let zip = run(&[folder.display().to_string()], false)?;
        fs::write(folder.join("notes.txt"), "two")?;
        let restored = run(&[zip.display().to_string()], true)?;
        assert!(restored.join("empty").is_dir());
        for i in 0..50 {
            assert_eq!(fs::read_to_string(restored.join(format!("{i}.txt")))?, format!("note {i}"));
        }
        assert_eq!(fs::read_to_string(restored.join("notes.txt"))?, "one");
        assert_eq!(fs::read_to_string(folder.join("notes.txt"))?, "two");
        fs::remove_dir_all(root)?;
        Ok(())
    }
    #[test]
    fn publish_waits_for_a_reader_and_never_replaces_a_racing_target() -> Result<()> {
        use std::os::windows::fs::OpenOptionsExt;

        let root = std::env::temp_dir().join(format!(
            "glaze-publish-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        fs::create_dir(&root)?;
        let stage = root.join("new.part");
        let target = root.join("one.zip");
        fs::write(&stage, b"new")?;
        fs::write(&target, b"original")?;
        assert!(!publish_new(&stage, &target)?);
        assert_eq!(fs::read(&target)?, b"original");
        let reader = File::options().read(true).share_mode(0).open(&stage)?;
        let release = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(60));
            drop(reader);
        });
        let next = root.join("two.zip");
        let result = publish_new(&stage, &next);
        release.join().unwrap();
        assert!(result?);
        assert_eq!(fs::read(next)?, b"new");
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn paths_are_confined_to_the_new_folder() {
        for name in [
            "/absolute",
            "../x",
            "a/../b",
            "a/./b",
            "NUL.txt",
            "AUX .log",
            "LPT\u{b9}.txt",
            "CONOUT$",
            "x:y",
            "C:/file",
            "\\root",
            "a//b",
        ] {
            assert!(relative(name).is_err(), "{name}");
        }
    }
}
