//! Read-only measurements of this Studio process, never another window or desktop component.
#[derive(Debug, Clone, Copy)]
pub struct Memory {
    pub working_mb: f64,
    #[cfg(test)]
    pub private_mb: f64,
}

/// Temporary picture factories; bitmap caches never retain widget models.
#[derive(Default)]
pub struct Raster(pub std::cell::RefCell<Option<glaze_ui::Ui>>);
impl std::fmt::Debug for Raster {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Raster")
    }
}

pub fn raster_ui(app: &crate::app::App) -> Option<std::cell::RefMut<'_, glaze_ui::Ui>> {
    let mut raster = app.panel.as_ref()?.raster.0.borrow_mut();
    if raster.is_none() {
        let mut ui = glaze_ui::Ui::isolated().ok()?;
        ui.text.set_capacity(24);
        *raster = Some(ui);
    }
    Some(std::cell::RefMut::map(raster, |raster| {
        raster.as_mut().unwrap()
    }))
}

/// The picture is complete. Its fonts stay for the next one (a slider redraws it every
/// frame) and go with everything else unused once Studio is idle ([`idle`]).
pub fn finish_raster(app: &crate::app::App) {
    app.panel.as_ref().unwrap().reclaim_heap.set(true);
}

/// Lay out at widget size, then paint those operations once at the displayed pixel size.
/// This preserves text fitting without allocating a native intermediate bitmap.
pub fn scale_picture(ops: &mut [glaze_ui::Op], scale: f32) {
    // stillkit owns the per-op arithmetic, so a new op never needs a case here.
    for op in ops {
        op.scale(scale);
    }
}

/// Temporary software canvases can finish after a page's async wallpaper decode.
/// Their released allocations go back to Windows once Studio is idle.
pub fn raster_finished(app: &crate::app::App) {
    app.panel.as_ref().unwrap().reclaim_heap.set(true);
}

/// Stops a page's queued picture work. What it already decoded lasts until Studio is idle, so
/// going back and forth between pages never waits for it again.
pub fn leave_page(app: &crate::app::App) {
    if app.panel.as_ref().unwrap().page != super::Page::History {
        super::history::cancel(app);
    }
    // Snapshot rasters live only while their History rows are on screen.
    app.panel
        .as_ref()
        .unwrap()
        .history
        .borrow()
        .pictures
        .borrow_mut()
        .clear();
    if app.fixture {
        return;
    }
    app.images.borrow_mut().leave_page();
    app.stage.borrow_mut().forget_found();
    app.panel.as_ref().unwrap().reclaim_heap.set(true);
}

/// Nothing has changed for a moment: hand back what the page on screen does not use.
pub fn idle(app: &crate::app::App) {
    let state = app.panel.as_ref().unwrap();
    state.reclaim_at.set(None);
    state.raster.0.borrow_mut().take();
    app.images.borrow_mut().release_unshown();
    super::choosers::release_unshown(app);
    // Native thumbnail/icon providers are page-owned too. COM unloads only libraries
    // whose objects and calls have all been released; active UI factories stay live.
    unsafe { windows::Win32::System::Com::CoFreeUnusedLibrariesEx(0, None); }
    optimize_heap();
}

/// Release the previous canvas and retained list before constructing the next page's pictures.
pub fn prepare_frame(app: &crate::app::App, surface: &mut glaze_ui::Surface) {
    let Some(state) = &app.panel else { return };
    let page =
        if matches!(state.page, super::Page::Top | super::Page::Dock) && app.nav.module.is_some() {
            super::Page::Module
        } else {
            state.page
        };
    if state.specimen_page.get() != Some(page) {
        surface.release();
    }
}

/// Schedules [`idle`] when the presented frame left something to release. Every such frame
/// moves it later: a drag or a scroll never pays for the clean-up.
pub fn reclaim(app: &crate::app::App) {
    let state = app.panel.as_ref().unwrap();
    if state.reclaim_heap.replace(false) && !app.fixture {
        state.reclaim_at.set(Some(std::time::Instant::now() + IDLE));
    }
}

const IDLE: std::time::Duration = std::time::Duration::from_millis(1500);

pub(crate) fn optimize_heap() {
    #[repr(C)]
    struct HeapOptimizeResourcesInformation {
        version: u32,
        flags: u32,
    }
    let information = HeapOptimizeResourcesInformation {
        version: 1,
        flags: 0,
    };
    // SAFETY: a versioned input buffer for the documented current-process heap operation.
    // Null selects this process's heaps; this releases unused committed pages, not live data.
    let _ = unsafe {
        windows::Win32::System::Memory::HeapSetInformation(
            None,
            windows::Win32::System::Memory::HeapOptimizeResources,
            Some((&raw const information).cast()),
            size_of::<HeapOptimizeResourcesInformation>(),
        )
    };
}

pub fn memory(fixture: bool) -> Option<Memory> {
    if fixture {
        return Some(Memory {
            working_mb: 32.0,
            #[cfg(test)]
            private_mb: 24.0,
        });
    }
    use windows::Win32::System::{
        ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS_EX},
        Threading::GetCurrentProcess,
    };
    let mut counters = PROCESS_MEMORY_COUNTERS_EX {
        cb: size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32,
        ..Default::default()
    };
    // SAFETY: the current-process pseudo handle needs no close; the writable buffer has the declared size.
    unsafe { GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut counters).cast(), counters.cb) }
        .ok()?;
    Some(Memory {
        working_mb: counters.WorkingSetSize as f64 / 1048576.0,
        #[cfg(test)]
        private_mb: counters.PrivateUsage as f64 / 1048576.0,
    })
}

/// The selected display's current refresh rate, read from Windows without changing its mode.
pub fn refresh_rate(app: &crate::app::App) -> Option<u32> {
    if app.fixture {
        return Some(144);
    }
    use windows::Win32::Graphics::Gdi::{DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW};
    let monitor = app.display()?;
    let device = windows::core::HSTRING::from(&monitor.device);
    let mut mode = DEVMODEW {
        dmSize: size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    // SAFETY: a read-only query with a correctly sized writable DEVMODEW.
    unsafe { EnumDisplaySettingsW(&device, ENUM_CURRENT_SETTINGS, &mut mode) }
        .as_bool()
        .then_some(mode.dmDisplayFrequency)
        .filter(|hz| (1..=360).contains(hz))
}
