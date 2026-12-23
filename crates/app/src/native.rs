//! The two things an app window needs from Win32 that stillkit's surface doesn't offer: a call
//! while Windows runs its own move and resize loop, and the icon embedded in the executable.
use std::cell::RefCell;
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM},
    Graphics::Gdi::ClientToScreen,
    System::{
        LibraryLoader::GetModuleHandleW,
        Memory::{HeapOptimizeResources, HeapSetInformation},
    },
    UI::{
        Shell::{DefSubclassProc, SetWindowSubclass},
        WindowsAndMessaging::{
            GCLP_HICON, GCLP_HICONSM, ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_SHARED, LoadImageW,
            SendMessageW, SetClassLongPtrW, WM_SETICON, WM_SHOWWINDOW, WM_WINDOWPOSCHANGED,
        },
    },
};

/// Gives memory that was freed back to Windows, instead of keeping it for later.
pub fn trim() {
    // HEAP_OPTIMIZE_RESOURCES_INFORMATION: version 1, no flags.
    let how = [1u32, 0];
    // SAFETY: a documented request for all heaps of the process, with its own small struct.
    let asked = unsafe { HeapSetInformation(None, HeapOptimizeResources, Some((&raw const how).cast()), size_of_val(&how)) };
    if let Err(error) = asked {
        log::debug!("trimming heaps: {error}");
    }
}

type Hook = Box<dyn FnMut()>;
thread_local! {
    static MOVED: RefCell<Option<Hook>> = const { RefCell::new(None) };
}

/// Where the client area starts on screen, in device pixels.
pub fn origin(hwnd: HWND) -> (i32, i32) {
    let mut point = POINT::default();
    // SAFETY: a query of a window into a local.
    let _ = unsafe { ClientToScreen(hwnd, &mut point) };
    (point.x, point.y)
}

/// Runs `hook` after each move, resize, show and hide of the window, inside Windows' own modal
/// loops too. `None` removes it.
pub fn on_moved(hwnd: HWND, hook: Option<Hook>) {
    if hook.is_some() {
        // SAFETY: a static procedure without callback state on this thread's own window.
        let _ = unsafe { SetWindowSubclass(hwnd, Some(subclass), 0x6170, 0) };
    }
    MOVED.with_borrow_mut(|slot| *slot = hook);
}

unsafe extern "system" fn subclass(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    // SAFETY: the message goes on unchanged.
    let result = unsafe { DefSubclassProc(hwnd, msg, w, l) };
    if matches!(msg, WM_WINDOWPOSCHANGED | WM_SHOWWINDOW) {
        // Taken out while it runs, so a move it causes itself cannot run it again.
        if let Some(mut hook) = MOVED.with_borrow_mut(Option::take) {
            hook();
            MOVED.with_borrow_mut(|slot| {
                slot.get_or_insert(hook);
            });
        }
    }
    result
}

/// The executable's own icon (resource 101) for the taskbar, Alt+Tab and the window class.
pub fn set_icon(hwnd: HWND, scale: f32) {
    // SAFETY: resource 101 is embedded by `resource.rs`; LR_SHARED leaves ownership with Windows.
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else {
            return;
        };
        for (kind, class, size) in [
            (ICON_BIG, GCLP_HICON, 32.0),
            (ICON_SMALL, GCLP_HICONSM, 16.0),
        ] {
            let size = (size * scale).round() as i32;
            let name = windows::core::PCWSTR(101usize as *const u16);
            let Ok(icon) = LoadImageW(Some(module.into()), name, IMAGE_ICON, size, size, LR_SHARED)
            else {
                continue; // an example or test binary has no icon
            };
            let _ = SendMessageW(
                hwnd,
                WM_SETICON,
                Some(WPARAM(kind as usize)),
                Some(LPARAM(icon.0 as isize)),
            );
            SetClassLongPtrW(hwnd, class, icon.0 as isize);
        }
    }
}
