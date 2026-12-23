//! The first thing anyone sees: the screen turns into a Glaze desktop. The picture comes up, the
//! bar, the dock and two widgets slide in, and the greeting stands in the middle of them. The
//! steps after it keep the desktop behind them, blurred ([`behind`]).

use super::{
    controls::{button, font, height, text},
    first_run::{centered, copy, ease, next_label},
};
use crate::{
    actions::Action,
    app::App,
    theme::glyph,
    ui::B,
};
use glaze_ui::controls::{Align, ButtonKind, key};
use glaze_ui::{Image, Rect, Rgba};
use std::sync::Arc;
use windows::Win32::Foundation::SYSTEMTIME;

/// "Stars over the Peak" by Andy Betts (CC BY-SA 4.0): Setup brings only small previews of the
/// wallpapers, and this one fills a screen.
const PICTURE: &[u8] = include_bytes!("../../assets/welcome.jpg");
const LOGO: &[u8] = include_bytes!("../../../../assets/logo/png/mark-256.png");

const INK: Rgba = Rgba::new(1.0, 1.0, 1.0, 0.96);
const DIM: Rgba = Rgba::new(1.0, 1.0, 1.0, 0.72);
const GLASS: Rgba = Rgba::new(0.05, 0.06, 0.09, 0.46);

/// The decoded pictures. The sharp one is only kept while the welcome is on screen.
#[derive(Debug, Clone, Default)]
pub struct Scene {
    sharp: Option<Arc<Image>>,
    soft: Option<Arc<Image>>,
    logo: Option<Arc<Image>>,
}

/// The scene's pictures, decoded on first use; `sharp` says whether the full one is needed.
fn scene(app: &App, sharp: bool) -> Scene {
    let mut state = app.panel.as_ref().unwrap().first_run.borrow_mut();
    let Some(state) = state.as_mut() else { return Scene::default() };
    let scene = &mut state.scene;
    if scene.sharp.is_none() && (sharp || scene.soft.is_none()) {
        scene.sharp = glaze_app::picture::read(PICTURE).ok().map(Arc::new);
        scene.soft = scene.sharp.as_ref().map(|image| Arc::new(super::specimens::soft(image, 9, (480, 270))));
    }
    if scene.logo.is_none() {
        scene.logo = glaze_app::picture::read(LOGO).ok().map(Arc::new);
    }
    let shown = scene.clone();
    if !sharp {
        scene.sharp = None;
    }
    shown
}

/// The desktop behind every step: the person's wallpaper, or the welcome's picture while Glaze
/// shows none, blurred and dark enough to read on.
pub fn behind(app: &App, b: &mut B, full: Rect) {
    b.fill(full, 0.0, b.p.chrome);
    let own = app.wallpaper_enabled().then(|| super::specimens::frosted_wallpaper(app, 56.0, 480)).flatten();
    if let Some(image) = own.or_else(|| scene(app, false).soft) {
        crate::stage::image_cover(b, full, &image, 1.0);
        b.fill(full, 0.0, b.p.chrome.with_alpha(0.76));
    }
}

/// The time the scene shows: now, and one fixed evening in fixtures.
fn now(app: &App) -> SYSTEMTIME {
    if app.fixture {
        return SYSTEMTIME { wYear: 2026, wMonth: 11, wDayOfWeek: 5, wDay: 6, wHour: 20, wMinute: 42, ..Default::default() };
    }
    // SAFETY: reads the system's local date and time into a returned value.
    let now = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    let left = 60_000 - u64::from(now.wSecond) * 1000 - u64::from(now.wMilliseconds);
    let next = std::time::Instant::now() + std::time::Duration::from_millis(left);
    app.panel.as_ref().unwrap().next_minute.set(Some(next));
    now
}

fn words(pattern: &str, at: &SYSTEMTIME) -> String {
    glaze_bars::clock::format(&glaze_bars::config::ClockConfig { seconds: false, format: Some(pattern.into()) }, at)
}

/// A piece of glass at `at`: the blurred picture that lies behind `rest`, where it comes to
/// stand, under a dark tint.
fn glass(b: &mut B, soft: Option<&Arc<Image>>, full: Rect, rest: Rect, at: Rect, radius: f32) {
    if let Some(image) = soft {
        let cover = crate::stage::cover_source(full, image);
        let scale = cover.width() / full.width();
        b.list.ops.push(glaze_ui::Op::RoundedImage {
            rect: at,
            image: image.clone(),
            opacity: 1.0,
            source: Some(Rect::new(
                cover.left + (rest.left - full.left) * scale,
                cover.top + (rest.top - full.top) * scale,
                rest.width() * scale,
                rest.height() * scale,
            )),
            radius,
        });
    }
    b.fill(at, radius, GLASS);
}

pub fn draw(app: &App, b: &mut B, full: Rect, t: f32) {
    let scene = scene(app, true);
    let soft = scene.soft.as_ref();
    let at = now(app);
    b.fill(full, 0.0, Rgba::new(0.0, 0.0, 0.0, 1.0));
    if let Some(image) = &scene.sharp {
        crate::stage::image_cover(b, full, image, ease(t, 0.1, 1.1));
    }
    let roomy = full.width() >= b.px(1180.0) && full.height() >= b.px(640.0);
    let bar = top_bar(b, soft, full, ease(t, 0.9, 0.7), &at);
    if full.height() >= b.px(600.0) {
        dock(app, b, soft, full, ease(t, 1.1, 0.8));
    }
    if roomy {
        let area = Rect::new(full.right - b.px(24.0 + 252.0), full.top + bar + b.px(20.0), b.px(252.0), b.px(384.0));
        clock(b, soft, full, area, ease(t, 1.4, 0.8), &at);
        month(b, soft, full, area, ease(t, 1.55, 0.8), &at);
    }
    greeting(app, b, &scene, full, bar, t);
    if ease(t, 2.0, 0.4) >= 1.0 {
        let line = Rect::new(full.left + b.px(24.0), full.bottom - b.px(36.0), b.px(300.0), b.px(20.0));
        text(b, line, "Stars over the Peak, by Andy Betts", 11.0, 400, DIM.with_alpha(0.5), Align::Start);
    }
}

fn greeting(app: &App, b: &mut B, scene: &Scene, full: Rect, bar: f32, t: f32) {
    let mut y = full.top + bar + ((full.height() - b.px(640.0)) * 0.17).clamp(b.px(14.0), b.px(140.0));
    let middle = full.left + full.width() / 2.0;
    // The mark grows in, then the words rise, then the button.
    let a = ease(t, 0.5, 0.8);
    let size = b.px(84.0) * (0.85 + 0.15 * a);
    if let Some(logo) = &scene.logo {
        let mark = Rect::new(middle - size / 2.0, y + (b.px(84.0) - size) / 2.0, size, size);
        crate::stage::image_cover(b, mark, logo, a);
    }
    y += b.px(84.0 + 26.0);
    let width = (full.width() - b.px(48.0)).min(b.px(700.0));
    let line = |y: f32, h: f32| Rect::new(middle - width / 2.0, y, width, h);
    let (heading, sentence) = copy(super::first_run::WELCOME);
    let a = ease(t, 0.9, 0.8);
    centered(b, line(y + b.px(16.0) * (1.0 - a), b.px(70.0)), heading, 54.0, 700, INK.with_alpha(INK.a * a));
    y += b.px(70.0 + 10.0);
    let a = ease(t, 1.2, 0.8);
    centered(b, line(y + b.px(16.0) * (1.0 - a), b.px(28.0)), sentence, 17.0, 400, INK.with_alpha(0.88 * a));
    y += b.px(28.0 + 34.0);
    if t < 2.0 {
        return;
    }
    let (w, h) = (b.px(196.0), height(b, 48.0));
    button(b, Rect::new(middle - w / 2.0, y, w, h), next_label(app), None, true, true, Action::FirstRunNext);
    y += h + b.px(10.0);
    let w = b.button_width("Skip setup", false, true);
    let skip = Rect::new(middle - w / 2.0, y, w, b.px(32.0));
    b.fill(skip, skip.height() / 2.0, GLASS.with_alpha(0.34));
    b.button(key("first-run-skip"), skip, "Skip setup", None, ButtonKind::Ghost, true, Action::FirstRunSkip);
}

/// The bar across the top, sliding down. Returns its height.
fn top_bar(b: &mut B, soft: Option<&Arc<Image>>, full: Rect, a: f32, at: &SYSTEMTIME) -> f32 {
    let h = b.px(34.0);
    let rest = Rect::new(full.left, full.top, full.width(), h);
    let bar = rest.offset(0.0, -h * (1.0 - a));
    glass(b, soft, full, rest, bar, 0.0);
    text(b, Rect::new(bar.left + b.px(18.0), bar.top, b.px(120.0), h), "Glaze", 13.0, 700, INK, Align::Start);
    let clock = format!("{}   {}", words("ddd d MMM", at), time(at));
    let style = font(b, 13.0, 600);
    let width = b.measure(&clock, &style).0 + b.px(2.0);
    let mut x = bar.right - b.px(18.0) - width;
    text(b, Rect::new(x, bar.top, width, h), &clock, 13.0, 600, INK, Align::End);
    for symbol in [glyph::SEARCH, glyph::SOUND, glyph::WIFI] {
        x -= b.px(32.0);
        b.icon(Rect::new(x, bar.top, b.px(18.0), h), symbol, 15.0, INK);
    }
    h
}

fn time(at: &SYSTEMTIME) -> String {
    glaze_bars::clock::time_text(&glaze_bars::clock::preferences(), at.wHour.into(), at.wMinute.into(), None)
}

/// Glaze's own apps in the dock, rising one after another.
fn dock(app: &App, b: &mut B, soft: Option<&Arc<Image>>, full: Rect, a: f32) {
    const APPS: [&str; 10] =
        ["files", "settings", "notes", "photos", "media", "clock", "calculator", "capture", "tasks", "tools"];
    let (size, gap, pad) = (b.px(46.0), b.px(12.0), b.px(11.0));
    let count = (((full.width() - b.px(80.0)) / (size + gap)) as usize).clamp(1, APPS.len());
    let width = count as f32 * (size + gap) - gap + pad * 2.0;
    let h = size + pad * 2.0;
    let margin = b.px(14.0);
    let rest = Rect::new(full.left + (full.width() - width) / 2.0, full.bottom - margin - h, width, h);
    let plate = rest.offset(0.0, (h + margin) * (1.0 - a));
    glass(b, soft, full, rest, plate, b.px(22.0));
    for (i, program) in APPS.into_iter().take(count).enumerate() {
        // The last icons are a little behind the first, and all arrive with the plate.
        let late = (1.0 - a) * b.px(4.0) * i as f32;
        super::whats_new::icon(app, b, Rect::new(plate.left + pad + i as f32 * (size + gap), plate.top + pad + late, size, size), program);
    }
}

fn clock(b: &mut B, soft: Option<&Arc<Image>>, full: Rect, area: Rect, a: f32, at: &SYSTEMTIME) {
    let rest = Rect::new(area.left, area.top, area.width(), b.px(122.0));
    let tile = rest.offset((full.right - rest.left) * (1.0 - a), 0.0);
    glass(b, soft, full, rest, tile, b.px(24.0));
    let x = tile.left + b.px(20.0);
    let width = tile.width() - b.px(40.0);
    text(b, Rect::new(x, tile.top + b.px(14.0), width, b.px(62.0)), &time(at), 50.0, 600, INK, Align::Start);
    text(b, Rect::new(x, tile.top + b.px(78.0), width, b.px(24.0)), &words("dddd d MMMM", at), 14.0, 500, DIM, Align::Start);
}

fn month(b: &mut B, soft: Option<&Arc<Image>>, full: Rect, area: Rect, a: f32, at: &SYSTEMTIME) {
    use glaze_ui::calendar::{Date, days_in_month};
    let top = area.top + b.px(122.0 + 14.0);
    let rest = Rect::new(area.left, top, area.width(), area.bottom - top);
    let tile = rest.offset((full.right - rest.left) * (1.0 - a), 0.0);
    glass(b, soft, full, rest, tile, b.px(24.0));
    let (year, month, today) = (i32::from(at.wYear), u32::from(at.wMonth), u32::from(at.wDay));
    let Some(first) = Date::new(year, month, 1) else { return };
    let pad = b.px(16.0);
    let cell = (tile.width() - pad * 2.0) / 7.0;
    let line = b.px(28.0);
    text(b, Rect::new(tile.left + b.px(20.0), tile.top + b.px(14.0), tile.width(), b.px(22.0)), &words("MMMM", at), 14.0, 600, INK, Align::Start);
    let start = glaze_shell::preview::widgets::week_start();
    let before = (first.weekday() + 7 - start) % 7;
    let grid = tile.top + b.px(42.0);
    let place = |index: u32, row: f32| Rect::new(tile.left + pad + index as f32 * cell, grid + row * line, cell, line);
    for day in 0..7 {
        // The first letter of each day's name, from the week this month starts in.
        let date = first.add_days(i64::from(day) - i64::from(before));
        let named = SYSTEMTIME {
            wYear: date.year as u16,
            wMonth: date.month as u16,
            wDay: date.day as u16,
            wDayOfWeek: date.weekday() as u16,
            ..Default::default()
        };
        let name: String = words("ddd", &named).chars().take(1).collect();
        centered(b, place(day, 0.0), &name, 11.0, 600, DIM);
    }
    for day in 1..=days_in_month(year, month) {
        let index = before + day - 1;
        let r = place(index % 7, 1.0 + (index / 7) as f32);
        if day == today {
            let size = b.px(26.0);
            b.fill(Rect::new(r.left + (cell - size) / 2.0, r.top + (line - size) / 2.0, size, size), size / 2.0, INK);
        }
        let ink = if day == today { Rgba::new(0.06, 0.07, 0.10, 1.0) } else { INK };
        centered(b, r, &day.to_string(), 12.0, if day == today { 700 } else { 500 }, ink);
    }
}
