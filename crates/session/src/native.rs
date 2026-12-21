//! The shell's global shortcuts, desktop notifications, and secondary screens.
use crate::{
    app::{Message, Side},
    workspace,
};
use anyhow::{Result, ensure};
use glaze_app::{
    Handle, Overlay, Place,
    glaze_ui::{self, Image, next_event, platform::windows::host},
};
use std::{
    cell::RefCell,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::SystemTime,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        UI::{
            Accessibility::*,
            Input::KeyboardAndMouse::*,
            Shell::{DefSubclassProc, SetWindowSubclass},
            WindowsAndMessaging::*,
        },
    },
    core::BOOL,
};

struct Hooks {
    handle: Handle<Message>,
    shell: bool,
    events: Vec<HWINEVENTHOOK>,
}
thread_local! {
    static HOOKS: RefCell<Option<Hooks>> = const { RefCell::new(None) };
}

fn send(message: Message) {
    HOOKS.with_borrow(|hooks| {
        if let Some(hooks) = hooks {
            hooks.handle.send(message);
        }
    });
}

pub fn install(hwnd: HWND, shell: bool, handle: Handle<Message>) -> Result<()> {
    // SAFETY: this frame owns hwnd. Static callbacks run on the UI thread and are
    // removed at window destruction, including on partially completed startup.
    unsafe {
        SetWindowSubclass(hwnd, Some(subclass), 0x676c, 0).ok()?;
        let mut hooks = Hooks {
            handle,
            shell,
            events: vec![],
        };
        let mut watch = |a, b| {
            hooks.events.push(SetWinEventHook(
                a,
                b,
                None,
                Some(changed),
                0,
                0,
                WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
            ));
        };
        watch(EVENT_SYSTEM_DESKTOPSWITCH, EVENT_SYSTEM_DESKTOPSWITCH);
        if shell {
            watch(EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE);
            watch(EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_NAMECHANGE);
        }
        HOOKS.with_borrow_mut(|slot| *slot = Some(hooks));
        if shell {
            let mods = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
            RegisterHotKey(Some(hwnd), 11, mods, VK_END.0.into())?;
            RegisterHotKey(Some(hwnd), 12, mods, VK_HOME.0.into())?;
        }
    }
    Ok(())
}

unsafe extern "system" fn changed(
    _: HWINEVENTHOOK,
    event: u32,
    _: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    if event == EVENT_SYSTEM_DESKTOPSWITCH {
        send(Message::Activated);
    } else if object == 0 && child == 0 {
        send(Message::Refresh);
    }
}

const CLOCK: usize = 0x7711;

pub fn clock(hwnd: HWND, active: bool) {
    // SAFETY: this timer belongs to our own UI thread. One wake at the minute boundary.
    unsafe {
        let _ = KillTimer(Some(hwnd), CLOCK);
        if active && !IsIconic(hwnd).as_bool() {
            let ms = SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis();
            SetTimer(Some(hwnd), CLOCK, 60_000 - (ms % 60_000) as u32, None);
        }
    }
}

unsafe extern "system" fn subclass(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    let shell = HOOKS.with_borrow(|slot| slot.as_ref().is_some_and(|h| h.shell));
    match msg {
        WM_ACTIVATE if w.0 & 0xffff != 0 => send(Message::Activated),
        WM_DISPLAYCHANGE | WM_DPICHANGED if shell => send(Message::Displays),
        WM_TIMECHANGE if shell => send(Message::Clock),
        WM_TIMER if w.0 == CLOCK => send(Message::Clock),
        WM_HOTKEY if shell && w.0 == 11 => send(Message::Return),
        WM_HOTKEY if shell && w.0 == 12 => send(Message::Home),
        workspace::PING if shell => return LRESULT(workspace::ACK as _),
        WM_NCDESTROY => {
            if let Some(hooks) = HOOKS.with_borrow_mut(Option::take) {
                // SAFETY: releasing this thread's registrations, if installed.
                unsafe {
                    for hook in hooks.events {
                        let _ = UnhookWinEvent(hook);
                    }
                    if hooks.shell {
                        let _ = UnregisterHotKey(Some(hwnd), 11);
                        let _ = UnregisterHotKey(Some(hwnd), 12);
                    }
                }
            }
        }
        _ => {}
    }
    // SAFETY: pass the original message along the subclass chain.
    unsafe { DefSubclassProc(hwnd, msg, w, l) }
}

pub fn foreground(hwnd: HWND) {
    // SAFETY: our own primary surface, in response to a user action.
    unsafe {
        if IsIconic(hwnd).as_bool() {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        let _ = SetForegroundWindow(hwnd);
    }
}

pub fn arrange(hwnd: HWND) -> Result<Vec<Place>> {
    unsafe extern "system" fn monitor(_: HMONITOR, _: HDC, rect: *mut RECT, data: LPARAM) -> BOOL {
        // SAFETY: both arguments live through the synchronous callback.
        let (r, screens) = unsafe { (*rect, &mut *(data.0 as *mut Vec<Place>)) };
        let at = (r.left, r.top);
        if at != (0, 0) {
            screens.push(Place {
                at,
                size: ((r.right - r.left) as u32, (r.bottom - r.top) as u32),
                scale: glaze_ui::screen_at(r.left, r.top).dpi as f32 / 96.,
            });
        }
        true.into()
    }
    let mut screens = Vec::new();
    let (w, h) = host::screen_size();
    // SAFETY: the primary monitor starts at (0,0) in virtual screen coordinates.
    unsafe {
        SetWindowPos(hwnd, None, 0, 0, w, h, SWP_NOACTIVATE | SWP_NOZORDER)?;
        EnumDisplayMonitors(None, None, Some(monitor), LPARAM(&raw mut screens as isize)).ok()?;
    }
    Ok(screens)
}

/// Secondary surfaces have their own thread-local stillkit event queue. Replacing
/// the display layout wakes that queue even if every surface was idle.
pub struct Screens {
    stop: Arc<AtomicBool>,
    wake: glaze_ui::Waker,
}
impl Drop for Screens {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.wake.wake();
    }
}

pub fn sides(
    places: Vec<Place>,
    wallpaper: Option<Arc<Image>>,
    handle: &Handle<Message>,
    generation: u64,
) {
    if places.is_empty() {
        handle.send(Message::Screens(generation, Ok(None)));
        return;
    }
    handle.spawn("session-displays", move |handle| {
        let run = || -> Result<()> {
            let mut panels = vec![];
            for place in places {
                let model = Side::new(handle.clone(), wallpaper.clone());
                let panel = Overlay::new("Glaze Desktop", false, model, place)?;
                // SAFETY: move our wallpaper out of the popup band, below application windows.
                unsafe {
                    SetWindowPos(
                        panel.hwnd(),
                        Some(HWND_BOTTOM),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                    )?;
                    ensure!(
                        IsWindowVisible(panel.hwnd()).as_bool(),
                        "A display could not show its return controls."
                    );
                }
                panels.push(panel);
            }
            let stop = Arc::new(AtomicBool::new(false));
            handle.send(Message::Screens(
                generation,
                Ok(Some(Screens {
                    stop: stop.clone(),
                    wake: glaze_ui::waker(),
                })),
            ));
            while !stop.load(Ordering::Acquire) {
                while let Some((id, event)) = next_event() {
                    if let Some(panel) = panels.iter_mut().find(|p| p.id() == id) {
                        panel.handle(&event);
                    }
                }
                let mut wake = None;
                for panel in &mut panels {
                    if let Some(next) = panel.frame()? {
                        wake = Some(wake.map_or(next, |old| next.min(old)));
                    }
                }
                host::wake_at(wake);
                if !stop.load(Ordering::Acquire) {
                    host::wait();
                }
            }
            Ok(())
        };
        if let Err(why) = run() {
            handle.send(Message::Screens(generation, Err(why)));
        }
    });
}
