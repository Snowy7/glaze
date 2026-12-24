//! Notes: Markdown drawn as what it means (headings, bullets, tasks, quotes, rules, **bold**,
//! *italic*, `code`, ~~strike~~), scrolling when long. A click writes in the same place and the
//! same letters ([`crate::widgets::writing`]), with the caret where it was; a box ticks its task.
use super::{Ctx, FIELD, NOTE_TASK};
use crate::widgets::markdown::{self, Emphasis};
use crate::widgets::model::Place;
use crate::widgets::writing::{self, Look};
use glaze_ui::icons::Icon;
use glaze_ui::{Align, Op, Rect, Role, TextStyle};
use glaze_writing::{Inks, Wear, foreign};

/// How much larger the first three headings are, and a line than its letters.
const HEADINGS: [f32; 3] = [1.35, 1.15, 1.0];
const LINE: f32 = 1.45;
/// Under each paragraph, of the text's size.
const GAP: f32 = 0.2;

/// A laid-out block: its source line, top and height, and what it is.
struct Block {
    line: usize,
    top: f32,
    height: f32,
    task: Option<bool>,
    quote: bool,
    rule: bool,
    bullet: bool,
    /// Read from the right: its mark is on that side.
    rtl: bool,
}
/// A word, or a part of one that is too long for a line.
struct Run {
    x: f32,
    y: f32,
    width: f32,
    /// The space after it, part of `width`.
    space: f32,
    text: String,
    style: TextStyle,
    emphasis: Emphasis,
    muted: bool,
    /// Of a done task.
    struck: bool,
    /// Where it is in the note's source, in bytes.
    at: usize,
    /// Which way it reads, unless it is only signs and numbers.
    rtl: Option<bool>,
}

fn reads(text: &str) -> Option<bool> {
    text.chars().find(|c| c.is_alphabetic()).map(foreign)
}

/// Puts a line's words, laid one after another from the left, in the order they are read. The
/// line is between `left` and `right`; `rtl` is which way its paragraph reads.
fn order(line: &mut [Run], left: f32, right: f32, rtl: bool) {
    if !rtl && line.iter().all(|r| r.rtl != Some(true)) {
        return;
    }
    // Signs and numbers go with the words on both of their sides, else with the paragraph.
    let mut way: Vec<bool> = Vec::with_capacity(line.len());
    for i in 0..line.len() {
        way.push(line[i].rtl.unwrap_or_else(|| {
            let before = line[..i].iter().rev().find_map(|r| r.rtl).unwrap_or(rtl);
            let after = line[i..].iter().find_map(|r| r.rtl).unwrap_or(rtl);
            if before == after { before } else { rtl }
        }));
    }
    let mut from = 0;
    let mut x = if rtl { right } else { left };
    while from < line.len() {
        let to = from + way[from..].iter().take_while(|w| **w == way[from]).count();
        let width: f32 = line[from..to].iter().map(|r| r.width).sum();
        let start = if rtl { x - width } else { x };
        // The space after the last word of a stretch that reads against its line goes beyond it.
        let last = line[to - 1].space;
        if way[from] {
            let mut at = start + width - if rtl { 0.0 } else { last };
            for run in &mut line[from..to] {
                at -= run.width - run.space;
                run.x = at;
                at -= run.space;
            }
        } else {
            let mut at = start + if rtl { last } else { 0.0 };
            for run in &mut line[from..to] {
                run.x = at;
                at += run.width;
            }
        }
        x = if rtl { start } else { start + width };
        from = to;
    }
}

pub fn draw(c: &mut Ctx, r: Rect) {
    let color = c.color();
    let s = c.s();
    let base = (c.rect.width().min(c.rect.height()) / s * 0.034).clamp(11.5, 15.0)
        * c.m.num("fontScale", 1.0) as f32;
    if let (Some(field), Some(sheet)) = (&c.m.field, &c.m.writing) {
        field.set_rect(r);
        let line = |larger: f32| (base * larger * LINE * s).round() * 0.75;
        sheet.wear(Look {
            wear: Wear {
                family: "Segoe UI Variable Text".into(),
                size: (base * s).round() * 0.75,
                headings: HEADINGS,
                inks: Inks::of(c.f.theme, color.surface.with_alpha(1.0)),
            },
            lines: [line(1.0), line(HEADINGS[0]), line(HEADINGS[1]), line(HEADINGS[2])],
            gap: (base * GAP * s).round() * 0.75,
        });
        if field.text().is_ok_and(|text| text.is_empty()) {
            let style = c.display(base, 400);
            let line = Rect::new(r.left, r.top, r.width(), (base * LINE * s).round());
            c.styled(line, "Write something", &style, color.tertiary, Align::Start, Align::Center);
        }
        c.f.push(Op::TextField { rect: r, field: field.clone(), revision: field.revision() });
        let (at, _, height) = field.scrolled();
        c.thumb(r, at, height);
        return c.hit(FIELD, r, Role::MultilineTextInput, "Note");
    }
    c.hit(FIELD, r, Role::Button, "Edit note");
    if c.m.note.trim().is_empty() {
        return c.empty(r, Some(Icon::Edit), "Click to write", Some("# a heading, - [ ] a task"));
    }
    let width = r.width();
    // Lay out every block first, so the scroll view knows the content's height.
    let mut runs: Vec<Run> = Vec::new();
    let mut blocks = Vec::new();
    // Where a click finds an empty line.
    let mut bare: Vec<(f32, usize)> = Vec::new();
    let mut y = 0.0;
    let note: &str = &c.m.note;
    let offset = |part: &str| part.as_ptr() as usize - note.as_ptr() as usize;
    let gap = (base * GAP * s).round();
    let line_h = (base * LINE * s).round();
    for (index, raw) in note.split('\n').enumerate() {
        let line = raw.trim_end();
        let top = y;
        let rule = line.len() >= 3 && (line.chars().all(|ch| ch == '-') || line.chars().all(|ch| ch == '*'));
        if rule {
            blocks.push(Block { line: index, top, height: line_h, task: None, quote: false, rule: true, bullet: false, rtl: false });
        }
        if line.is_empty() || rule {
            bare.push((top, offset(raw) + line.len()));
            y += line_h + gap;
            continue;
        }
        let heading = writing::heading(line);
        let task = markdown::task_box(line);
        let bullet = task.is_none() && (line.trim_start().starts_with("- ") || line.trim_start().starts_with("* "));
        let quote = line.starts_with('>');
        let value = if heading > 0 {
            &line[heading + 1..]
        } else if let Some(at) = task {
            line[at + 2..].trim_start()
        } else if bullet {
            line.trim_start()[2..].trim_start()
        } else if quote {
            line[1..].trim_start()
        } else {
            line
        };
        let checked = task.map(|at| line.as_bytes()[at] != b' ');
        let size = if heading > 0 { base * HEADINGS[heading - 1] } else { base };
        let inset = if task.is_some() || bullet {
            (base * 1.6 * s).round()
        } else if quote {
            (base * 0.9 * s).round()
        } else {
            0.0
        };
        let height = (size * LINE * s).round();
        let rtl = reads(value).unwrap_or(false);
        // The mark's room is on the side the text begins.
        let (left, right) = if rtl { (0.0, width - inset) } else { (inset, width) };
        let mut x = left;
        let mut first = runs.len();
        for span in markdown::inline(value) {
            let mut style = c.display(size, if heading > 0 || span.emphasis == Emphasis::Bold { 650 } else { 400 });
            if heading == 3 {
                style.tracking = 0.06 * size * s;
            }
            if span.emphasis == Emphasis::Code {
                style.family = "Cascadia Mono".into();
                style.size = (style.size * 0.9).round();
            }
            let muted = heading == 3 || checked == Some(true);
            for word in span.text.split_inclusive(char::is_whitespace) {
                let whole = c.f.text.measure(word, &style).0;
                let parts: Vec<&str> = if whole > right - left {
                    word.split_inclusive(|_: char| true).collect()
                } else {
                    vec![word]
                };
                for part in parts {
                    let text = if heading == 3 { part.to_uppercase() } else { part.to_owned() };
                    let part_width = c.f.text.measure(&text, &style).0;
                    let ink = c.f.text.measure(text.trim_end(), &style).0;
                    if x > left && x + ink > right {
                        order(&mut runs[first..], left, right, rtl);
                        first = runs.len();
                        y += height;
                        x = left;
                    }
                    runs.push(Run {
                        x,
                        y,
                        width: part_width,
                        space: part_width - ink,
                        text,
                        style: style.clone(),
                        emphasis: span.emphasis,
                        muted,
                        struck: checked == Some(true),
                        at: offset(part),
                        rtl: reads(part),
                    });
                    x += part_width;
                }
            }
        }
        order(&mut runs[first..], left, right, rtl);
        y += height + gap;
        blocks.push(Block { line: index, top, height: y - top, task: checked, quote, rule: false, bullet, rtl });
    }
    c.scroll(r, y, |c, top| {
        for b in &blocks {
            let y = top + b.top;
            // On the side the block is read from.
            let side = |at: Rect| {
                if b.rtl { Rect { left: r.left + r.right - at.right, right: r.left + r.right - at.left, ..at } } else { at }
            };
            if b.rule {
                c.f.fill(Rect::new(r.left, (y + b.height / 2.0).round(), r.width(), 1.0_f32.max(s.floor())), 0.0, color.separator);
            }
            if b.quote {
                c.f.fill(side(Rect::new(r.left, y, c.px(2.0), b.height - gap)), c.px(1.0), color.tertiary);
            }
            if b.bullet {
                let d = (base * 0.34 * s).round();
                let at = side(Rect::new(r.left + (base * 0.4 * s).round(), (y + (line_h - d) / 2.0).round(), d, d));
                c.f.fill(at, d / 2.0, color.secondary);
            }
            if let Some(checked) = b.task {
                let d = (base * 1.05 * s).round();
                let at = side(Rect::new(r.left, (y + (line_h - d) / 2.0).round(), d, d));
                let id = NOTE_TASK + b.line as u32;
                let radius = (d * 0.3).round();
                c.f.fill(at, radius, if checked { color.accent } else { color.fill });
                c.f.wash(id, at, radius, true);
                c.f.focus_ring(id, at, radius);
                if checked {
                    c.icon(at, Icon::Check, (d / s * 0.72).round(), color.on_accent);
                }
                let target = side(Rect::new(r.left, y, (base * 1.6 * s).round(), b.height));
                c.f.hit(id, target, Role::CheckBox, "Toggle note task", true, Some(checked));
            }
        }
        let mut places = c.m.places.borrow_mut();
        for (y, at) in bare {
            let rect = Rect::new(r.left, top + y, r.width(), line_h);
            places.push(Place { hit: FIELD, rect, at, text: String::new(), style: TextStyle::new("", 0.0) });
        }
        for run in runs {
            let line = line_h.max(run.style.size * LINE);
            let row = Rect::new(r.left + run.x, top + run.y, run.width, line);
            if row.bottom < r.top || row.top > r.bottom {
                continue;
            }
            // A word read from the right ends its line on the left: its space is not drawn.
            let text = if run.rtl == Some(true) { run.text.trim_end() } else { &run.text };
            let (w, h) = c.f.text.measure(text, &run.style);
            let rect = Rect::new(row.left, row.top + ((line - h) / 2.0).round(), w, h);
            if run.emphasis == Emphasis::Code {
                c.f.fill(rect.inflate(c.px(1.0)), c.px(4.0), color.well);
            }
            c.f.push(Op::Emphasis {
                rect,
                text: text.into(),
                style: run.style.clone(),
                color: if run.muted { color.secondary } else { color.label },
                italic: run.emphasis == Emphasis::Italic,
                strike: run.struck || run.emphasis == Emphasis::Strike,
            });
            places.push(Place { hit: FIELD, rect: row, at: run.at, text: run.text, style: run.style });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    fn line(words: &[&str], rtl: bool) -> Vec<String> {
        let mut x = 0.0;
        let mut runs: Vec<Run> = words
            .iter()
            .enumerate()
            .map(|(at, w)| {
                let width = w.chars().count() as f32;
                x += width;
                Run {
                    x: x - width, y: 0.0, width, space: width - w.trim_end().chars().count() as f32, text: (*w).into(),
                    style: TextStyle::new("", 0.0), emphasis: Emphasis::Plain, muted: false, struck: false, at, rtl: reads(w),
                }
            })
            .collect();
        order(&mut runs, 0.0, 30.0, rtl);
        runs.sort_by(|a, b| a.x.total_cmp(&b.x));
        // No word touches another.
        for pair in runs.windows(2) {
            let end = pair[0].x + pair[0].width - pair[0].space;
            assert!(pair[1].x >= end + 1.0, "{:?} {} and {:?} {}", pair[0].text, end, pair[1].text, pair[1].x);
        }
        if rtl {
            let last = runs.last().unwrap();
            assert_eq!(last.x + last.width - last.space, 30.0, "a line begins at the right edge");
        }
        runs.into_iter().map(|r| r.text.trim_end().to_owned()).collect()
    }
    #[test]
    fn a_line_is_read_the_way_its_words_are() {
        assert_eq!(line(&["buy ", "the ", "milk"], false), ["buy", "the", "milk"]);
        assert_eq!(line(&["اشتر ", "الحليب ", "اليوم"], true), ["اليوم", "الحليب", "اشتر"]);
        assert_eq!(line(&["افتح ", "Visual ", "Studio ", "الآن"], true), ["الآن", "Visual", "Studio", "افتح"]);
        assert_eq!(line(&["say ", "صباح ", "الخير ", "to ", "all"], false), ["say", "الخير", "صباح", "to", "all"]);
    }
}
