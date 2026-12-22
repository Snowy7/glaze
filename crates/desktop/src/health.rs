//! Notices when this process freezes, crashes or logs a problem. Each goes to `glaze.log` with
//! the code that was running, and to the listener of [`tell`]: the opt-in reports.
//!
//! It costs nothing while idle. The watched thread notes when it wakes and when it goes back to
//! waiting ([`wait`]); a timer looks at that note, armed at most once per [`FREEZE`] and only
//! after a wake.

use std::cell::Cell;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, WAIT_OBJECT_0, WPARAM};
use windows::Win32::System::Diagnostics::Debug::{
    CONTEXT, CONTEXT_FULL_AMD64, EXCEPTION_POINTERS, GetThreadContext, LPTOP_LEVEL_EXCEPTION_FILTER, RtlCaptureStackBackTrace,
    RtlLookupFunctionEntry, RtlVirtualUnwind, SetUnhandledExceptionFilter, UNW_FLAG_NHANDLER,
};
use windows::Win32::System::Memory::{MEM_COMMIT, MEMORY_BASIC_INFORMATION, VirtualQuery};
use windows::Win32::System::ProcessStatus::GetMappedFileNameW;
use windows::Win32::System::Threading::{
    CreateEventW, CreateWaitableTimerW, GetCurrentProcess, GetCurrentThreadId, INFINITE, OpenThread, ResumeThread, SetEvent,
    SetWaitableTimerEx, SuspendThread, THREAD_GET_CONTEXT, THREAD_SUSPEND_RESUME, WaitForMultipleObjects, WaitForSingleObject,
};
use windows::Win32::System::WindowsProgramming::QueryUnbiasedInterruptTime;
use windows::Win32::UI::WindowsAndMessaging::{EnumThreadWindows, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_NULL};
use windows::core::BOOL;

/// Longer than this without looking at its messages is a freeze. Windows itself says "Not
/// Responding" after five seconds.
const FREEZE: u64 = if cfg!(test) { 600 } else { 3_000 };
/// A freeze that isn't over by now is told as it is: the person may end the program any moment.
const LONG: u64 = 2 * FREEZE;
/// What this module writes itself isn't a problem of its own.
const TARGET: &str = "glaze_desktop::health";

pub enum Trouble<'a> {
    Froze { milliseconds: u32, over: bool, stack: &'a [String] },
    /// `code` is the exception, as Windows numbers them.
    Crashed { code: u32, stack: &'a [String] },
    /// An error or a warning in the log, once for each place in the code and Windows error.
    Logged { error: bool, file: &'a str, line: u32, code: Option<i32> },
}

struct Watcher {
    thread: u32,
    timer: HANDLE,
    crashed: HANDLE,
    told: HANDLE,
}

// SAFETY: kernel handles, open for as long as the process.
unsafe impl Send for Watcher {}
// SAFETY: as above; the calls made with them are thread-safe.
unsafe impl Sync for Watcher {}

static WATCHER: OnceLock<Watcher> = OnceLock::new();
static LISTENER: OnceLock<fn(&Trouble)> = OnceLock::new();
/// The thread that is watched, and when it last woke up: 0 while it waits.
static WATCHED: AtomicU64 = AtomicU64::new(0);
static AWAKE: AtomicU64 = AtomicU64::new(0);
static ARMED: AtomicBool = AtomicBool::new(false);
static CRASH: AtomicPtr<EXCEPTION_POINTERS> = AtomicPtr::new(std::ptr::null_mut());

thread_local!(static IS_WATCHED: Cell<bool> = const { Cell::new(false) });

/// Hears about everything noticed from now on. It must not log.
pub fn tell(listener: fn(&Trouble)) {
    let _ = LISTENER.set(listener);
}

fn say(trouble: &Trouble) {
    if let Some(listener) = LISTENER.get() {
        listener(trouble);
    }
}

/// Milliseconds the PC has been awake: sleep is no freeze.
fn now() -> u64 {
    let mut ticks = 0;
    // SAFETY: writes one integer.
    let _ = unsafe { QueryUnbiasedInterruptTime(&mut ticks) };
    (ticks / 10_000).max(1)
}

/// Starts noticing crashes. Part of [`init_logging`](crate::init_logging).
pub(crate) fn start() {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    let (ready, started) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new().name("health".into()).stack_size(128 * 1024).spawn(move || {
        // SAFETY: unnamed objects this process owns until it ends.
        let made = unsafe {
            CreateWaitableTimerW(None, false, None)
                .and_then(|timer| Ok((timer, CreateEventW(None, false, false, None)?, CreateEventW(None, false, false, None)?)))
        };
        let Ok((timer, crashed, told)) = made else { return };
        // SAFETY: plain query.
        let thread = unsafe { GetCurrentThreadId() };
        let _ = WATCHER.set(Watcher { thread, timer, crashed, told });
        let _ = ready.send(());
        if let Some(watcher) = WATCHER.get() {
            watcher.run();
        }
    });
    if spawned.is_ok() && started.recv().is_ok() {
        // SAFETY: `on_crash` lives as long as the process, or as the library it is in.
        let before = unsafe { SetUnhandledExceptionFilter(Some(on_crash)) };
        let _ = BEFORE.set(before);
    }
}

/// Watches the calling thread from now on: the one that draws, before it makes its window.
pub fn watch() {
    // SAFETY: plain query.
    WATCHED.store(unsafe { GetCurrentThreadId() }.into(), Ordering::Release);
    IS_WATCHED.set(true);
    working();
}

/// Runs the message loop's own wait. Everything outside of it counts as work.
pub fn wait<T>(wait: impl FnOnce() -> T) -> T {
    waiting(true);
    let result = wait();
    waiting(false);
    result
}

/// The two halves of [`wait`], for a loop that isn't ours to write.
pub fn waiting(starts: bool) {
    if !IS_WATCHED.get() {
        return;
    }
    if starts {
        AWAKE.store(0, Ordering::Release);
    } else {
        working();
    }
}

fn working() {
    AWAKE.store(now(), Ordering::Release);
    if !ARMED.swap(true, Ordering::AcqRel)
        && let Some(watcher) = WATCHER.get()
    {
        watcher.arm(FREEZE);
    }
}

impl Watcher {
    fn arm(&self, milliseconds: u64) {
        ARMED.store(true, Ordering::Release);
        let due = -(milliseconds as i64 * 10_000);
        // SAFETY: our timer. Some tolerance lets it share a wake with something else.
        let _ = unsafe { SetWaitableTimerEx(self.timer, &due, 0, None, None, None, FREEZE as u32 / 3) };
    }

    fn run(&self) {
        loop {
            // SAFETY: our own handles.
            let woke = unsafe { WaitForMultipleObjects(&[self.crashed, self.timer], false, INFINITE) };
            if woke == WAIT_OBJECT_0 {
                self.crashed();
                continue;
            }
            // A wake from here on arms the timer again itself.
            ARMED.store(false, Ordering::Release);
            let since = AWAKE.load(Ordering::Acquire);
            if since == 0 {
                continue;
            }
            let busy = now().saturating_sub(since);
            if busy < FREEZE {
                self.arm(FREEZE - busy);
                continue;
            }
            let thread = WATCHED.load(Ordering::Acquire) as u32;
            let stack = sample(thread);
            // An open menu, a dialog or a drag looks at the messages itself.
            if answers(thread) {
                self.arm(FREEZE);
                continue;
            }
            follow(since, &stack.unwrap_or_default());
        }
    }

    fn crashed(&self) {
        let info = CRASH.load(Ordering::Acquire);
        // SAFETY: the crashed thread keeps both alive while it waits for `told`.
        let (code, mut context) = unsafe { ((*(*info).ExceptionRecord).ExceptionCode.0 as u32, *(*info).ContextRecord) };
        let within = region(context.Rsp);
        let stack = names(&walk(&mut context, within));
        log::error!(target: TARGET, "{} crashed: {code:#010x}\n  {}", program(), stack.join("\n  "));
        log::logger().flush();
        say(&Trouble::Crashed { code, stack: &stack });
        // SAFETY: our own event.
        let _ = unsafe { SetEvent(self.told) };
    }
}

/// Tells a freeze when it is over, or once it is a long one.
fn follow(since: u64, stack: &[String]) {
    let frozen = || AWAKE.load(Ordering::Acquire) == since;
    let lasted = || now().saturating_sub(since);
    while frozen() && lasted() < LONG {
        std::thread::sleep(Duration::from_millis(100));
    }
    let (milliseconds, over) = (lasted(), !frozen());
    log::error!(
        target: TARGET, "{} {} {:.1} s:\n  {}", program(), if over { "froze for" } else { "is frozen, by now for" },
        milliseconds as f32 / 1000.0, stack.join("\n  "),
    );
    say(&Trouble::Froze { milliseconds: milliseconds.min(u32::MAX.into()) as u32, over, stack });
    if over {
        return;
    }
    while frozen() {
        std::thread::sleep(Duration::from_millis(500));
    }
    log::warn!(target: TARGET, "{} goes on after {:.1} s", program(), lasted() as f32 / 1000.0);
}

/// Whether a window of `thread` answers.
fn answers(thread: u32) -> bool {
    extern "system" fn first(hwnd: HWND, found: LPARAM) -> BOOL {
        // SAFETY: `found` is the local below for as long as the enumeration runs.
        unsafe { *(found.0 as *mut HWND) = hwnd };
        false.into()
    }
    let mut hwnd = HWND::default();
    // SAFETY: the callback writes to `hwnd` during the call only; the message carries nothing.
    unsafe {
        let _ = EnumThreadWindows(thread, Some(first), LPARAM(&raw mut hwnd as isize));
        !hwnd.is_invalid() && SendMessageTimeoutW(hwnd, WM_NULL, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 500, None).0 != 0
    }
}

static BEFORE: OnceLock<LPTOP_LEVEL_EXCEPTION_FILTER> = OnceLock::new();

/// Runs on the crashed thread with whatever is left of its stack, so the watcher does the work.
unsafe extern "system" fn on_crash(info: *const EXCEPTION_POINTERS) -> i32 {
    // SAFETY: plain query.
    let here = unsafe { GetCurrentThreadId() };
    if let Some(watcher) = WATCHER.get().filter(|watcher| watcher.thread != here)
        && CRASH.compare_exchange(std::ptr::null_mut(), info.cast_mut(), Ordering::AcqRel, Ordering::Acquire).is_ok()
    {
        // SAFETY: our own events; `info` outlives the wait.
        unsafe {
            let _ = SetEvent(watcher.crashed);
            WaitForSingleObject(watcher.told, 4_000);
        }
    }
    // SAFETY: whoever was asked before is asked with the same record.
    BEFORE.get().copied().flatten().map_or(0, |before| unsafe { before(info) })
}

// --- The code that was running ------------------------------------------------------------------

/// Aligned as Windows wants it.
#[repr(align(16))]
struct Registers(CONTEXT);

/// The committed memory around `address`, as addresses.
fn region(address: u64) -> std::ops::Range<u64> {
    let mut about = MEMORY_BASIC_INFORMATION::default();
    // SAFETY: only describes the address.
    let known = unsafe { VirtualQuery(Some(address as *const _), &mut about, size_of_val(&about)) };
    if known == 0 || about.State != MEM_COMMIT {
        return 0..0;
    }
    about.BaseAddress as u64..about.BaseAddress as u64 + about.RegionSize as u64
}

/// What `thread` is doing. It stands still only while its stack is copied: walking takes locks
/// that thread may hold.
fn sample(thread: u32) -> Option<Vec<String>> {
    const MOST: usize = 256 * 1024;
    let mut copy: Vec<u64> = Vec::with_capacity(MOST / 8);
    let mut registers = Registers(CONTEXT { ContextFlags: CONTEXT_FULL_AMD64, ..Default::default() });
    // SAFETY: nothing between suspending and resuming allocates or locks. The copy stays inside
    // the committed stack and `copy`'s capacity.
    let stack = unsafe {
        let handle = OpenThread(THREAD_SUSPEND_RESUME | THREAD_GET_CONTEXT, false, thread).ok()?;
        let mut stack = 0..0;
        if SuspendThread(handle) != u32::MAX {
            if GetThreadContext(handle, &mut registers.0).is_ok() {
                let from = registers.0.Rsp & !7;
                stack = from..region(from).end.clamp(from, from + MOST as u64);
                let words = (stack.end - stack.start) as usize / 8;
                std::ptr::copy_nonoverlapping(from as *const u64, copy.as_mut_ptr(), words);
                copy.set_len(words);
            }
            ResumeThread(handle);
        }
        let _ = CloseHandle(handle);
        stack
    };
    if copy.is_empty() {
        return None;
    }
    // Everything that points into the stack points into the copy from here on.
    let to = copy.as_ptr() as u64;
    let moved = |word: &mut u64| {
        if stack.contains(word) {
            *word = *word - stack.start + to;
        }
    };
    copy.iter_mut().for_each(moved);
    let c = &mut registers.0;
    [&mut c.Rsp, &mut c.Rbp, &mut c.Rbx, &mut c.Rsi, &mut c.Rdi, &mut c.R12, &mut c.R13, &mut c.R14, &mut c.R15].into_iter().for_each(moved);
    let within = to..to + copy.len() as u64 * 8;
    Some(names(&walk(c, within)))
}

/// The addresses from the innermost call outwards.
fn walk(context: &mut CONTEXT, stack: std::ops::Range<u64>) -> Vec<u64> {
    let mut found = Vec::new();
    while found.len() < 64 && stack.contains(&context.Rsp) {
        let at = context.Rip;
        let mut base = 0;
        // SAFETY: looks the address up in the loaded programs' tables.
        let function = unsafe { RtlLookupFunctionEntry(at, &mut base, None) };
        if function.is_null() {
            // Only the innermost call may have no entry, or have jumped to nowhere: what called it
            // is on top of the stack.
            if !found.is_empty() || context.Rsp + 8 > stack.end {
                break;
            }
            // SAFETY: inside the stack, as just checked.
            context.Rip = unsafe { *(context.Rsp as *const u64) };
            context.Rsp += 8;
        } else {
            let (mut data, mut frame) = (std::ptr::null_mut(), 0);
            // SAFETY: the entry belongs to `at`, and the registers point into `stack`.
            unsafe { RtlVirtualUnwind(UNW_FLAG_NHANDLER, base, at, function, context, &mut data, &mut frame, None) };
        }
        found.push(at);
        if context.Rip == 0 {
            break;
        }
    }
    found
}

/// The calls that led here, for a panic.
pub fn here() -> Vec<String> {
    let mut found = [std::ptr::null_mut(); 62];
    // SAFETY: fills the array and says how much of it.
    let count = unsafe { RtlCaptureStackBackTrace(1, &mut found, None) };
    names(&found[..count.into()].iter().map(|at| *at as u64).collect::<Vec<_>>())
}

/// "glaze_apps+0x12ab34": `scripts/symbols.ps1` turns that into a function with the symbols kept
/// from the release. Of code that isn't ours only the first call in a row is named.
fn names(addresses: &[u64]) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut before = true;
    for &address in addresses {
        let (module, base) = module(address);
        let own = module.starts_with("glaze") || module.starts_with("stillkit");
        if own || before {
            found.push(match module.as_str() {
                "driver" | "other" => module,
                _ => format!("{module}+{:#x}", address.saturating_sub(base)),
            });
        }
        before = own;
    }
    found.truncate(24);
    found
}

/// Whose code is at `address`, and where that was loaded. Asks the memory manager, not the
/// loader, whose lock the crashed thread may hold.
fn module(address: u64) -> (String, u64) {
    let mut about = MEMORY_BASIC_INFORMATION::default();
    let mut path = [0u16; 520];
    // SAFETY: both only describe the address, into buffers of the sizes given.
    let len = unsafe {
        VirtualQuery(Some(address as *const _), &mut about, size_of_val(&about));
        GetMappedFileNameW(GetCurrentProcess(), address as *const _, &mut path)
    };
    (module_name(&String::from_utf16_lossy(&path[..len as usize])), about.AllocationBase as u64)
}

/// The name of a program or library of ours or of Windows. Others stay unnamed: which programs a
/// person has is theirs to know.
pub fn module_name(path: &str) -> String {
    let path = path.to_lowercase();
    let file = path.rsplit('\\').next().unwrap_or_default();
    let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem).replace('-', "_");
    let plain = !stem.is_empty() && stem.len() <= 60 && stem.bytes().all(|c| c.is_ascii_alphanumeric() || b"_.".contains(&c));
    if path.contains("\\driverstore\\") {
        "driver".into()
    } else if plain && (stem.starts_with("glaze") || path.contains("\\windows\\")) {
        stem
    } else {
        "other".into()
    }
}

fn program() -> String {
    let exe = std::env::current_exe().unwrap_or_default();
    exe.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

// --- The log ------------------------------------------------------------------------------------

/// The ordinary logger, which also hands problems on.
pub(crate) struct Logger(pub env_logger::Logger);

impl log::Log for Logger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        self.0.enabled(metadata)
    }

    fn log(&self, record: &log::Record) {
        self.0.log(record);
        let ours = record.target().starts_with("glaze") || record.target().starts_with("stillkit");
        if record.level() <= log::Level::Warn && ours && !record.target().starts_with(TARGET) && LISTENER.get().is_some() {
            logged(record);
        }
    }

    fn flush(&self) {
        self.0.flush();
    }
}

/// Logs what a person was told went wrong, as coming from the caller's place in the code.
#[track_caller]
pub fn shown(text: &str) {
    let at = std::panic::Location::caller();
    let mut record = log::Record::builder();
    record.level(log::Level::Warn).target("glaze_shown").file(Some(at.file())).line(Some(at.line()));
    log::logger().log(&record.args(format_args!("{text}")).build());
}

/// The target of lines that are told in another way already.
pub(crate) const TOLD: &str = TARGET;

fn logged(record: &log::Record) {
    static SEEN: Mutex<Option<HashSet<(String, u32, Option<i32>)>>> = Mutex::new(None);
    /// A process that fails in more ways than this has said enough.
    const MOST: usize = 20;
    let (file, line) = (record.file().unwrap_or_default(), record.line().unwrap_or_default());
    let code = code_in(&record.args().to_string());
    {
        let Ok(mut seen) = SEEN.lock() else { return };
        let seen = seen.get_or_insert_default();
        if seen.len() >= MOST || !seen.insert((file.to_owned(), line, code)) {
            return;
        }
    }
    say(&Trouble::Logged { error: record.level() == log::Level::Error, file, line, code });
}

/// The Windows error a message names: "(0x80070005)" or "(os error 5)".
fn code_in(text: &str) -> Option<i32> {
    if let Some((_, rest)) = text.split_once("os error ") {
        return rest.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok();
    }
    text.match_indices("0x").find_map(|(at, _)| {
        let digits: String = text[at + 2..].chars().take_while(char::is_ascii_hexdigit).collect();
        (digits.len() == 8).then(|| u32::from_str_radix(&digits, 16).ok().map(|code| code as i32)).flatten()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_names_its_windows_error() {
        assert_eq!(code_in("reading x: Access is denied. (os error 5)"), Some(5));
        assert_eq!(code_in("swap chain: The device was removed. (0x887A0005)"), Some(0x887A_0005_u32 as i32));
        assert_eq!(code_in("window 0x1f03 has no icon"), None);
    }

    #[test]
    fn only_our_code_and_windows_is_named() {
        assert_eq!(module_name(r"\Device\HarddiskVolume3\Users\a\Programs\Glaze\glaze-files.exe"), "glaze_files");
        assert_eq!(module_name(r"C:\Windows\System32\ntdll.dll"), "ntdll");
        assert_eq!(module_name(r"C:\Windows\System32\DriverStore\FileRepository\nv\nvwgf2umx.dll"), "driver");
        assert_eq!(module_name(r"C:\Program Files\Private Tool\hook.dll"), "other");
        assert_eq!(module_name(""), "other");
    }

    #[test]
    fn a_stack_says_where_it_is() {
        let stack = here();
        assert!(stack[0].starts_with("glaze_desktop"), "{stack:?}");
    }

    /// One freeze, seen from the outside: the test's own thread is the frozen one.
    #[test]
    fn a_freeze_is_told_with_what_was_running_and_waiting_is_not() {
        static HEARD: Mutex<Vec<(u32, bool, Vec<String>)>> = Mutex::new(Vec::new());
        tell(|trouble| {
            if let Trouble::Froze { milliseconds, over, stack } = trouble {
                HEARD.lock().unwrap().push((*milliseconds, *over, stack.to_vec()));
            }
        });
        start();
        std::thread::spawn(|| {
            watch();
            wait(|| std::thread::sleep(Duration::from_millis(FREEZE * 5 / 3)));
            assert!(HEARD.lock().unwrap().is_empty(), "waiting is no freeze");
            std::thread::sleep(Duration::from_millis(FREEZE * 5 / 3));
            wait(|| std::thread::sleep(Duration::from_millis(300)));
        })
        .join()
        .unwrap();
        let heard = HEARD.lock().unwrap();
        let [(milliseconds, true, stack)] = heard.as_slice() else { panic!("{heard:?}") };
        assert!((FREEZE as u32..LONG as u32).contains(milliseconds), "{milliseconds}");
        assert!(stack[0].starts_with("ntdll+0x") && stack.iter().any(|call| call.starts_with("glaze_desktop")), "{stack:?}");
    }
}
