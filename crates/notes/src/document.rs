use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::SystemTime,
};
use windows::{
    Win32::{Globalization::*, Storage::FileSystem::*},
    core::{HSTRING, PCSTR, PCWSTR},
};

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Encoding {
    #[default]
    Utf8,
    Bom,
    Le,
    Be,
    System,
}
impl Encoding {
    pub const ALL: [Self; 5] = [Self::Utf8, Self::Bom, Self::Le, Self::Be, Self::System];
    pub fn name(self) -> &'static str {
        match self {
            Self::Utf8 => "UTF-8",
            Self::Bom => "UTF-8 BOM",
            Self::Le => "UTF-16 LE",
            Self::Be => "UTF-16 BE",
            Self::System => "ANSI",
        }
    }
}
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ending {
    #[default]
    Crlf,
    Lf,
    Cr,
}
impl Ending {
    pub fn name(self) -> &'static str {
        match self {
            Self::Crlf => "CRLF",
            Self::Lf => "LF",
            Self::Cr => "CR",
        }
    }
    fn separator(self) -> &'static str {
        match self {
            Self::Crlf => "\r\n",
            Self::Lf => "\n",
            Self::Cr => "\r",
        }
    }
}

// One LF per paragraph in memory. RichEdit uses a single CR, so character offsets agree.
#[derive(Default, Clone, Serialize, Deserialize)]
pub struct Document {
    pub path: Option<PathBuf>,
    pub modified: Option<SystemTime>,
    pub text: Arc<String>,
    pub encoding: Encoding,
    #[serde(default)]
    pub unmarked: bool,
    pub ending: Ending,
}
fn system_decode(bytes: &[u8]) -> Result<String> {
    decode(CP_ACP, bytes)
}
/// Text in one of Windows' code pages.
pub fn decode(codepage: u32, bytes: &[u8]) -> Result<String> {
    if bytes.is_empty() {
        return Ok(String::new());
    }
    // SAFETY: the API receives the slice lengths and writes only into the second call's buffer.
    unsafe {
        let n = MultiByteToWideChar(codepage, MB_ERR_INVALID_CHARS, bytes, None);
        ensure!(n > 0, "This file is not valid text.");
        let mut wide = vec![0; n as usize];
        ensure!(
            MultiByteToWideChar(codepage, MB_ERR_INVALID_CHARS, bytes, Some(&mut wide)) == n,
            "Could not read the text."
        );
        Ok(String::from_utf16(&wide)?)
    }
}
fn system_encode(text: &str) -> Result<Vec<u8>> {
    if text.is_empty() {
        return Ok(vec![]);
    }
    let wide: Vec<_> = text.encode_utf16().collect();
    // SAFETY: both calls use a live input and an output sized by the first call.
    let bytes = unsafe {
        let convert = |buf| WideCharToMultiByte(CP_ACP, 0, &wide, buf, PCSTR::null(), None);
        let n = convert(None);
        ensure!(n > 0, "Choose UTF-8 to keep all characters.");
        let mut buf = vec![0; n as usize];
        ensure!(convert(Some(&mut buf)) == n, "Could not encode the text.");
        buf
    };
    ensure!(
        system_decode(&bytes)? == text,
        "Choose UTF-8 to keep all characters."
    );
    Ok(bytes)
}

impl Document {
    pub fn name(&self) -> String {
        self.path
            .as_deref()
            .and_then(Path::file_name)
            .map_or_else(|| "Untitled".into(), |p| p.to_string_lossy().into_owned())
    }
    pub fn open(path: PathBuf) -> Result<Self> {
        let doc = Self::load(path)?;
        ensure!(!doc.text.contains('\0'), "This file contains binary data. Choose a text file.");
        Ok(doc)
    }
    /// Only for the viewer, which can show stray NULs without handing them to RichEdit.
    pub fn load(path: PathBuf) -> Result<Self> {
        let modified = fs::metadata(&path)?.modified()?;
        let mut doc = Self::decode(fs::read(&path)?)?;
        doc.path = Some(path);
        doc.modified = Some(modified);
        Ok(doc)
    }
    fn decode(bytes: Vec<u8>) -> Result<Self> {
        use Encoding::*;
        let bom = bytes.starts_with(&[255, 254]) || bytes.starts_with(&[254, 255]);
        // Unmarked UTF-16 commonly has zero high bytes for ASCII. Avoid
        // treating an isolated NUL in an otherwise binary file as a signature.
        let sample = &bytes[..bytes.len().min(4096)];
        let zeros = [0, 1].map(|i| sample.chunks_exact(2).filter(|pair| pair[i] == 0).count());
        let unmarked = !bom
            && sample.len() >= 4
            && zeros[0].max(zeros[1]) > sample.len() / 4
            && zeros[0].min(zeros[1]) == 0;
        let (encoding, body) = if bom || unmarked {
            ensure!(bytes.len() % 2 == 0, "Incomplete UTF-16 text.");
            let le = if bom {
                bytes[0] == 255
            } else {
                zeros[1] > zeros[0]
            };
            let words: Vec<_> = bytes[if bom { 2 } else { 0 }..]
                .chunks_exact(2)
                .map(|a| {
                    if le {
                        u16::from_le_bytes([a[0], a[1]])
                    } else {
                        u16::from_be_bytes([a[0], a[1]])
                    }
                })
                .collect();
            (if le { Le } else { Be }, String::from_utf16(&words)?)
        } else if let Some(body) = bytes.strip_prefix(&[239, 187, 191]) {
            (Bom, String::from_utf8(body.to_owned())?)
        } else {
            match String::from_utf8(bytes) {
                Ok(s) => (Utf8, s),
                Err(e) => (System, system_decode(e.as_bytes())?),
            }
        };
        let ending = match body.find(['\r', '\n']).map(|i| &body[i..]) {
            Some(s) if s.starts_with('\n') => Ending::Lf,
            Some(s) if !s.starts_with("\r\n") => Ending::Cr,
            _ => Ending::Crlf,
        };
        let text = if body.contains('\r') {
            body.replace("\r\n", "\n").replace('\r', "\n")
        } else {
            body
        };
        Ok(Self {
            text: Arc::new(text),
            encoding,
            unmarked,
            ending,
            ..Self::default()
        })
    }
    pub fn encode(&self) -> Result<Vec<u8>> {
        use Encoding::*;
        let s = self.text.replace('\n', self.ending.separator());
        Ok(match self.encoding {
            System => system_encode(&s)?,
            Utf8 => s.into_bytes(),
            Bom => [&[239, 187, 191], s.as_bytes()].concat(),
            Le | Be => (!self.unmarked)
                .then_some(0xfeff)
                .into_iter()
                .chain(s.encode_utf16())
                .flat_map(|v| {
                    if self.encoding == Le {
                        v.to_le_bytes()
                    } else {
                        v.to_be_bytes()
                    }
                })
                .collect(),
        })
    }
    pub fn save(&self, path: &Path) -> Result<SystemTime> {
        let bytes = self.encode()?;
        if self.path.as_deref() == Some(path) {
            ensure!(
                modified(path) == self.modified,
                "The file changed on disk. Reopen it or save a copy."
            );
        }
        atomic(path, &bytes)?;
        Ok(fs::metadata(path)?.modified()?)
    }
}

pub fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|m| m.modified()).ok()
}

pub fn atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    static SERIAL: AtomicU64 = AtomicU64::new(0);
    let temp = path.with_file_name(format!(
        ".glaze-{}-{}.tmp",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    let mut file = File::create_new(&temp)?;
    let result = (|| -> Result<()> {
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        if path.try_exists()? {
            let dst = HSTRING::from(path);
            let src = HSTRING::from(temp.as_path());
            // SAFETY: both paths are live and on the same volume. ReplaceFile retains ACLs and streams.
            unsafe {
                let attr = GetFileAttributesW(&dst);
                ensure!(
                    attr != INVALID_FILE_ATTRIBUTES && attr & FILE_ATTRIBUTE_READONLY.0 == 0,
                    "This file is read-only. Save a copy instead."
                );
                let keep = attr
                    & (FILE_ATTRIBUTE_HIDDEN
                        | FILE_ATTRIBUTE_SYSTEM
                        | FILE_ATTRIBUTE_ARCHIVE
                        | FILE_ATTRIBUTE_NOT_CONTENT_INDEXED
                        | FILE_ATTRIBUTE_TEMPORARY)
                        .0;
                if keep != 0 {
                    SetFileAttributesW(&src, FILE_FLAGS_AND_ATTRIBUTES(keep))?
                }
                ReplaceFileW(&dst, &src, PCWSTR::null(), Default::default(), None, None)?;
            }
        } else {
            // A new destination must not overwrite a file that just appeared.
            // SAFETY: live, terminated paths. MoveFile fails if the destination exists.
            unsafe { MoveFileW(&HSTRING::from(temp.as_path()), &HSTRING::from(path))? }
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

pub fn folder() -> Result<PathBuf> {
    Ok(
        PathBuf::from(std::env::var_os("LOCALAPPDATA").context("Local storage is unavailable")?)
            .join("glaze/notes"),
    )
}

// Keep each window's drafts separate. A locked slot belongs to a running window.
pub struct Session {
    pub path: PathBuf,
    _lock: File,
}
impl Session {
    pub fn claim(dir: &Path) -> Result<(Self, Vec<Document>)> {
        fs::create_dir_all(dir)?;
        for entry in fs::read_dir(dir)? {
            let path = entry?.path();
            if !path
                .file_name()
                .is_some_and(|s| s.to_string_lossy().starts_with("draft-"))
                || path.extension().is_none_or(|s| s != "json")
            {
                continue;
            }
            let lock = File::options()
                .write(true)
                .create(true)
                .truncate(false)
                .open(path.with_extension("lock"))?;
            if lock.try_lock().is_err() {
                continue;
            }
            if path.try_exists()? {
                let drafts = serde_json::from_slice(&fs::read(&path)?)?;
                return Ok((Self { path, _lock: lock }, drafts));
            }
        }
        Ok((Self::new(dir)?, vec![]))
    }
    pub fn new(dir: &Path) -> Result<Self> {
        fs::create_dir_all(dir)?;
        for slot in 0..10000 {
            let path = dir.join(format!("draft-{slot}.json"));
            let lock = File::options()
                .write(true)
                .create(true)
                .truncate(false)
                .open(path.with_extension("lock"))?;
            if lock.try_lock().is_ok() && !path.try_exists()? {
                return Ok(Self { path, _lock: lock });
            }
        }
        anyhow::bail!("No space for another window.")
    }
    pub fn store(path: &Path, drafts: &[Document]) -> Result<()> {
        if drafts.is_empty() {
            if path.try_exists()? {
                fs::remove_file(path)?
            }
        } else {
            atomic(path, &serde_json::to_vec(drafts)?)?
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip() -> Result<()> {
        for encoding in Encoding::ALL {
            for ending in [Ending::Cr, Ending::Lf, Ending::Crlf] {
                let text = if encoding == Encoding::System {
                    "plain\ntext\n"
                } else {
                    "مرحبا\n🚀\n"
                };
                let doc = Document {
                    text: Arc::new(text.into()),
                    encoding,
                    ending,
                    ..Default::default()
                };
                let bytes = doc.encode()?;
                let read = Document::decode(bytes.clone())?;
                assert_eq!(read.ending, ending);
                assert_eq!(read.text, doc.text);
                assert_eq!(read.encode()?, bytes)
            }
        }
        assert!(Document::decode(vec![255, 254, 0]).is_err());
        for raw in [b"h\0i\0", b"\0h\0i"] {
            assert_eq!(Document::decode(raw.to_vec())?.encode()?, raw);
        }
        Ok(())
    }
    #[test]
    fn restore_and_replace() -> Result<()> {
        let dir = std::env::temp_dir().join(format!(
            "notes-{}-{:?}",
            std::process::id(),
            std::time::UNIX_EPOCH.elapsed()?.as_nanos()
        ));
        let session = Session::new(&dir)?;
        let doc = Document {
            text: Arc::new("مسودة".into()),
            ..Default::default()
        };
        Session::store(&session.path, std::slice::from_ref(&doc))?;
        let other = Session::new(&dir)?;
        assert_ne!(session.path, other.path);
        drop(session);
        let (session, drafts) = Session::claim(&dir)?;
        assert_eq!(drafts[0].text, doc.text);
        let p = dir.join("note.txt");
        atomic(&p, b"old")?;
        atomic(&p, b"new")?;
        assert_eq!(fs::read(&p)?, b"new");
        let mut permissions = p.metadata()?.permissions();
        let original = permissions.clone();
        permissions.set_readonly(true);
        fs::set_permissions(&p, permissions)?;
        assert!(atomic(&p, b"bad").is_err());
        assert_eq!(fs::read(&p)?, b"new");
        fs::set_permissions(p, original)?;
        drop((session, other));
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
