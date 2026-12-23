//! Windows' shell extensions, in a process of their own.
//!
//! Drawing an app's icon or listing what the desktop's menu offers loads other companies' code
//! (cloud drives, graphics drivers, Git) into the process that asks, and there it stays: dozens of
//! threads, memory Windows never gives back, and every hang and crash of theirs. So the shell asks
//! a second `glaze-shell.exe --outside <part>` over its standard input and output. It is started
//! for the first question, and ends by itself once there were none for [`IDLE`].

use std::io::{self, Read, Write};
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::os::windows::process::CommandExt;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{HANDLE, HWND, LPARAM};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::System::Console::{STD_OUTPUT_HANDLE, SetStdHandle};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Shell::SIIGBF;
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, EnumWindows, GetWindowThreadProcessId, IsWindowVisible, MSG,
    MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PM_REMOVE, PeekMessageW, PostThreadMessageW,
    QS_ALLINPUT, TranslateMessage, WM_NULL,
};
use windows::core::BOOL;

/// The argument that makes a program the helper, before the part's name.
pub const ARGUMENT: &str = "--outside";
/// The part that makes pictures ([`picture`]).
pub const PICTURES: &str = "pictures";
/// How long the helper waits for another question.
const IDLE: Duration = Duration::from_secs(15);
/// A picture that takes longer isn't coming (a dead network folder, an extension that hangs).
const PATIENCE: Duration = Duration::from_secs(6);
/// Longer messages are none of ours: an extension wrote to the helper's output.
const LONGEST: u32 = 64 << 20;

/// A running helper, as the program that asks sees it. Dropping it closes its input, on which it
/// finishes what it is doing and ends.
pub struct Outside {
    child: Child,
    input: ChildStdin,
}

impl Outside {
    /// Starts this program again as the helper for `part`; `answered` gets its answers, on a
    /// thread that lives as long as the helper.
    pub fn start(part: &str, mut answered: impl FnMut(Vec<u8>) + Send + 'static) -> io::Result<Self> {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut child = Command::new(std::env::current_exe()?)
            .args([ARGUMENT, part])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()?;
        let (Some(input), Some(mut output)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(io::ErrorKind::BrokenPipe.into());
        };
        std::thread::Builder::new().name("outside".into()).spawn(move || {
            while let Ok(answer) = read(&mut output) {
                answered(answer);
            }
        })?;
        Ok(Self { child, input })
    }

    /// Asks; an error means the helper has ended.
    pub fn ask(&mut self, question: &[u8]) -> io::Result<()> {
        write(&mut self.input, question)
    }

    pub fn id(&self) -> u32 {
        self.child.id()
    }

    /// Ends a helper that hangs.
    pub fn end(mut self) {
        let _ = self.child.kill();
    }
}

fn read(from: &mut impl Read) -> io::Result<Vec<u8>> {
    let mut length = [0; 4];
    from.read_exact(&mut length)?;
    let length = u32::from_le_bytes(length);
    if length > LONGEST {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut message = vec![0; length as usize];
    from.read_exact(&mut message)?;
    Ok(message)
}

fn write(to: &mut impl Write, message: &[u8]) -> io::Result<()> {
    // In one piece, so that a short question is one write.
    let mut all = Vec::with_capacity(4 + message.len());
    all.extend_from_slice(&(message.len() as u32).to_le_bytes());
    all.extend_from_slice(message);
    to.write_all(&all)?;
    to.flush()
}

/// The helper's `main`: answers every question with what `work` makes of it.
///
/// Extensions expect a thread that handles messages, and may leave a window of their own open
/// (a dialog, the progress of an undo): the process stays until those are closed.
pub fn serve(mut work: impl FnMut(&[u8]) -> Vec<u8>) {
    // SAFETY: COM for this thread, for the life of the process. The output is taken from the
    // process, so that an extension that prints something doesn't end up between the answers.
    let mut output = unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let output = std::fs::File::from_raw_handle(io::stdout().as_raw_handle());
        let _ = SetStdHandle(STD_OUTPUT_HANDLE, HANDLE::default());
        output
    };
    // SAFETY: plain query.
    let worker = unsafe { GetCurrentThreadId() };
    let (send, questions) = mpsc::channel();
    let reader = std::thread::Builder::new().name("questions".into()).spawn(move || {
        let mut input = io::stdin().lock();
        while let Ok(question) = read(&mut input) {
            if send.send(question).is_err() {
                return;
            }
            // SAFETY: a message without content, to this process's own thread.
            let _ = unsafe { PostThreadMessageW(worker, WM_NULL, Default::default(), Default::default()) };
        }
        drop(send);
        // SAFETY: as above.
        let _ = unsafe { PostThreadMessageW(worker, WM_NULL, Default::default(), Default::default()) };
    });
    if reader.is_err() {
        return;
    }
    let mut last = Instant::now();
    loop {
        let open = match questions.try_recv() {
            Ok(question) => {
                if write(&mut output, &work(&question)).is_err() {
                    log::debug!("outside: nobody listens any more");
                }
                last = Instant::now();
                continue;
            }
            Err(TryRecvError::Empty) => true,
            Err(TryRecvError::Disconnected) => false,
        };
        let left = if open { IDLE.saturating_sub(last.elapsed()) } else { Duration::ZERO };
        if left.is_zero() && !shows_a_window() {
            return;
        }
        let wait = left.max(Duration::from_millis(500)).as_millis() as u32;
        // SAFETY: waits for this thread's messages and hands them to their windows.
        unsafe {
            MsgWaitForMultipleObjectsEx(None, wait, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
            let mut message = MSG::default();
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
}

/// Does this process have a window on the screen?
fn shows_a_window() -> bool {
    unsafe extern "system" fn each(window: HWND, found: LPARAM) -> BOOL {
        let mut owner = 0;
        // SAFETY: queries on a window handle; `found` is the caller's live bool.
        unsafe {
            GetWindowThreadProcessId(window, Some(&mut owner));
            if owner == std::process::id() && IsWindowVisible(window).as_bool() {
                *(found.0 as *mut bool) = true;
                return false.into();
            }
        }
        true.into()
    }
    let mut found = false;
    // SAFETY: the callback only runs during the call.
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut found as isize)) };
    found
}

/// A picture's width, height and BGRA pixels, top row first.
pub type Pixels = (u32, u32, Vec<u8>);

static ON: AtomicBool = AtomicBool::new(false);
static MAKER: Mutex<Option<(Outside, Receiver<Vec<u8>>)>> = Mutex::new(None);

/// From now on this process has its icons and thumbnails made outside (the shell, at its start).
/// Programs that live as long as their window make them themselves.
pub fn make_pictures_outside() {
    ON.store(true, Ordering::Relaxed);
}

pub(crate) fn makes_pictures() -> bool {
    ON.load(Ordering::Relaxed)
}

/// The picture of the item with the parsing name `path`, made outside.
pub(crate) fn picture(path: &str, side: i32, what: SIIGBF) -> Option<Pixels> {
    let question = [&side.to_le_bytes()[..], &what.0.to_le_bytes(), path.as_bytes()].concat();
    let mut maker = MAKER.lock().ok()?;
    // Twice: the helper may just have ended because nobody asked it anything.
    for _ in 0..2 {
        if maker.is_none() {
            let (send, answers) = mpsc::channel();
            let helper = Outside::start(PICTURES, move |answer| drop(send.send(answer)))
                .inspect_err(|e| log::warn!("no pictures: {e}"))
                .ok()?;
            *maker = Some((helper, answers));
        }
        let (helper, answers) = maker.as_mut()?;
        if helper.ask(&question).is_ok() {
            match answers.recv_timeout(PATIENCE) {
                Ok(answer) => return unpack(answer),
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    log::warn!("a picture took longer than {PATIENCE:?}; giving it up");
                    if let Some((helper, _)) = maker.take() {
                        helper.end();
                    }
                    return None;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {}
            }
        }
        *maker = None;
    }
    None
}

/// The helper's `main` for [`PICTURES`].
pub fn serve_pictures() {
    serve(|question| {
        let make = || {
            let (side, rest) = question.split_first_chunk::<4>()?;
            let (what, path) = rest.split_first_chunk::<4>()?;
            let item = crate::icons::shell_item(std::str::from_utf8(path).ok()?)?;
            crate::icons::shell_image(&item, i32::from_le_bytes(*side), SIIGBF(i32::from_le_bytes(*what)))
        };
        make().map_or_else(Vec::new, |(width, height, mut pixels)| {
            pixels.extend_from_slice(&width.to_le_bytes());
            pixels.extend_from_slice(&height.to_le_bytes());
            pixels
        })
    });
}

/// The pixels, with the width and height behind them.
fn unpack(mut answer: Vec<u8>) -> Option<Pixels> {
    let (rest, height) = answer.split_last_chunk::<4>()?;
    let (rest, width) = rest.split_last_chunk::<4>()?;
    let (width, height) = (u32::from_le_bytes(*width), u32::from_le_bytes(*height));
    let length = rest.len();
    (length as u64 == u64::from(width) * u64::from(height) * 4).then_some(())?;
    answer.truncate(length);
    Some((width, height, answer))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_arrive_whole_and_strange_ones_end_it() {
        let mut pipe = Vec::new();
        write(&mut pipe, b"one").unwrap();
        write(&mut pipe, b"").unwrap();
        pipe.extend_from_slice(b"printed by somebody else");
        let mut pipe = &pipe[..];
        assert_eq!(read(&mut pipe).unwrap(), b"one");
        assert_eq!(read(&mut pipe).unwrap(), b"");
        assert!(read(&mut pipe).is_err());
    }

    #[test]
    fn pictures_must_have_the_size_they_say() {
        let packed = |pixels: usize| [vec![7; pixels], 2u32.to_le_bytes().to_vec(), 1u32.to_le_bytes().to_vec()].concat();
        assert_eq!(unpack(packed(8)), Some((2, 1, vec![7; 8])));
        assert_eq!(unpack(packed(4)), None);
        assert_eq!(unpack(Vec::new()), None);
    }
}
