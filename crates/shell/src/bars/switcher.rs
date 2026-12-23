//! The window switcher (Alt+Tab; Win+Tab without Explorer): the open windows, the last used
//! first, each with its live picture, in the middle of the monitor in use. It never has the
//! keyboard: the key hook sends it what its keys mean (`glaze_bars::flyouts::winkey`), and a
//! short press switches without it ever showing.
use super::look::Tokens;
use super::preview::{Cell, corner, glass, masks};
use super::services::OpenWindow;
use anyhow::Result;
use glaze_bars::flyouts::winkey::Switch;
use glaze_bars::{preview::Previews, system};
use glaze_ui::{
    Align, DisplayList, Frame, Image, Interaction, Kind, Op, Rect, Rgba, Role, Surface, SurfaceId, TextRole,
    Ui, icons::Icon,
};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A press and release within this switches without a picture.
const DELAY: Duration = Duration::from_millis(90);
const TITLE: f32 = 36.0;
const INSET: f32 = 8.0;
const ICON: f32 = 18.0;
/// Of the monitor's room, at most.
const ROOM: (f32, f32) = (0.88, 0.84);

pub struct Switcher {
    windows: Vec<OpenWindow>,
    icons: Vec<Option<Arc<Image>>>,
    chosen: usize,
    tokens: Tokens,
    scale: f32,
    work: (i32, i32, i32, i32),
    due: Option<Instant>,
    popup: Option<Popup>,
}

struct Popup {
    surface: Surface,
    /// Click-through, over `surface`: the pictures' rounding masks.
    corners: Surface,
    pictures: Previews,
    cells: Vec<Cell>,
    size: (u32, u32),
    origin: (i32, i32),
    hover: Option<u32>,
    /// Where the pointer was when it opened: a pointer that only rests there chooses nothing.
    pointer: Option<(i32, i32)>,
}

/// What a key or the pointer led to.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Open,
    Closed,
}

/// The cells of windows of `aspects` (width / height) in rows, each centred, and the popup's
/// size: the pictures share the largest height at which all of them fit `room`.
fn layout(aspects: &[f32], room: (f32, f32), scale: f32) -> (Vec<Cell>, (u32, u32)) {
    let px = |v: f32| (v * scale).round();
    let (pad, gap, title, inset) = (px(14.0), px(6.0), px(TITLE), px(INSET));
    let at_height = |h: f32| {
        let mut rows: Vec<(f32, Vec<(f32, f32)>)> = vec![(0.0, Vec::new())];
        for &aspect in aspects {
            let thumb = (h * aspect.clamp(0.1, 10.0)).min(px(420.0)).round();
            let width = thumb.max(px(130.0)) + inset * 2.0;
            let row = rows.last_mut().unwrap();
            if !row.1.is_empty() && row.0 + gap + width + pad * 2.0 > room.0 {
                rows.push((width, vec![(width, thumb)]));
            } else {
                row.0 += width + if row.1.is_empty() { 0.0 } else { gap };
                row.1.push((width, thumb));
            }
        }
        rows
    };
    let row_height = |h: f32| title + h + inset;
    let mut h = px(196.0);
    let rows = loop {
        let rows = at_height(h);
        let height = rows.len() as f32 * (row_height(h) + gap) - gap + pad * 2.0;
        if height <= room.1 || h <= px(64.0) {
            break rows;
        }
        h = (h * 0.92).round();
    };
    let inner = rows.iter().map(|r| r.0).fold(0.0, f32::max);
    let mut cells = Vec::with_capacity(aspects.len());
    let mut y = pad;
    for (width, row) in &rows {
        // More windows than any size has room for: the least used ones stay out.
        if y > pad && y + row_height(h) + pad > room.1 {
            break;
        }
        let mut x = pad + ((inner - width) / 2.0).round();
        for &(cell, thumb) in row {
            let aspect = aspects[cells.len()].clamp(0.1, 10.0);
            let tall = (thumb / aspect).min(h).round();
            cells.push(Cell {
                rect: Rect::new(x, y, cell, row_height(h)),
                thumb: Rect::new(
                    x + ((cell - thumb) / 2.0).round(),
                    y + title + ((h - tall) / 2.0).round(),
                    thumb,
                    tall,
                ),
            });
            x += cell + gap;
        }
        y += row_height(h) + gap;
    }
    (cells, ((inner + pad * 2.0).ceil() as u32, (y - gap + pad).ceil() as u32))
}

/// The cell `key` leads to from `at`.
fn step(cells: &[Cell], at: usize, key: Switch) -> usize {
    let count = cells.len();
    let Some(from) = cells.get(at) else { return 0 };
    let middle = |c: &Cell| (c.rect.left + c.rect.right) / 2.0;
    let vertical = |down: bool| {
        let row = cells
            .iter()
            .map(|c| c.rect.top)
            .filter(|&top| if down { top > from.rect.top } else { top < from.rect.top })
            .reduce(if down { f32::min } else { f32::max });
        let near = |i: &usize| (middle(&cells[*i]) - middle(from)).abs();
        row.and_then(|top| {
            (0..count).filter(|&i| cells[i].rect.top == top).min_by(|a, b| near(a).total_cmp(&near(b)))
        })
        .unwrap_or(at)
    };
    match key {
        Switch::Next | Switch::Right => (at + 1) % count,
        Switch::Back | Switch::Left => (at + count - 1) % count,
        Switch::Up => vertical(false),
        Switch::Down => vertical(true),
        _ => at,
    }
}

/// Window `i`'s cell is hit `2i + 1`, its close button `2i + 2`, there only while the pointer
/// is over the cell.
fn view(s: &Switcher, cells: &[Cell], size: (u32, u32), hover: Option<u32>, ui: &mut Ui) -> DisplayList {
    let input = Interaction { hover, ..Default::default() };
    let mut f = Frame::new(&mut ui.text, &s.tokens.theme, s.scale, &input);
    let body = Rect::new(0.0, 0.0, size.0 as f32, size.1 as f32);
    let radius = f.px(s.tokens.radius);
    f.fill(body, radius, Rgba::HIT);
    f.surface_shaped(body, radius, glass(&s.tokens, s.scale, size).is_some());
    let c = s.tokens.theme.color;
    for (i, (cell, window)) in cells.iter().zip(&s.windows).enumerate() {
        let id = i as u32 * 2 + 1;
        let hovered = hover == Some(id) || hover == Some(id + 1);
        if i == s.chosen {
            f.fill(cell.rect, radius - f.px(6.0), c.label.with_alpha(0.16));
        }
        f.fill(cell.thumb, corner(&s.tokens, s.scale), c.surface.with_alpha(1.0));
        let (bar, _) = cell.rect.take_top(f.px(TITLE), 0.0);
        let mut text = Rect::new(bar.left + f.px(INSET), bar.top, bar.width() - f.px(INSET) * 2.0, bar.height());
        if hovered {
            let (close, rest) = text.take_right(f.px(24.0), f.px(4.0));
            text = rest;
            f.icon_button(id + 1, close, Icon::Close, 20.0, &format!("Close {}", window.title), false);
        }
        if let Some(icon) = &s.icons[i] {
            let glyph = f.px(ICON);
            let slot = Rect::new(text.left + f.px(2.0), (text.top + (text.height() - glyph) / 2.0).round(), glyph, glyph);
            f.push(Op::Image { rect: slot, image: icon.clone(), opacity: 1.0, source: None });
            text = Rect::new(slot.right + f.px(8.0), text.top, text.right - slot.right - f.px(8.0), text.height());
        }
        f.hit(id, cell.rect, Role::Button, &window.title, true, None);
        let ink = if i == s.chosen || hovered { c.label } else { c.secondary };
        f.text_in(text, &window.title, TextRole::Subheadline, ink, Align::Start);
    }
    glaze_ui::geom::continuous::surface(&mut f.list, body, s.tokens.glass_style.smoothing);
    f.list
}

impl Switcher {
    /// Starts on `windows` (the last used first, `front` the one in use, if any) with the key
    /// that asked for it; `None` with nothing to switch to.
    pub fn new(
        windows: Vec<OpenWindow>,
        front: Option<isize>,
        key: Switch,
        tokens: Tokens,
        scale: f32,
        work: (i32, i32, i32, i32),
    ) -> Option<Self> {
        let now = Instant::now();
        let count = windows.len();
        let in_front = usize::from(windows.first().is_some_and(|w| Some(w.hwnd) == front));
        let chosen = if key == Switch::Back { count.checked_sub(1)? } else { in_front.min(count.checked_sub(1)?) };
        let due = Some(if key == Switch::Stay { now } else { now + DELAY });
        Some(Self { icons: vec![None; count], windows, chosen, tokens, scale, work, due, popup: None })
    }

    pub fn windows(&self) -> &[OpenWindow] {
        &self.windows
    }

    pub fn icon_px(&self) -> u32 {
        (ICON * self.scale).round() as u32
    }

    /// The windows' icons, one for each, which may come after it opened.
    pub fn set_icons(&mut self, ui: &mut Ui, icons: Vec<Option<Arc<Image>>>) {
        self.icons = icons;
        let _ = self.present(ui);
    }

    /// Goes on with those of its windows that are still `there`.
    pub fn keep(&mut self, ui: &mut Ui, there: &[OpenWindow]) -> Outcome {
        let gone = |w: &OpenWindow| !there.iter().any(|t| t.hwnd == w.hwnd);
        while let Some(i) = self.windows.iter().position(gone) {
            self.remove(i);
            if !self.windows.iter().any(gone) {
                return self.go_on(ui);
            }
        }
        Outcome::Open
    }

    fn remove(&mut self, i: usize) -> OpenWindow {
        self.icons.remove(i);
        self.chosen -= usize::from(i < self.chosen);
        self.windows.remove(i)
    }

    /// Without a window that was in it.
    fn go_on(&mut self, ui: &mut Ui) -> Outcome {
        if self.windows.is_empty() {
            return Outcome::Closed;
        }
        self.chosen = self.chosen.min(self.windows.len() - 1);
        if let Some(popup) = &mut self.popup {
            popup.hover = None;
        }
        let _ = self.lay_out(ui);
        Outcome::Open
    }

    pub fn due(&self) -> Option<Instant> {
        self.due
    }

    pub fn tick(&mut self, ui: &mut Ui, now: Instant) -> Result<()> {
        if self.due.is_some_and(|due| due <= now) {
            self.due = None;
            let popup = Popup::new()?;
            self.popup = Some(popup);
            self.lay_out(ui)?;
            let popup = self.popup.as_ref().unwrap();
            popup.surface.show();
            // Shown after the popup, so stacked over it and its pictures.
            popup.corners.show();
        }
        Ok(())
    }

    /// Registers the windows' pictures and presents the popup around them.
    fn lay_out(&mut self, ui: &mut Ui) -> Result<()> {
        let Some(popup) = &mut self.popup else { return Ok(()) };
        let wanted: Vec<_> = self.windows.iter().map(|w| w.hwnd).collect();
        let sizes = popup.pictures.open(popup.surface.hwnd(), &wanted);
        let aspects: Vec<_> = wanted
            .iter()
            .map(|h| sizes.iter().find(|s| s.hwnd == *h).map_or(1.6, |s| s.width as f32 / s.height as f32))
            .collect();
        let room = (
            (self.work.2 - self.work.0) as f32 * ROOM.0,
            (self.work.3 - self.work.1) as f32 * ROOM.1,
        );
        let (cells, size) = layout(&aspects, room, self.scale);
        self.windows.truncate(cells.len());
        self.chosen = self.chosen.min(cells.len().saturating_sub(1));
        popup.origin = (
            (self.work.0 + self.work.2 - size.0 as i32) / 2,
            (self.work.1 + self.work.3 - size.1 as i32) / 2,
        );
        popup.size = size;
        popup.surface.set_glass_style(self.tokens.glass_style);
        popup.surface.set_glass(glass(&self.tokens, self.scale, size));
        popup.corners.present(ui, popup.origin, size, masks(&cells, &self.tokens, self.scale))?;
        let places: Vec<_> = wanted
            .iter()
            .zip(&cells)
            .map(|(h, c)| (*h, [c.thumb.left, c.thumb.top, c.thumb.width(), c.thumb.height()].map(f64::from)))
            .collect();
        popup.cells = cells;
        self.present(ui)?;
        if let Some(popup) = &self.popup {
            popup.pictures.place(&places, 1.0);
        }
        Ok(())
    }

    fn present(&mut self, ui: &mut Ui) -> Result<()> {
        let Some(popup) = &self.popup else { return Ok(()) };
        let list = view(self, &popup.cells, popup.size, popup.hover, ui);
        let popup = self.popup.as_mut().unwrap();
        popup.surface.present(ui, popup.origin, popup.size, list)?;
        Ok(())
    }

    pub fn key(&mut self, ui: &mut Ui, key: Switch) -> Outcome {
        match key {
            Switch::Take => self.take(),
            Switch::Cancel => return Outcome::Closed,
            Switch::End => return self.end(ui, self.chosen),
            Switch::Stay => {}
            _ => {
                // Without a picture yet, there are no rows to go up and down in.
                let count = self.windows.len();
                self.chosen = match &self.popup {
                    Some(popup) => step(&popup.cells, self.chosen, key),
                    None if matches!(key, Switch::Back | Switch::Left | Switch::Up) => (self.chosen + count - 1) % count,
                    None => (self.chosen + 1) % count,
                };
                let _ = self.present(ui);
            }
        }
        if key == Switch::Take { Outcome::Closed } else { Outcome::Open }
    }

    fn take(&self) {
        if let Some(window) = self.windows.get(self.chosen) {
            system::activate(system::hwnd(window.hwnd));
        }
    }

    /// Asks window `i` to close and goes on without it.
    fn end(&mut self, ui: &mut Ui, i: usize) -> Outcome {
        if i < self.windows.len() {
            system::close(system::hwnd(self.remove(i).hwnd));
        }
        self.go_on(ui)
    }

    pub fn owns(&self, id: SurfaceId) -> bool {
        self.popup.as_ref().is_some_and(|p| p.surface.id() == id)
    }

    pub fn event(&mut self, ui: &mut Ui, event: &glaze_ui::Event) -> Outcome {
        use glaze_ui::{Button, Event};
        let Some(popup) = &mut self.popup else { return Outcome::Open };
        let hit = |popup: &Popup, p: glaze_ui::Point| popup.surface.shown().hit_at(p).map(|h| h.id);
        match event {
            Event::Move(p) => {
                let from = *popup.pointer.get_or_insert(p.screen);
                if (p.screen.0 - from.0).abs() + (p.screen.1 - from.1).abs() < 4 {
                    return Outcome::Open;
                }
                let hover = hit(popup, p.at);
                if hover != popup.hover {
                    popup.hover = hover;
                    if let Some(id) = hover {
                        self.chosen = (id as usize - 1) / 2;
                    }
                    let _ = self.present(ui);
                }
            }
            Event::Leave if popup.hover.take().is_some() => {
                let _ = self.present(ui);
            }
            Event::Release(p, button @ (Button::Left | Button::Middle)) => {
                let Some(id) = hit(popup, p.at) else { return Outcome::Open };
                let i = (id as usize - 1) / 2;
                if id % 2 == 0 || *button == Button::Middle {
                    return self.end(ui, i);
                }
                self.chosen = i;
                self.take();
                return Outcome::Closed;
            }
            _ => {}
        }
        Outcome::Open
    }
}

impl Popup {
    fn new() -> Result<Self> {
        let kind = || Kind::Popup { activate: false };
        let surface = Surface::new(kind(), "Windows", Role::Toolbar)?;
        surface.set_no_activate(true);
        let corners = Surface::new(kind(), "Window switcher corners", Role::Group)?;
        corners.set_click_through(true);
        Ok(Self {
            surface,
            corners,
            pictures: Previews::default(),
            cells: Vec::new(),
            size: (1, 1),
            origin: (0, 0),
            hover: None,
            pointer: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_window_fits_and_rows_are_centred() {
        for (count, scale) in [(1, 1.0), (4, 1.0), (13, 1.5), (40, 1.0)] {
            let aspects: Vec<f32> = (0..count).map(|i| [1.78, 0.6, 1.3, 3.0][i % 4]).collect();
            let room = (1600.0 * scale, 860.0 * scale);
            let (cells, size) = layout(&aspects, room, scale);
            assert_eq!(cells.len(), count);
            assert!(size.0 as f32 <= room.0 && size.1 as f32 <= room.1, "{count}: {size:?}");
            for (cell, aspect) in cells.iter().zip(&aspects) {
                let (r, t) = (cell.rect, cell.thumb);
                assert!(r.left >= 0.0 && r.right <= size.0 as f32 && r.bottom <= size.1 as f32);
                assert!(t.left >= r.left && t.right <= r.right && t.bottom <= r.bottom);
                assert!((t.width() / t.height() / aspect - 1.0).abs() < 0.05, "a window keeps its shape");
            }
            let last = cells.last().unwrap().rect.top;
            let row: Vec<_> = cells.iter().filter(|c| c.rect.top == last).collect();
            let (left, right) = (row[0].rect.left, size.0 as f32 - row.last().unwrap().rect.right);
            assert!((left - right).abs() <= 1.0, "{left} {right}");
        }
    }

    #[test]
    fn a_window_that_closes_leaves_and_the_chosen_one_stays() {
        let mut ui = Ui::new().unwrap();
        let tokens = Tokens::resolve(&Default::default(), &Default::default(), &glaze_bars::accent::read());
        let window = |hwnd| OpenWindow { hwnd, title: String::new(), app: String::new(), icon: None };
        let mut open =
            Switcher::new([1, 2, 3].map(window).into(), Some(1), Switch::Next, tokens, 1.0, (0, 0, 1600, 900))
                .unwrap();
        open.key(&mut ui, Switch::Next);
        assert_eq!(open.windows[open.chosen].hwnd, 3);
        assert_eq!(open.keep(&mut ui, &[window(3), window(1), window(4)]), Outcome::Open);
        assert_eq!(open.windows.iter().map(|w| w.hwnd).collect::<Vec<_>>(), [1, 3]);
        assert_eq!((open.windows[open.chosen].hwnd, open.icons.len()), (3, 2));
        assert_eq!(open.keep(&mut ui, &[window(1)]), Outcome::Open);
        assert_eq!(open.windows[open.chosen].hwnd, 1);
        assert_eq!(open.keep(&mut ui, &[]), Outcome::Closed);
    }

    #[test]
    fn arrows_move_between_rows_and_tab_goes_round() {
        let (cells, _) = layout(&[1.78; 9], (1000.0, 860.0), 1.0);
        let row = cells.iter().filter(|c| c.rect.top == cells[0].rect.top).count();
        assert!(row > 1 && row < 9);
        assert_eq!(step(&cells, 8, Switch::Next), 0);
        assert_eq!(step(&cells, 0, Switch::Back), 8);
        assert_eq!(step(&cells, 0, Switch::Down), row);
        assert_eq!(step(&cells, row, Switch::Up), 0);
        assert_eq!(step(&cells, 0, Switch::Up), 0);
    }
}
