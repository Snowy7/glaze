//! Lazy, bounded preview work. Read at most 64 KiB; shell images are limited to 768 pixels.
//! The worker sleeps on its channel and is released when neither preview surface is open.
use crate::shell;
use glaze_ui::Image;
use std::{
    io::Read,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering},
        mpsc::{self, Receiver, Sender},
    },
};
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, HWND, LPARAM, RECT, WPARAM},
        System::{
            Com::*,
            Threading::{CreateEventW, SetEvent},
        },
        UI::{
            Shell::{PropertiesSystem::*, *},
            WindowsAndMessaging::*,
        },
    },
    core::{HSTRING, Interface, PCWSTR, PWSTR, w},
};

pub const TEXT_LIMIT: usize = 64 * 1024;

/// Another program's preview, such as Word's or a PDF reader's, in a child of our window. Windows
/// runs it in a process of its own; talking to that may take seconds, so a thread does it. Never
/// load a third-party preview DLL in Files. A file whose preview is missing or fails keeps the
/// kit's unavailable-preview state.
pub struct ShellHandler(Arc<Wanted>);

/// What the window wants of the thread.
struct Wanted {
    /// Where the preview goes, until it is closed.
    place: Mutex<Option<RECT>>,
    changed: Event,
    /// The preview's window once there is one.
    host: AtomicIsize,
    /// Until the preview shows or has failed.
    loading: AtomicBool,
}

struct Event(HANDLE);
// SAFETY: a kernel handle, open until the last owner drops it.
unsafe impl Send for Event {}
// SAFETY: as above; setting and waiting are thread-safe.
unsafe impl Sync for Event {}
impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: the last owner closes it once.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

impl Wanted {
    fn place(&self) -> Option<RECT> {
        *self.place.lock().unwrap_or_else(PoisonError::into_inner)
    }
    fn want(&self, place: Option<RECT>) {
        let before = std::mem::replace(&mut *self.place.lock().unwrap_or_else(PoisonError::into_inner), place);
        if before != place {
            // SAFETY: our own event.
            let _ = unsafe { SetEvent(self.changed.0) };
        }
    }
    /// Has the window look at [`ShellHandler::loading`] again.
    fn loaded(&self, window: HWND) {
        self.loading.store(false, Ordering::Release);
        // SAFETY: only a wake message, which a closed window rejects.
        let _ = unsafe { PostMessageW(Some(window), crate::backend::WAKE, WPARAM(0), LPARAM(0)) };
    }
}

impl ShellHandler {
    pub fn open(path: &str, window: HWND, place: RECT) -> anyhow::Result<Self> {
        // SAFETY: an unnamed event, closed by its guard.
        let changed = Event(unsafe { CreateEventW(None, false, false, None) }?);
        let wanted = Arc::new(Wanted { place: Mutex::new(Some(place)), changed, host: AtomicIsize::new(0), loading: AtomicBool::new(true) });
        let (path, window, theirs) = (path.to_owned(), window.0 as isize, wanted.clone());
        glaze_app::aside("files-preview-handler", move || {
            if let Err(error) = show(&path, HWND(window as _), &theirs) {
                log::debug!("Shell preview unavailable: {error:#}");
                theirs.loaded(HWND(window as _));
            }
        });
        Ok(Self(wanted))
    }
    pub fn place(&self, rect: RECT) {
        self.0.want(Some(rect));
    }
    pub fn loading(&self) -> bool {
        self.0.loading.load(Ordering::Acquire)
    }
}
impl Drop for ShellHandler {
    fn drop(&mut self) {
        self.0.want(None);
        let host = self.0.host.load(Ordering::Acquire);
        if host != 0 {
            // SAFETY: only posts to that window's thread, which may be waiting for the handler.
            let _ = unsafe { ShowWindowAsync(HWND(host as _), SW_HIDE) };
        }
    }
}

/// Shows the preview until `wanted` has no place for it.
fn show(path: &str, window: HWND, wanted: &Wanted) -> anyhow::Result<()> {
    let handler = handler(path)?;
    let Some(place) = wanted.place() else {
        return Ok(());
    };
    let size = |at: RECT| (at.right - at.left, at.bottom - at.top);
    let inside = |at: RECT| RECT { left: 0, top: 0, right: size(at).0, bottom: size(at).1 };
    // SAFETY: this thread's apartment owns the handler and the host window, unloaded and
    // destroyed in that order; it handles their messages while it waits.
    unsafe {
        let host = Host(CreateWindowExW(
            WINDOW_EX_STYLE(0), w!("STATIC"), None, WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
            place.left, place.top, size(place).0, size(place).1, Some(window), None, None, None,
        )?);
        wanted.host.store(host.0.0 as isize, Ordering::Release);
        handler.0.SetWindow(host.0, &inside(place))?;
        handler.0.DoPreview()?;
        let (mut at, mut shown) = (place, false);
        let mut message = MSG::default();
        while let Some(place) = wanted.place() {
            if place != at {
                SetWindowPos(host.0, None, place.left, place.top, size(place).0, size(place).1, SWP_NOZORDER | SWP_NOACTIVATE)?;
                handler.0.SetRect(&inside(place))?;
                at = place;
            }
            if !std::mem::replace(&mut shown, true) {
                let _ = ShowWindow(host.0, SW_SHOWNA);
                wanted.loaded(window);
            }
            MsgWaitForMultipleObjectsEx(Some(&[wanted.changed.0]), u32::MAX, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        wanted.host.store(0, Ordering::Release);
        drop(handler);
        drop(host);
    }
    Ok(())
}

struct Host(HWND);
impl Drop for Host {
    fn drop(&mut self) {
        // SAFETY: made by this thread; gone already when the whole window closed.
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

struct Handler(IPreviewHandler);
impl Drop for Handler {
    fn drop(&mut self) {
        // SAFETY: the interface is alive until this returns.
        let _ = unsafe { self.0.Unload() };
    }
}

/// The handler Windows knows for this kind of file, with the file open.
fn handler(path: &str) -> anyhow::Result<Handler> {
    let extension = std::path::Path::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .ok_or_else(|| anyhow::anyhow!("No preview extension"))?;
    let mut class = [0u16; 80];
    let mut length = class.len() as u32;
    // SAFETY: bounded association output and terminated names; this thread owns an OLE STA.
    unsafe {
        AssocQueryStringW(
            ASSOCF_NONE,
            ASSOCSTR_SHELLEXTENSION,
            &HSTRING::from(format!(".{extension}")),
            w!("{8895b1c6-b41f-4c1c-a562-0d564250836f}"),
            Some(PWSTR(class.as_mut_ptr())),
            &mut length,
        )
        .ok()?;
        let clsid = CLSIDFromString(PCWSTR(class.as_ptr()))?;
        let handler = Handler(CoCreateInstance(&clsid, None, CLSCTX_LOCAL_SERVER)?);
        if let Ok(initialize) = handler.0.cast::<IInitializeWithStream>() {
            let stream = SHCreateStreamOnFileEx(
                &HSTRING::from(path),
                (STGM_READ | STGM_SHARE_DENY_NONE).0,
                0,
                false,
                None,
            )?;
            initialize.Initialize(&stream, STGM_READ.0)?;
        } else {
            handler
                .0
                .cast::<IInitializeWithFile>()?
                .Initialize(&HSTRING::from(path), STGM_READ.0)?;
        }
        Ok(handler)
    }
}

#[derive(Clone)]
pub enum Content {
    Text { lines: Vec<String>, truncated: bool },
    Image(Arc<Image>),
    Other,
    Error(String),
}

pub struct Service {
    jobs: Sender<(u64, String)>,
    pub replies: Receiver<(u64, Content)>,
    generation: Arc<AtomicU64>,
}

impl Service {
    pub fn new(hwnd: HWND) -> anyhow::Result<Self> {
        let (jobs, requests) = mpsc::channel::<(u64, String)>();
        let (out, replies) = mpsc::channel();
        let generation = Arc::new(AtomicU64::new(0));
        let current = generation.clone();
        let hwnd = hwnd.0 as usize;
        std::thread::Builder::new()
            .name("files-preview".into())
            .spawn(move || {
                let Ok(_apartment) = shell::Apartment::new() else {
                    return;
                };
                while let Ok((ticket, path)) = requests.recv() {
                    if ticket != current.load(Ordering::Relaxed) {
                        continue;
                    }
                    let content = load(&path).unwrap_or_else(|e| Content::Error(e.to_string()));
                    if ticket == current.load(Ordering::Relaxed)
                        && out.send((ticket, content)).is_ok()
                    {
                        // SAFETY: only a wake message; no borrowed pointers cross threads.
                        let _ = unsafe {
                            PostMessageW(
                                Some(HWND(hwnd as _)),
                                crate::backend::WAKE,
                                WPARAM(0),
                                LPARAM(0),
                            )
                        };
                    }
                }
            })?;
        Ok(Self {
            jobs,
            replies,
            generation,
        })
    }
    pub fn request(&self, path: String) -> u64 {
        let ticket = self.generation.fetch_add(1, Ordering::Relaxed) + 1;
        let _ = self.jobs.send((ticket, path));
        ticket
    }
    pub fn cancel(&self) -> u64 {
        self.generation.fetch_add(1, Ordering::Relaxed) + 1
    }
}
impl Drop for Service {
    fn drop(&mut self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
    }
}

fn load(path: &str) -> anyhow::Result<Content> {
    if path == crate::app::picker::PICTURE {
        return Ok(Content::Image(crate::app::picker::thumbnail(768)?));
    }
    let extension = std::path::Path::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if matches!(
        extension.as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp" | "tif" | "tiff" | "ico" | "heic" | "avif"
    ) {
        return Ok(shell::decorate(path, 768, true)?
            .image
            .map_or(Content::Other, Content::Image));
    }
    if text_extension(&extension) {
        let mut bytes = Vec::with_capacity(TEXT_LIMIT + 1);
        std::fs::File::open(path)?
            .take((TEXT_LIMIT + 1) as u64)
            .read_to_end(&mut bytes)?;
        let truncated = bytes.len() > TEXT_LIMIT;
        bytes.truncate(TEXT_LIMIT);
        return Ok(decode(&bytes).map_or(Content::Other, |body| Content::Text {
            lines: body
                .lines()
                .map(|line| line.replace('\t', "    "))
                .collect(),
            truncated,
        }));
    }
    Ok(Content::Other)
}

fn text_extension(ext: &str) -> bool {
    matches!(
        ext,
        "txt"
            | "md"
            | "rs"
            | "ts"
            | "tsx"
            | "js"
            | "jsx"
            | "json"
            | "jsonc"
            | "toml"
            | "yaml"
            | "yml"
            | "xml"
            | "html"
            | "css"
            | "scss"
            | "py"
            | "go"
            | "c"
            | "h"
            | "cpp"
            | "hpp"
            | "cs"
            | "java"
            | "kt"
            | "swift"
            | "sh"
            | "ps1"
            | "bat"
            | "cmd"
            | "sql"
            | "log"
            | "csv"
            | "ini"
            | "cfg"
            | "conf"
            | "gitignore"
            | "lock"
            | ""
    )
}

fn decode(bytes: &[u8]) -> Option<String> {
    if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        let little = bytes[0] == 0xff;
        let units: Vec<_> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| {
                if little {
                    u16::from_le_bytes([p[0], p[1]])
                } else {
                    u16::from_be_bytes([p[0], p[1]])
                }
            })
            .collect();
        return Some(String::from_utf16_lossy(&units));
    }
    if bytes.contains(&0) {
        return None;
    }
    Some(
        String::from_utf8_lossy(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(bytes))
            .into_owned(),
    )
}

/// Soft-wrap without splitting UTF-8 code points, retaining blank lines and indentation.
pub fn wrapped(lines: &[String], columns: usize) -> Vec<String> {
    let columns = columns.max(1);
    let mut rows = Vec::new();
    for line in lines {
        let mut rest = line.as_str();
        while let Some((end, next)) = rest.char_indices().nth(columns) {
            let head = &rest[..end];
            let cut = if next.is_whitespace() {
                end
            } else {
                head.rmatch_indices(char::is_whitespace)
                    .next()
                    .map(|(i, space)| i + space.len())
                    .filter(|&i| !head[..i].trim().is_empty())
                    .unwrap_or(end)
            };
            rows.push(rest[..cut].to_owned());
            rest = &rest[cut..];
        }
        rows.push(rest.to_owned());
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wrapping_preserves_unicode_indentation_and_blank_lines() {
        assert_eq!(
            wrapped(&["  abcé".into(), "".into()], 3),
            ["  a", "bcé", ""]
        );
        assert_eq!(wrapped(&["é界".into()], 0), ["é", "界"]);
        assert_eq!(
            wrapped(&["Open the preview".into()], 10),
            ["Open the ", "preview"]
        );
    }
    #[test]
    fn text_is_bounded_and_encodings_do_not_execute_content() {
        assert_eq!(decode(b"\xef\xbb\xbfhello").as_deref(), Some("hello"));
        assert_eq!(decode(&[0xff, 0xfe, b'A', 0]).as_deref(), Some("A"));
        assert_eq!(decode(&[0xfe, 0xff, 0, b'A']).as_deref(), Some("A"));
        assert!(decode(b"binary\0data").is_none());
        let root = std::path::Path::new(r"C:\glaze-targets\files\scratch");
        std::fs::create_dir_all(root).unwrap();
        let path = root.join(format!("preview-limit-{}.txt", std::process::id()));
        std::fs::write(&path, vec![b'x'; TEXT_LIMIT + 500]).unwrap();
        let Content::Text { lines, truncated } = load(path.to_str().unwrap()).unwrap() else {
            panic!("text expected")
        };
        assert!(truncated);
        assert_eq!(lines[0].len(), TEXT_LIMIT);
        std::fs::remove_file(path).unwrap();
    }
}
