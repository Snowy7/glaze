//! The windows Windows' Store-app support makes for itself. It asks for them above all ordinary
//! windows (`CreateWindowInBand`), which Windows allows only to Explorer, and ends the process
//! when that is refused. Its calls are led through here instead, only in this process: a refused
//! window is made as an ordinary one.
//!
//! The approach is PawShell's (MIT, see THIRD-PARTY-NOTICES.md).

use std::ffi::c_void;
use std::sync::OnceLock;

use windows::Win32::Foundation::{HINSTANCE, HWND};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Memory::{PAGE_PROTECTION_FLAGS, PAGE_READWRITE, VirtualProtect};
use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, HMENU, WINDOW_EX_STYLE, WINDOW_STYLE, WS_EX_TOOLWINDOW};
use windows::core::{HSTRING, PCSTR, PCWSTR, s, w};

const MODULES: [&str; 6] = [
    "twinui.pcshell.dll",
    "twinui.dll",
    "windows.immersiveshell.serviceprovider.dll",
    "Windows.UI.Immersive.dll",
    "twinapi.dll",
    "Windows.UI.dll",
];

type Band = unsafe extern "system" fn(u32, PCWSTR, PCWSTR, u32, i32, i32, i32, i32, HWND, HMENU, HINSTANCE, *const c_void, u32) -> HWND;

static WINDOWS_OWN: OnceLock<Band> = OnceLock::new();

/// Leads the calls of all these modules here. How many there were.
pub fn redirect() -> usize {
    // SAFETY: `CreateWindowInBand` has this signature; the modules stay loaded from here on.
    unsafe {
        let own = LoadLibraryW(w!("user32.dll")).ok().and_then(|m| GetProcAddress(m, s!("CreateWindowInBand")));
        let Some(own) = own else { return 0 };
        let _ = WINDOWS_OWN.set(std::mem::transmute::<unsafe extern "system" fn() -> isize, Band>(own));
        let modules = MODULES.iter().filter_map(|m| LoadLibraryW(&HSTRING::from(*m)).ok());
        modules.map(|module| patch(module.0.cast())).sum()
    }
}

#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn in_band(
    ex: u32,
    class: PCWSTR,
    title: PCWSTR,
    style: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    parent: HWND,
    menu: HMENU,
    instance: HINSTANCE,
    param: *const c_void,
    band: u32,
) -> HWND {
    // SAFETY: the caller's own arguments, passed on as they came.
    unsafe {
        let own = WINDOWS_OWN.get().map_or(HWND::default(), |own| {
            own(ex, class, title, style, x, y, width, height, parent, menu, instance, param, band)
        });
        if !own.is_invalid() {
            return own;
        }
        let ordinary = CreateWindowExW(
            WINDOW_EX_STYLE(ex) | WS_EX_TOOLWINDOW,
            class,
            title,
            WINDOW_STYLE(style),
            x,
            y,
            width,
            height,
            Some(parent),
            Some(menu),
            Some(instance),
            Some(param),
        );
        ordinary.unwrap_or_else(|error| {
            log::warn!("a window of the Store apps' support (band {band}): {error}");
            HWND::default()
        })
    }
}

#[allow(clippy::too_many_arguments)]
unsafe extern "system" fn in_band_ex(
    ex: u32,
    class: PCWSTR,
    title: PCWSTR,
    style: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    parent: HWND,
    menu: HMENU,
    instance: HINSTANCE,
    param: *const c_void,
    band: u32,
    _flags: u32,
) -> HWND {
    // SAFETY: as above.
    unsafe { in_band(ex, class, title, style, x, y, width, height, parent, menu, instance, param, band) }
}

/// Changes the two functions in a loaded module's import tables.
unsafe fn patch(base: *mut u8) -> usize {
    // SAFETY: a loaded 64-bit module, read by the layout its headers give.
    unsafe {
        let read = |at: usize| base.add(at).cast::<u32>().read_unaligned() as usize;
        // The data directories, 112 bytes into the optional header.
        let directories = read(0x3C) + 24 + 112;
        let mut changed = 0;
        // Ordinary imports: names, ..., name of the module, slots.
        let mut at = read(directories + 8);
        while at != 0 && read(at + 12) != 0 {
            let slots = read(at + 16);
            changed += thunks(base, if read(at) != 0 { read(at) } else { slots }, slots);
            at += 20;
        }
        // Imports loaded at their first use.
        let mut at = read(directories + 13 * 8);
        while at != 0 && read(at + 4) != 0 {
            changed += thunks(base, read(at + 16), read(at + 12));
            at += 32;
        }
        changed
    }
}

unsafe fn thunks(base: *mut u8, names: usize, slots: usize) -> usize {
    let mut changed = 0;
    // SAFETY: as in `patch`; both tables end with a zero.
    unsafe {
        for i in 0.. {
            let name = base.add(names + i * 8).cast::<u64>().read_unaligned();
            if name == 0 {
                break;
            }
            if name >> 63 == 1 {
                continue; // by number
            }
            let to = match PCSTR(base.add(name as usize + 2)).as_bytes() {
                b"CreateWindowInBand" => in_band as *const () as usize,
                b"CreateWindowInBandEx" => in_band_ex as *const () as usize,
                _ => continue,
            };
            let slot = base.add(slots + i * 8).cast::<usize>();
            let mut old = PAGE_PROTECTION_FLAGS::default();
            if VirtualProtect(slot.cast(), 8, PAGE_READWRITE, &mut old).is_ok() {
                slot.write_unaligned(to);
                let _ = VirtualProtect(slot.cast(), 8, old, &mut old);
                changed += 1;
            }
        }
    }
    changed
}
