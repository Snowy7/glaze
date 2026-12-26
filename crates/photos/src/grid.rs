//! The grid: every picture in its own shape, in rows of an even width under their months, and the
//! rail beside it that shows how many pictures each month has.
use crate::{
    app::Photos,
    library::{Library, Photo, video},
    shapes,
    thumbs::Small,
};
use glaze_app::{
    glaze_ui::{
        Image, Role, TextRole,
        el::{self, Align, El, Handled, Justify, KeyCode, Transition, Tx, col, row, text, token},
        icons::Icon,
    },
    parts, when,
};
use std::{collections::BTreeSet, ops::Range, sync::Arc, time::SystemTime};

/// The line over a month or a day.
const HEADING: f32 = 46.0;
pub const PAD: f32 = 16.0;
pub const GAP: f32 = 4.0;
const ROUND: f32 = 4.0;
/// Heights of a row to aim for.
pub const SIZES: [f32; 3] = [116.0, 164.0, 232.0];

/// One line of the grid.
#[derive(Debug, Clone, PartialEq)]
pub enum Line {
    /// A month or a day, and how many pictures it has.
    Heading(String, usize),
    /// These pictures, this tall.
    Tiles(Range<usize>, f32),
}
impl Line {
    pub fn key(&self) -> String {
        match self {
            Self::Heading(name, _) => format!("month/{name}"),
            Self::Tiles(range, _) => format!("row/{}", range.start),
        }
    }
    pub fn height(&self) -> f32 {
        match self {
            Self::Heading(..) => HEADING,
            Self::Tiles(_, height) => height.round() + GAP,
        }
    }
}

/// Where groups of the same `name` begin and end, in pictures sorted by time.
fn groups(photos: &[Photo], name: impl Fn(SystemTime) -> String) -> Vec<(String, Range<usize>)> {
    let mut groups = Vec::new();
    let mut start = 0;
    while start < photos.len() {
        let this = name(photos[start].changed);
        let end = start + photos[start..].partition_point(|photo| name(photo.changed) == this);
        groups.push((this, start..end));
        start = end;
    }
    groups
}

/// Rows of pictures of these `shapes`, about `height` tall in `room`, under their months. `month`
/// names the one a time is in.
pub fn lines(photos: &[Photo], shapes: &[f32], room: f32, height: f32, month: impl Fn(SystemTime) -> String) -> Vec<Line> {
    let mut lines = Vec::new();
    for (name, range) in groups(photos, month) {
        lines.push(Line::Heading(name, range.len()));
        for (row, height) in shapes::rows(&shapes[range.clone()], room, height, GAP) {
            lines.push(Line::Tiles(range.start + row.start..range.start + row.end, height));
        }
    }
    lines
}

/// Left and right of each picture in a row, on whole pixels, so that all rows end alike.
fn places(shapes: &[f32], height: f32) -> Vec<(f32, f32)> {
    let mut x = 0.0;
    let place = |shape: &f32| {
        let left = x;
        x += shape * height + GAP;
        (left.round(), (x - GAP).round())
    };
    shapes.iter().map(place).collect()
}

/// A month with pictures, for the rail.
#[derive(Debug, Clone, PartialEq)]
pub struct Month {
    name: String,
    year: u16,
    first: usize,
    count: usize,
}
impl Month {
    pub fn name(&self) -> &str {
        &self.name
    }
    /// Its newest picture.
    pub fn first(&self) -> usize {
        self.first
    }
}
pub fn months(photos: &[Photo]) -> Vec<Month> {
    groups(photos, |at| when::month(&when::local(at)))
        .into_iter()
        .map(|(name, range)| Month {
            name,
            year: when::local(photos[range.start].changed).wYear,
            first: range.start,
            count: range.len(),
        })
        .collect()
}

impl Library {
    /// The line at the top of the view, and the first picture in or under it.
    pub fn in_sight(&self) -> Option<(&Line, usize)> {
        let below = self.lines.get(self.rows.top()..)?;
        let first = below.iter().find_map(|line| match line {
            Line::Tiles(range, _) => Some(range.start),
            Line::Heading(..) => None,
        });
        Some((below.first()?, first?))
    }
    pub fn line_of(&self, picture: usize) -> Option<usize> {
        self.lines.iter().position(|line| matches!(line, Line::Tiles(range, _) if range.contains(&picture)))
    }
    /// Makes sure picture `index` can be seen, with the arrow keys on it.
    pub fn reveal(&mut self, index: usize) {
        self.cursor = index;
        if let Some(line) = self.line_of(index) {
            self.rows.show(self.lines[line].key());
        }
    }
    /// Goes to the month that begins with picture `first`.
    fn go_to(&mut self, first: usize) {
        self.cursor = first;
        if let Some(line) = self.line_of(first) {
            // Its heading comes along.
            self.rows.reveal(self.lines[line.saturating_sub(1)].key());
        }
    }
    /// The picture in a row whose middle is nearest to `x`.
    fn nearest(&self, line: usize, x: f32) -> Option<usize> {
        let Line::Tiles(range, height) = self.lines.get(line)? else { return None };
        let places = places(&self.aspects[range.clone()], *height);
        let far = |(left, right): (f32, f32)| ((left + right) / 2.0 - x).abs();
        range.clone().zip(places).min_by(|a, b| far(a.1).total_cmp(&far(b.1))).map(|(index, _)| index)
    }
    fn middle(&self, line: usize, picture: usize) -> f32 {
        let Line::Tiles(range, height) = &self.lines[line] else { return 0.0 };
        let (left, right) = places(&self.aspects[range.clone()], *height)[picture - range.start];
        (left + right) / 2.0
    }
    /// The picture above or below in the grid, which months interrupt.
    pub fn vertical(&self, down: bool) -> usize {
        let Some(line) = self.line_of(self.cursor) else { return 0 };
        let x = self.middle(line, self.cursor);
        let next = if down {
            (line + 1..self.lines.len()).find_map(|line| self.nearest(line, x))
        } else {
            (0..line).rev().find_map(|line| self.nearest(line, x))
        };
        next.unwrap_or(self.cursor)
    }
    /// The picture that lies that far from the middle of picture `from`.
    fn away(&self, from: usize, dx: f32, dy: f32) -> usize {
        let Some(mut line) = self.line_of(from) else { return from };
        let x = self.middle(line, from) + dx;
        let mut y = self.lines[line].height() / 2.0 + dy;
        while y < 0.0 && line > 0 {
            line -= 1;
            y += self.lines[line].height();
        }
        while y > self.lines[line].height() && line + 1 < self.lines.len() {
            y -= self.lines[line].height();
            line += 1;
        }
        // A heading counts to the row under it.
        self.nearest(line, x).or_else(|| self.nearest(line + 1, x)).unwrap_or(from)
    }
}

pub fn view(m: &Photos) -> El<Photos> {
    let library = &m.library;
    let grid = el::variable_list("grid", &library.rows, |i| match &library.lines[i] {
        Line::Heading(name, count) => row()
            .h(HEADING)
            .pad_x(PAD)
            .gap(8.0)
            .align(Align::End)
            .child(
                text(name.clone())
                    .font(TextRole::Headline)
                    .role(Role::Heading)
                    .label(name.clone()),
            )
            .child(text(parts::count(*count)).font(TextRole::Footnote).color(token::TERTIARY).grow(1.0))
            .pad_y(8.0),
        Line::Tiles(range, height) => {
            let places = places(&library.aspects[range.clone()], *height);
            row()
                .h(height.round() + GAP)
                .gap(GAP)
                .child(el::el().w(PAD - GAP))
                .children(range.clone().zip(places).map(|(index, (left, right))| tile(m, index, right - left, height.round())))
        }
    })
    .w(0.0)
    .grow(1.0)
    .h_full()
    .on_key(keys);
    row().w_full().h_full().child(grid).children(rail(library, m.window.size().1))
}

/// Where the pictures will be, while they are looked up. Most folders are read before anyone
/// sees this: it only shows after a moment.
pub fn waiting(library: &Library, room: f32) -> El<Photos> {
    if !library.slow {
        return el::el().key(format!("wait/{}", library.scan)).on_timeout(
            std::time::Duration::from_millis(180),
            |m: &mut Photos| m.library.slow = true,
        );
    }
    let shapes = [1.5, 0.75, 1.5, 1.33, 1.78, 0.67, 1.5].repeat(6);
    let rows = shapes::rows(&shapes, room, SIZES[library.size], GAP).into_iter().take(3).enumerate();
    col()
        .key("waiting")
        .w_full()
        .h_full()
        .clip()
        .pad_x(PAD)
        .gap(GAP)
        .label("Looking for pictures")
        .transition(Transition::fade())
        .child(el::el().h(HEADING - GAP))
        .children(rows.map(|(n, (range, height))| {
            let tiles = places(&shapes[range], height).into_iter();
            row().gap(GAP).opacity(1.0 - n as f32 * 0.3).children(
                tiles.map(|(left, right)| el::el().w(right - left).h(height).radius(ROUND).fill(token::FILL)),
            )
        }))
}

fn tile_key(photo: &Photo) -> String {
    format!("photo/{}", photo.path.display())
}

fn tile(m: &Photos, index: usize, w: f32, h: f32) -> El<Photos> {
    let photo = &m.library.photos[index];
    let path = photo.path.clone();
    let selected = m.library.selected.contains(&index);
    let small = m.thumbs.get(&photo.path, in_steps(w, h, m.window.scale()));
    let mut tile = el::el()
        .key(tile_key(photo))
        .w(w)
        .h(h)
        .radius(ROUND)
        .fill(token::FILL)
        .role(Role::Button)
        .label(photo.name())
        .selected(selected)
        .on_press_with(move |m: &mut Photos, tx| {
            if std::mem::take(&mut m.library.dragging) {
                return;
            }
            let l = &mut m.library;
            if tx.modifiers().shift {
                l.selected.extend(l.cursor.min(index)..=l.cursor.max(index));
            } else if tx.modifiers().ctrl || l.selects() {
                if !l.selected.insert(index) {
                    l.selected.remove(&index);
                }
                l.cursor = index;
            } else {
                m.open_at(index);
            }
        })
        .on_pointer(move |m: &mut Photos, e, _| {
            use el::PointerPhase::*;
            if e.button != glaze_app::glaze_ui::Button::Left {
                return false;
            }
            let l = &mut m.library;
            let travel = e.travel();
            match e.phase {
                Down => {
                    l.dragging = false;
                    false
                }
                Move if travel.x.hypot(travel.y) > 6. && e.mods.shift && !l.photos.is_empty() => {
                    l.dragging = true;
                    let end = l.away(index.min(l.photos.len() - 1), travel.x, travel.y);
                    let next: BTreeSet<_> = (index.min(end)..=index.max(end)).collect();
                    if l.selected == next {
                        return false;
                    }
                    l.selected = next;
                    true
                }
                Move if !l.dragging && travel.x.hypot(travel.y) > 6. => {
                    l.dragging = true;
                    let Some(p) = l.photos.get(index) else {
                        return false;
                    };
                    let paths = if l.selected.contains(&index) {
                        l.chosen().into_iter().map(|p| p.path).collect()
                    } else {
                        vec![p.path.clone()]
                    };
                    let thumbnail = match m.thumbs.get(&p.path, in_steps(w, h, m.window.scale())) {
                        Small::Ready(i) => Some(i),
                        _ => None,
                    };
                    m.window.modal(move |_| {
                        let _ = glaze_app::drag::pictures(&paths, thumbnail.as_deref());
                    });
                    true
                }
                _ => false,
            }
        })
        .on_context_menu(move |m: &mut Photos, x, y| m.menu = Some((path.clone(), (x, y))));
    tile = match small {
        Small::Waiting => tile,
        Small::Ready(image) => tile.child(filled(image, w, h, ROUND).key("small").transition(Transition::fade())),
        Small::Nothing => tile
            .align(Align::Center)
            .justify(Justify::Center)
            .child(el::icon(Icon::Photo).size(24.0).color(token::TERTIARY)),
    };
    if video(&photo.path) {
        tile = tile.child(badge(Icon::Play).absolute(8., 8.).color(token::LABEL));
    }
    if let Some(group) = m.library.bursts.get(&photo.path) {
        tile = tile.child(
            row()
                .absolute(8., 8.)
                .pad_x(7.)
                .pad_y(3.)
                .radius(6.)
                .fill(token::SURFACE)
                .color(token::LABEL)
                .cascade_ink()
                .child(text(format!("{} shots", group.len())).font(TextRole::Footnote)),
        );
    }
    if selected || m.library.favorites.contains(&photo.path) {
        let mark = if selected { Icon::Check } else { Icon::Heart };
        tile = tile.child(badge(mark).absolute(w - 32., 8.).color(token::ACCENT));
    }
    if selected {
        // Over the picture, which covers the tile's own edge.
        tile = tile.child(el::el().key("chosen").absolute(0., 0.).w(w).h(h).radius(ROUND).border(3., token::ACCENT));
    }
    tile
}

/// A picture over all of a box. One that was made for another shape is cut, not stretched, until
/// the right one is there.
pub fn filled(image: Arc<Image>, w: f32, h: f32, radius: f32) -> El<Photos> {
    let (iw, ih) = (image.width as f32, image.height as f32);
    let k = (w / iw).max(h / ih);
    let (over_x, over_y) = (iw * k - w, ih * k - h);
    if over_x < w * 0.03 && over_y < h * 0.03 {
        return el::image(image).absolute(0.0, 0.0).w(w).h(h).radius(radius);
    }
    let whole = el::image(image).absolute(-over_x / 2.0, -over_y / 2.0).w(iw * k).h(ih * k);
    el::el().absolute(0.0, 0.0).w(w).h(h).radius(radius).clip().child(whole)
}

fn badge(glyph: Icon) -> El<Photos> {
    el::icon(glyph).size(24.).pad(4.).radius(12.).fill(token::SURFACE)
}

/// The device pixels to make a small picture in: a few heights only, so that rows of slightly
/// different ones share a picture.
fn in_steps(w: f32, h: f32, scale: f32) -> (u32, u32) {
    const STEP: f32 = 32.0;
    let height = (h * scale / STEP).ceil().max(1.0) * STEP;
    ((height * w / h).round().max(1.0) as u32, height as u32)
}

/// Puts the focus on the picture the arrows are on.
pub fn first(m: &mut Photos, tx: &mut Tx) -> Handled {
    let at = m.library.cursor;
    let Some(photo) = m.library.photos.get(at) else {
        return Handled::No;
    };
    tx.focus(tile_key(photo));
    m.library.reveal(at);
    Handled::Yes
}

fn keys(m: &mut Photos, key: KeyCode, tx: &mut Tx) -> Handled {
    let library = &m.library;
    let last = library.photos.len().saturating_sub(1);
    let to = match key {
        KeyCode::LEFT => library.cursor.saturating_sub(1),
        KeyCode::RIGHT => (library.cursor + 1).min(last),
        KeyCode::UP => library.vertical(false),
        KeyCode::DOWN => library.vertical(true),
        KeyCode::HOME => 0,
        KeyCode::END => last,
        _ => return Handled::No,
    };
    let Some(photo) = library.photos.get(to) else {
        return Handled::No;
    };
    tx.focus(tile_key(photo));
    m.library.reveal(to);
    Handled::Yes
}

// ---- The rail -----------------------------------------------------------------------------------

/// The room beside the pictures the rail takes, when there is one.
pub const RAIL: f32 = 46.0;
/// Room for a year's number.
const YEAR: f32 = 18.0;
/// The least and the most a month's stroke gets, up and down.
const TICK: Range<f32> = 7.0..14.0;
/// What of the window's height is not the rail's.
const AROUND: f32 = 130.0;

#[derive(Debug, Clone, PartialEq)]
enum Slot {
    Year(u16),
    /// Months in a row, one when there is room for that.
    Months(Range<usize>),
}

/// What the rail shows from top to bottom in `room`, and how tall a stroke's place is. Many years
/// share strokes between months, and only every so many of them are named.
fn slots(months: &[Month], room: f32) -> (Vec<Slot>, f32) {
    let years: Vec<&[Month]> = months.chunk_by(|a, b| a.year == b.year).collect();
    let named = (years.len() as f32 * YEAR * 2.0 / room).ceil().max(1.0) as usize;
    let mut together = 1;
    loop {
        let (mut slots, mut at) = (Vec::new(), 0);
        for (i, year) in years.iter().enumerate() {
            if i % named == 0 {
                slots.push(Slot::Year(year[0].year));
            }
            let strokes = (0..year.len()).step_by(together);
            slots.extend(strokes.map(|n| Slot::Months(at + n..at + (n + together).min(year.len()))));
            at += year.len();
        }
        let labels = slots.iter().filter(|slot| matches!(slot, Slot::Year(_))).count();
        let tick = (room - labels as f32 * YEAR) / (slots.len() - labels).max(1) as f32;
        if tick >= TICK.start || together >= 12 {
            return (slots, tick.min(TICK.end));
        }
        together += 1;
    }
}

/// How many pictures each month has, newest on top; pressed or dragged over it goes there.
fn rail(library: &Library, height: f32) -> Option<El<Photos>> {
    let months = &library.months;
    if months.len() < 2 {
        return None;
    }
    let (slots, tick) = slots(months, height - AROUND);
    let most = months.iter().map(|month| month.count).max().unwrap_or(1) as f32;
    // Where the strokes are, for dragging: how far down each ends, and the picture it begins with.
    let mut ends = Vec::new();
    let mut down = 0.0;
    let mut rail = col().w(RAIL).align(Align::Stretch).label("Months");
    for slot in slots {
        let (height, line) = match &slot {
            Slot::Year(year) => (
                YEAR,
                row()
                    .justify(Justify::End)
                    .align(Align::Center)
                    .child(text(year.to_string()).font(TextRole::Caption).color(token::TERTIARY)),
            ),
            Slot::Months(range) => {
                let these = &months[range.clone()];
                let count: usize = these.iter().map(|month| month.count).sum();
                let here = range.contains(&library.month);
                let first = these[0].first;
                // A month with a tenth of the pictures should still look like more than nothing.
                let long = 4.0 + 16.0 * (count as f32 / these.len() as f32 / most).sqrt();
                let name = match these {
                    [month] => month.name.clone(),
                    _ => format!("{} to {}", these[these.len() - 1].name, these[0].name),
                };
                let stroke = el::el().w(long).h(if here { 3.0 } else { 2.0 }).radius(1.5);
                let stroke = stroke.fill(if here { token::ACCENT } else { token::TERTIARY });
                ends.push((down + tick, first));
                (
                    tick,
                    row()
                        .key(format!("rail/{first}"))
                        .justify(Justify::End)
                        .align(Align::Center)
                        .role(Role::Button)
                        .label(name.clone())
                        .tooltip(format!("{name}, {}", parts::counted(count, "picture", "pictures")))
                        .radius(4.0)
                        .skip_tab()
                        .on_press(move |m: &mut Photos| m.library.go_to(first))
                        .child(stroke),
                )
            }
        };
        down += height;
        rail = rail.child(line.h(height).pad_x(10.0));
    }
    let whole = down;
    let rail = rail.on_drag(move |m: &mut Photos, _, y| {
        let at = ends.iter().find(|(end, _)| y * whole < *end).or(ends.last());
        if let Some((_, first)) = at.filter(|(_, first)| *first < m.library.photos.len()) {
            m.library.go_to(*first);
        }
    });
    Some(col().h_full().pad_y(10.0).child(rail))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn photo(day: u64) -> Photo {
        Photo {
            path: format!("{day}.jpg").into(),
            changed: SystemTime::UNIX_EPOCH + Duration::from_secs(day * 86_400),
            bytes: 1,
        }
    }

    #[test]
    fn months_start_a_new_row_and_every_picture_is_shown_once() {
        // Seven pictures in one "month", three in the next, all as wide as tall.
        let photos: Vec<Photo> = (0..10).rev().map(photo).collect();
        let month = |at: SystemTime| {
            let day = at.duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs() / 86_400;
            if day >= 3 { "new" } else { "old" }.to_owned()
        };
        let aspects = vec![1.0; 10];
        let lines = lines(&photos, &aspects, 4.0 * 100.0 + 3.0 * GAP, 100.0, month);
        assert_eq!(
            lines,
            [
                Line::Heading("new".into(), 7),
                Line::Tiles(0..4, 100.0),
                Line::Tiles(4..7, 100.0),
                Line::Heading("old".into(), 3),
                Line::Tiles(7..10, 100.0),
            ]
        );
        let mut library = Library::new();
        (library.photos, library.aspects, library.lines, library.cursor) = (photos, aspects, lines, 3);
        // Down from the fourth lands on the short row's end, then on the next month.
        library.cursor = library.vertical(true);
        assert_eq!(library.cursor, 6);
        library.cursor = library.vertical(true);
        assert_eq!(library.cursor, 9);
        assert_eq!(library.vertical(true), 9);
        assert_eq!(library.vertical(false), 6);
        // Dragging over them: a row down and one to the right, over the heading, and off the grid.
        assert_eq!(library.away(0, 104.0, 104.0), 5);
        assert_eq!(library.away(4, 0.0, 70.0), 7);
        assert_eq!(library.away(0, -500.0, 900.0), 7);
    }

    #[test]
    fn pictures_in_a_row_stand_on_whole_pixels_and_end_with_it() {
        let shapes = [1.5, 0.667, 1.777, 1.333];
        let (row, height) = shapes::rows(&shapes, 700.0, 140.0, GAP).remove(0);
        let places = places(&shapes[row], height);
        assert_eq!(places.last().unwrap().1, 700.0);
        for pair in places.windows(2) {
            assert_eq!(pair[1].0 - pair[0].1, GAP);
        }
    }

    #[test]
    fn a_rail_of_many_years_still_fits() {
        let month = |n: usize| Month { name: String::new(), year: 2026 - (n / 12) as u16, first: n, count: 1 };
        let height = |slots: &[Slot], tick: f32| {
            slots.iter().map(|slot| if matches!(slot, Slot::Year(_)) { YEAR } else { tick }).sum::<f32>()
        };
        let few: Vec<Month> = (0..14).map(month).collect();
        let (slots_of_few, tick) = slots(&few, 600.0);
        assert_eq!(slots_of_few.len(), 14 + 2);
        assert_eq!(tick, TICK.end, "strokes stay together at the top");
        for years in [4, 12, 40] {
            let many: Vec<Month> = (0..years * 12).map(month).collect();
            let (slots, tick) = slots(&many, 600.0);
            assert!(height(&slots, tick) <= 600.5, "{years} years take {}", height(&slots, tick));
            assert!(tick >= TICK.start, "{years} years leave {tick}");
            let shown: usize = slots.iter().map(|slot| if let Slot::Months(range) = slot { range.len() } else { 0 }).sum();
            assert_eq!(shown, many.len());
        }
    }
}
