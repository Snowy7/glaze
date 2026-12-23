//! App bars without Explorer: which program reserved which band at a screen's edge, and what is
//! left of each screen for maximized windows. Only the arithmetic is here; `tray` talks to the
//! programs and to Windows.

/// Left, top, right, bottom in pixels.
pub type Rect = [i32; 4];

pub const LEFT: u32 = 0;
pub const TOP: u32 = 1;
pub const RIGHT: u32 = 2;
pub const BOTTOM: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bar {
    pub hwnd: u32,
    /// The message it wants to hear about changes with.
    pub callback: u32,
    /// Its band, once it has asked for one.
    band: Option<(u32, Rect)>,
}

#[derive(Debug, Default)]
pub struct AppBars {
    /// Oldest first: a bar keeps its place at the edge from those that came later.
    bars: Vec<Bar>,
    /// Bars that hide, by the screen edge they come out of.
    hiding: Vec<(u32, u32)>,
}

impl AppBars {
    /// Whether it is new.
    pub fn add(&mut self, hwnd: u32, callback: u32) -> bool {
        let new = !self.bars.iter().any(|b| b.hwnd == hwnd);
        if new {
            self.bars.push(Bar { hwnd, callback, band: None });
        }
        new
    }

    /// Whether it had reserved anything.
    pub fn remove(&mut self, hwnd: u32) -> bool {
        self.hiding.retain(|(_, h)| *h != hwnd);
        let had = self.bars.iter().any(|b| b.hwnd == hwnd && b.band.is_some());
        self.bars.retain(|b| b.hwnd != hwnd);
        had
    }

    /// Where a bar that asks for `rect` at `edge` can be: on `screen`, inside of what older bars
    /// have there. It keeps its thickness.
    pub fn fit(&self, hwnd: u32, edge: u32, rect: Rect, screen: Rect) -> Rect {
        let older = self.bars.iter().take_while(|b| b.hwnd != hwnd);
        let mut free = screen;
        for (at, band) in older.filter_map(|b| b.band) {
            // Bars at the top and bottom go from side to side, those at the sides between them.
            if at == edge || matches!(edge, LEFT | RIGHT) && matches!(at, TOP | BOTTOM) {
                cut(&mut free, at, band);
            }
        }
        let [l, t, r, b] = rect;
        let (l, t) = (l.max(free[0]), t.max(free[1]));
        let (r, b) = (r.min(free[2]), b.min(free[3]));
        match edge {
            LEFT => [free[0], t, free[0] + (rect[2] - rect[0]), b],
            TOP => [l, free[1], r, free[1] + (rect[3] - rect[1])],
            RIGHT => [free[2] - (rect[2] - rect[0]), t, free[2], b],
            _ => [l, free[3] - (rect[3] - rect[1]), r, free[3]],
        }
    }

    /// Reserves the band; `None` for a program that never registered.
    pub fn set(&mut self, hwnd: u32, edge: u32, rect: Rect, screen: Rect) -> Option<Rect> {
        let band = self.fit(hwnd, edge, rect, screen);
        self.bars.iter_mut().find(|b| b.hwnd == hwnd)?.band = Some((edge, band));
        Some(band)
    }

    /// What maximized windows may fill of a screen.
    pub fn work(&self, screen: Rect) -> Rect {
        let mut free = screen;
        for (edge, band) in self.bars.iter().filter_map(|b| b.band) {
            cut(&mut free, edge, band);
        }
        // Bars that leave nothing are not believed.
        if free[2] - free[0] < 100 || free[3] - free[1] < 100 { screen } else { free }
    }

    pub fn others(&self, hwnd: u32) -> impl Iterator<Item = Bar> {
        self.bars.iter().copied().filter(move |b| b.hwnd != hwnd)
    }

    pub fn hiding(&self, edge: u32) -> Option<u32> {
        self.hiding.iter().find(|(e, _)| *e == edge).map(|(_, h)| *h)
    }

    /// One bar can hide at an edge. Whether it is this one now, or gone.
    pub fn set_hiding(&mut self, hwnd: u32, edge: u32, on: bool) -> bool {
        match self.hiding(edge) {
            Some(there) if there != hwnd => false,
            Some(_) if on => true,
            _ if on => {
                self.hiding.push((edge, hwnd));
                true
            }
            _ => {
                self.hiding.retain(|at| *at != (edge, hwnd));
                true
            }
        }
    }
}

/// Takes a band away from `free`, if it lies there.
fn cut(free: &mut Rect, edge: u32, band: Rect) {
    let [l, t, r, b] = band;
    if l.max(free[0]) >= r.min(free[2]) || t.max(free[1]) >= b.min(free[3]) {
        return;
    }
    match edge {
        LEFT => free[0] = r,
        TOP => free[1] = b,
        RIGHT => free[2] = l,
        _ => free[3] = t,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = [0, 0, 1920, 1080];
    const SECOND: Rect = [1920, 0, 3840, 1080];

    #[test]
    fn bars_share_an_edge_in_the_order_they_came() {
        let mut bars = AppBars::default();
        assert!(bars.add(1, 0x500) && bars.add(2, 0x501) && !bars.add(1, 0x500));
        assert_eq!(bars.set(1, TOP, [0, 0, 1920, 32], SCREEN), Some([0, 0, 1920, 32]));
        assert_eq!(bars.set(2, TOP, [0, 0, 1920, 40], SCREEN), Some([0, 32, 1920, 72]));
        // The first one asking again stays where it is.
        assert_eq!(bars.fit(1, TOP, [0, 0, 1920, 32], SCREEN), [0, 0, 1920, 32]);
        assert_eq!(bars.work(SCREEN), [0, 72, 1920, 1080]);
        assert_eq!(bars.work(SECOND), SECOND, "the other screen is its own");
        assert!(bars.remove(1) && !bars.remove(1));
        assert_eq!(bars.others(0).map(|b| b.callback).collect::<Vec<_>>(), [0x501]);
        assert_eq!(bars.set(3, TOP, [0, 0, 1920, 32], SCREEN), None, "never registered");
    }

    #[test]
    fn a_bar_at_the_side_stands_between_top_and_bottom() {
        let mut bars = AppBars::default();
        for (hwnd, edge, rect) in [(1, BOTTOM, [0, 1000, 1920, 1080]), (2, TOP, [0, 0, 1920, 30]), (3, LEFT, [0, 0, 60, 1080])] {
            bars.add(hwnd, 0);
            bars.set(hwnd, edge, rect, SCREEN);
        }
        assert_eq!(bars.fit(3, LEFT, [0, 0, 60, 1080], SCREEN), [0, 30, 60, 1000]);
        assert_eq!(bars.fit(3, RIGHT, [1860, 0, 1920, 1080], SCREEN), [1860, 30, 1920, 1000]);
        assert_eq!(bars.work(SCREEN), [60, 30, 1920, 1000]);
        // A band as large as the screen would leave no room for windows.
        bars.set(2, TOP, SCREEN, SCREEN);
        assert_eq!(bars.work(SCREEN), SCREEN);
    }

    #[test]
    fn one_bar_hides_at_an_edge() {
        let mut bars = AppBars::default();
        assert!(bars.set_hiding(1, BOTTOM, true) && !bars.set_hiding(2, BOTTOM, true));
        assert_eq!((bars.hiding(BOTTOM), bars.hiding(TOP)), (Some(1), None));
        assert!(!bars.set_hiding(2, BOTTOM, false) && bars.set_hiding(1, BOTTOM, false));
        assert_eq!(bars.hiding(BOTTOM), None);
    }
}
