//! What the shell adds to the opt-in error reports. Nothing here runs a timer: each function is
//! called where the shell already logs the problem, and does nothing unless reports are on.
use std::collections::HashSet;
use std::sync::{LazyLock, Mutex};

use glaze_telemetry::{ConfigFile, Event, HealthCause, KeyClass, Surface, report};

use crate::widgets::health::{Cause, Health};

/// A window or its picture couldn't be made. The same failure repeats on every frame, so each
/// error code counts once per surface and run.
pub fn surface_failed(surface: Surface, error: &anyhow::Error) {
    static SEEN: LazyLock<Mutex<HashSet<(u8, i32)>>> = LazyLock::new(Default::default);
    let code = error.chain().find_map(|e| e.downcast_ref::<windows::core::Error>()).map_or(0, |e| e.code().0);
    if SEEN.lock().is_ok_and(|mut seen| seen.insert((surface as u8, code))) {
        report(Event::SurfaceFailed { surface, hresult: code });
    }
}

/// A settings file that can't be used; the last good settings stay.
pub fn config_rejected(file: ConfigFile) {
    report(Event::ConfigRejected { file, key_class: KeyClass::Unknown });
}

/// A flicker episode. Which widget it was stays here.
pub fn widget_health(health: &Health) {
    let cause = match health.cause {
        Cause::Blinks => HealthCause::RepeatedVisibility,
        Cause::Recreations => HealthCause::SurfaceRecreation,
        Cause::ZOrder => HealthCause::ZOrderFight,
        Cause::GlassFlips => HealthCause::GlassFlip,
        Cause::DisplayRebuilds => HealthCause::DisplayChange,
    };
    report(Event::WidgetHealth {
        hide_show_count: health.blinks,
        surface_recreation_count: health.recreations,
        z_order_fight_count: health.z_order,
        glass_flip_count: health.glass_flips,
        display_rebuild_count: health.display_rebuilds,
        window_seconds: crate::widgets::health::WINDOW.as_secs() as u32,
        display_count: health.displays as u32,
        cause,
    });
}
