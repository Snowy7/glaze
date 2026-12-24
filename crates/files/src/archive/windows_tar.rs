//! Windows supplies libarchive. List first, then stream *only bytes* through stdout.
//! tar never receives a destination and cannot create links or interpret output paths.
use super::{MAX_BYTES, MAX_ITEMS, Member, output, relative};
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, File},
    io::{self, BufRead, BufReader, Read},
    os::windows::{fs::OpenOptionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{ChildStdout, Command, Stdio},
    time::{Duration, Instant},
};
use windows::Win32::{
    Storage::FileSystem::FILE_SHARE_READ, System::SystemInformation::GetSystemDirectoryW,
};

const LIST_LIMIT: u64 = 12 << 20;
const UNREADABLE: &str =
    "Windows could not read this archive. Its format or compression may not be supported.";

pub(super) fn supported(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    let name = name.to_ascii_lowercase();
    [
        ".7z", ".rar", ".tar", ".tar.gz", ".tar.xz", ".tar.zst", ".tgz", ".txz", ".tzst",
    ]
    .iter()
    .any(|suffix| name.ends_with(suffix))
}

fn system() -> Result<PathBuf> {
    let mut buf = [0u16; 512];
    // SAFETY: Windows receives the capacity of this writable buffer.
    let len = unsafe { GetSystemDirectoryW(Some(&mut buf)) } as usize;
    ensure!(
        len > 0 && len < buf.len(),
        "Windows archive support is unavailable"
    );
    Ok(PathBuf::from(String::from_utf16(&buf[..len])?))
}

fn read<T: Send>(
    source: &Path,
    args: &[&str],
    seconds: u64,
    consume: impl FnOnce(ChildStdout) -> Result<T> + Send,
) -> Result<T> {
    let system = system()?;
    let mut child = Command::new(system.join("tar.exe"))
        .current_dir(system)
        .args(args)
        .arg(source)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .stdout(Stdio::piped())
        .creation_flags(0x08000000)
        .spawn()
        .context("Windows archive support is unavailable")?;
    let start = Instant::now();
    let result = std::thread::scope(|scope| -> Result<T> {
        let stdout = child.stdout.take().context(UNREADABLE)?;
        let reader = std::thread::Builder::new()
            .name("archive-stream".into())
            .spawn_scoped(scope, move || consume(stdout))?;
        loop {
            if reader.is_finished() {
                break;
            }
            if start.elapsed() >= Duration::from_secs(seconds) {
                let _ = child.kill();
                anyhow::bail!("Windows took too long to read the archive");
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        reader.join().map_err(|_| anyhow::anyhow!(UNREADABLE))?
    });
    if result.is_ok() {
        while start.elapsed() < Duration::from_secs(seconds) {
            if let Ok(Some(status)) = child.try_wait() {
                ensure!(status.success(), UNREADABLE);
                return result;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    result.and_then(|_| anyhow::bail!("Windows took too long to read the archive"))
}

fn lines(source: &Path, args: &[&str]) -> Result<Vec<String>> {
    read(source, args, 20, |stdout| {
        let mut input = BufReader::new(stdout.take(LIST_LIMIT + 1));
        let mut lines = Vec::new();
        loop {
            let mut line = String::new();
            if input
                .read_line(&mut line)
                .context("Windows could not read these file names")?
                == 0
            {
                break;
            }
            ensure!(
                lines.len() < MAX_ITEMS && input.get_ref().limit() != 0,
                "Archive listing is too large"
            );
            ensure!(line.ends_with('\n'), UNREADABLE);
            line.pop();
            if line.ends_with('\r') {
                line.pop();
            }
            lines.push(line);
        }
        Ok(lines)
    })
}

pub(super) fn list(source: &Path) -> Result<Vec<Member>> {
    // Match the exact name separately. Owner/group text, dates and spaces in a name
    // must never decide where the next file's bytes start.
    let names = lines(source, &["-tf"])?;
    let details = lines(source, &["-tv", "--numeric-owner", "-f"])?;
    members(names, details)
}

fn members(names: Vec<String>, details: Vec<String>) -> Result<Vec<Member>> {
    ensure!(names.len() == details.len(), UNREADABLE);
    let mut left = MAX_BYTES;
    let mut entries = Vec::new();
    for (name, detail) in names.into_iter().zip(details) {
        let kind = detail.as_bytes().first();
        ensure!(
            matches!(kind, Some(b'-' | b'd')),
            "Links and special files are not supported"
        );
        let folder = kind == Some(&b'd');
        let fields = detail.strip_suffix(&name).context(UNREADABLE)?;
        let bytes = fields
            .split_ascii_whitespace()
            .nth(4)
            .context(UNREADABLE)?
            .parse::<u64>()
            .context(UNREADABLE)?;
        ensure!(!folder || bytes == 0, UNREADABLE);
        left = left
            .checked_sub(bytes)
            .context("Expanded archive exceeds 8 GiB")?;
        if folder && matches!(name.as_str(), "." | "./") {
            continue;
        }
        let name = name.strip_prefix("./").unwrap_or(&name);
        relative(name).context("The archive contains an unsafe or unsupported name")?;
        entries.push(Member {
            name: name.to_owned(),
            folder,
            bytes,
        });
    }
    Ok(entries)
}

pub(super) fn unpack(source: &Path, root: &Path, zone: Option<&[u8]>) -> Result<()> {
    // Deny writes and renames across both listings and the data pass.
    let _source = File::options()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(source)?;
    let entries = list(source)?;
    read(source, &["-xOf"], 120, |stdout| {
        let mut data = BufReader::new(stdout);
        for entry in entries {
            if entry.folder {
                fs::create_dir_all(root.join(relative(&entry.name)?))?;
            } else {
                let mut file = output(root, &entry.name, zone)?;
                let copied = io::copy(&mut data.by_ref().take(entry.bytes), &mut file)?;
                ensure!(copied == entry.bytes, UNREADABLE);
            }
        }
        ensure!(data.fill_buf()?.is_empty(), "Unexpected data in archive");
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{archive, shell};

    #[test]
    fn refuse_unsafe_members_before_creating_any_files() {
        for (kind, bytes, name) in [
            ("l", 0, "link -> file"),
            ("h", 0, "hard link to file"),
            ("-", 1, "../file"),
            ("-", 1, "/file"),
            ("-", 1, "dir/CON.log"),
            ("-", MAX_BYTES + 1, "large"),
        ] {
            let row = format!("{kind}rw-r--r-- 0 0 0 {bytes} Jan 01 1970 {name}");
            assert!(members(vec![name.into()], vec![row]).is_err(), "{name}");
        }
    }

    #[test]
    fn windows_archives_browse_and_extract_the_same_bytes() -> Result<()> {
        let root = std::env::temp_dir().join(format!(
            "glaze-tar-{}-{}",
            std::process::id(),
            crate::trash::now()
        ));
        fs::create_dir(&root)?;
        let folder = root.join("sample");
        fs::create_dir(&folder)?;
        let bytes: Vec<u8> = (0..=255).collect();
        fs::write(folder.join("one file"), &bytes)?;
        fs::write(folder.join("two"), "second")?;
        for (ext, flags) in [
            ("tar", &[][..]),
            ("7z", &["--format=7zip"]),
            ("tar.gz", &["-z"]),
            ("tar.xz", &["-J"]),
            ("tar.zst", &["--zstd"]),
        ] {
            let file = root.join(format!("sample.{ext}"));
            let status = Command::new(system()?.join("tar.exe"))
                .arg("-c")
                .args(flags)
                .arg("-f")
                .arg(&file)
                .arg("-C")
                .arg(&root)
                .arg("sample")
                .creation_flags(0x08000000)
                .status()?;
            if !status.success() && ext != "tar" {
                continue;
            }
            let path = file.display().to_string();
            let location = shell::resolve(&path, None)?;
            assert!(!location.filesystem);
            let rows = shell::enumerate(&location, || false, |_| {})?;
            assert_eq!(rows.len(), 1);
            let nested = shell::resolve(&rows[0].path, None)?;
            assert_eq!(shell::enumerate(&nested, || false, |_| {})?.len(), 2);
            let mark = b"[ZoneTransfer]\r\nZoneId=3\r\n";
            fs::write(format!("{path}:Zone.Identifier"), mark)?;
            let output = archive::run(&[path], true)?;
            assert_eq!(fs::read(output.join("two:Zone.Identifier"))?, mark);
            assert_ne!(output, folder);
            assert_eq!(fs::read(output.join("one file"))?, bytes);
            assert_eq!(fs::read(output.join("two"))?, b"second");
        }
        // A stored RAR5 member. Windows can read RAR on recent builds but cannot create it.
        let rar = root.join("hello.rar");
        fs::write(
            &rar,
            glaze_agent::from_base64(
                "UmFyIRoHAQAzkrXlCgEFBgAFAQGAgACOPAP3GQICkQAEkQAgnRiseoAAAAloZWxsby50eHRIZWxsbyBmcm9tIEZpbGVzCh13VlEDBQQA",
            )?,
        )?;
        if Command::new(system()?.join("tar.exe"))
            .arg("-tf")
            .arg(&rar)
            .creation_flags(0x08000000)
            .output()?
            .status
            .success()
        {
            let rows = archive::browse(&rar, &rar)?;
            assert_eq!(rows[0].name, "hello.txt");
            let output = archive::run(&[rar.display().to_string()], true)?;
            assert_eq!(fs::read(output.join("hello.txt"))?, b"Hello from Files\n");
        }
        let invalid = root.join("invalid.rar");
        fs::write(&invalid, b"\0invalid archive")?;
        assert!(list(&invalid).is_err());
        fs::remove_dir_all(root)?;
        Ok(())
    }
}
