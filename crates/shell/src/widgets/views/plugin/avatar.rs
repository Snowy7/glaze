use super::*;
use glaze_plugin_sdk::view::Portrait;
use glaze_ui::Op;

pub(super) fn draw(f: &mut Frame<'_>, rect: Rect, view: &View, id: Option<HitId>) {
    let View::Avatar {
        name,
        image,
        size,
        speaking,
        detail,
        note,
        unread,
        ..
    } = view
    else {
        return;
    };
    let c = f.theme.color;
    let radius = f.px(f.theme.radius.small);
    if let Some(id) = id {
        f.wash(id, rect, radius, true);
    }
    let diameter = f.px(size.clamp(16.0, 96.0)).min(rect.width()).min(rect.height());
    let (slot, room) = if detail.is_some() {
        rect.take_left(diameter + f.px(4.0), f.px(7.0))
    } else {
        (rect, rect)
    };
    let face = slot.place(diameter, diameter, Align::Center, Align::Center);
    portrait(f, face, name, *image, *speaking, *unread);
    if let Some(detail) = detail {
        let title = if *unread {
            TextRole::Headline
        } else {
            TextRole::Body
        };
        // An isolated color glyph loses the spaces between fingers at caption size.
        let mut chars = detail.chars();
        let caption = if matches!(chars.next(), Some('\u{1f300}'..='\u{1faff}')) && chars.next().is_none() {
            TextRole::Title3
        } else {
            TextRole::Callout
        };
        let h = f.line(title) + f.line(caption);
        let (mut top, bottom) = room
            .place(room.width(), h, Align::Start, Align::Center)
            .take_top(f.line(title), 0.0);
        if let Some(note) = note {
            let width = f.text.measure(note, &f.font(TextRole::Caption)).0.ceil() + f.px(1.0);
            if width + f.px(68.0) <= top.width() {
                let (end, rest) = top.take_right(width, f.px(4.0));
                f.text_in(end, note, TextRole::Caption, c.secondary, Align::End);
                top = rest;
            }
        }
        line(
            f,
            top,
            name,
            title,
            if *speaking { c.accent } else { c.label },
            Align::Start,
        );
        line(f, bottom, detail, caption, c.label.with_alpha(0.68), Align::Start);
    }
    if let Some(id) = id {
        f.focus_ring(id, rect, radius);
        f.hit(id, rect, glaze_ui::Role::Button, name, true, None);
    }
}

pub(super) fn line(f: &mut Frame<'_>, rect: Rect, value: &str, role: TextRole, ink: Rgba, align: Align) {
    let text = value.split_whitespace().collect::<Vec<_>>().join(" ");
    let fitted = f.text.fit(&text, &f.font(role), rect.width().max(0.0));
    let mut display = fitted.to_string();
    if display != text
        && let Some(prefix) = display.strip_suffix('…')
        && !text
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with(' '))
    {
        display = prefix
            .rsplit_once(' ')
            .map_or_else(|| "…".to_owned(), |(words, _)| format!("{words}…"));
    }
    f.text_in(rect, &display, role, ink, align);
}

fn portrait(f: &mut Frame<'_>, face: Rect, name: &str, image: Option<u32>, speaking: bool, unread: bool) {
    let c = f.theme.color;
    let diameter = face.width();
    f.fill(face, diameter / 2.0, c.fill);
    if let Some(image) = image.and_then(canvas::image) {
        let op = Op::Image {
            rect: face,
            image,
            opacity: 1.0,
            source: None,
        };
        f.push(Op::RoundedClipped {
            rect: face,
            radius: diameter / 2.0,
            ops: vec![op].into(),
        });
    } else {
        let initials: String = name
            .split_whitespace()
            .take(2)
            .filter_map(|w| w.chars().next())
            .collect();
        f.text_in(
            face,
            &initials,
            if diameter >= f.px(36.0) {
                TextRole::Headline
            } else {
                TextRole::Subheadline
            },
            c.label.with_alpha(0.78),
            Align::Center,
        );
    }
    if speaking {
        let center = Point::new((face.left + face.right) / 2.0, (face.top + face.bottom) / 2.0);
        f.ring(center, diameter / 2.0 + f.px(1.0), f.px(2.0), 1.0, Some(c.accent));
    }
    if unread {
        let d = f.px(8.0);
        f.fill(face.place(d, d, Align::End, Align::End), d / 2.0, c.accent);
    }
}

pub(super) fn pile_width(f: &Frame<'_>, count: usize, size: f32) -> f32 {
    if count == 0 {
        return 0.0;
    }
    f.px(size * (1.0 + 0.62 * count.min(3).saturating_sub(1) as f32) + 4.0)
}

fn columns(f: &Frame<'_>, width: f32, size: f32) -> usize {
    let room = if width <= f.px(180.0) { 12.0 } else { 30.0 };
    (width / f.px(size + room)).floor().max(1.0) as usize
}

pub(super) fn group_height(f: &Frame<'_>, width: f32, count: usize, size: f32, overlap: bool) -> f32 {
    if overlap {
        return f.px(size + 4.0);
    }
    let rows = count.div_ceil(columns(f, width, size));
    (f.px(size + 9.0) + f.line(TextRole::Subheadline)) * rows as f32
}

pub(super) fn group(
    f: &mut Frame<'_>,
    rect: Rect,
    items: &[Portrait],
    size: f32,
    overlap: bool,
    next: &mut HitId,
) {
    if items.is_empty() {
        return;
    }
    let c = f.theme.color;
    let size = size.clamp(16.0, 96.0);
    let label = if overlap {
        0.0
    } else {
        f.line(TextRole::Subheadline)
    };
    let min_h = f.px(size + 2.0) + label;
    let cols = if overlap {
        if rect.width() < f.px(size * 1.6) {
            1
        } else if rect.width() < f.px(size * 2.2) {
            2
        } else {
            3
        }
    } else {
        columns(f, rect.width(), size)
    };
    let max_rows = if overlap {
        1
    } else {
        (rect.height() / min_h).floor().max(1.0) as usize
    };
    let visible = items.len().min(cols * max_rows);
    let rows = visible.div_ceil(cols);
    let across = visible.div_ceil(rows);
    let step = if overlap {
        f.px(size * 0.62)
    } else {
        f.px(size + 30.0).min(rect.width() / across as f32)
    };
    let row_h = (rect.height() / rows as f32).min(min_h + f.px(10.0));
    let top = rect.top + (rect.height() - row_h * rows as f32) / 2.0;
    let diameter = f
        .px(size)
        .min(rect.width())
        .min((row_h - label - f.px(2.0)).max(0.0));
    for (i, p) in items.iter().enumerate() {
        // Reserve ids for hidden entries too. The controls after a group keep their actions.
        let mut reserve = || {
            let id = *next;
            *next += 1;
            id
        };
        let open = p.action.as_ref().map(|cmd| (reserve(), cmd));
        let badge = p.badge_action.as_ref().map(|cmd| (reserve(), cmd));
        if i >= visible || diameter < f.px(12.0) {
            continue;
        }
        let row = i / across;
        let n = across.min(visible - row * across);
        let x = rect.left + rect.width() / 2.0 + (i % across) as f32 * step - (n - 1) as f32 * step / 2.0;
        let y = top + row as f32 * row_h + (row_h - label - diameter) / 2.0;
        let face = Rect::new(x - diameter / 2.0, y, diameter, diameter);
        let cell = Rect::new(x - step / 2.0, top + row as f32 * row_h, step, row_h);
        if i + 1 == visible && visible < items.len() {
            f.fill(face, diameter / 2.0, c.elevated);
            f.text_in(
                face,
                &format!("+{}", items.len() - i),
                TextRole::Subheadline,
                c.label,
                Align::Center,
            );
            continue;
        }
        if let Some((id, name)) = open {
            let radius = f.px(f.theme.radius.small);
            f.wash(id, cell, radius, true);
            f.focus_ring(id, cell, radius);
            f.hit(id, cell, glaze_ui::Role::Button, &name.label, true, None);
        }
        if overlap {
            f.fill(face, diameter / 2.0, c.surface.with_alpha(1.0));
        }
        let first = p.name.split_whitespace().next().unwrap_or("?");
        portrait(
            f,
            face,
            if overlap { first } else { &p.name },
            p.image,
            p.speaking,
            p.unread,
        );
        if !overlap {
            let caption = Rect::new(cell.left, face.bottom + f.px(2.0), cell.width(), label);
            let role = if f.text.measure(first, &f.font(TextRole::Subheadline)).0 <= caption.width() {
                TextRole::Subheadline
            } else {
                TextRole::Caption
            };
            if f.text.measure(first, &f.font(role)).0 > caption.width() {
                let initials = p
                    .name
                    .split_whitespace()
                    .take(2)
                    .filter_map(|w| w.chars().next())
                    .collect::<String>();
                f.text_in(caption, &initials, role, c.label, Align::Center);
            } else {
                f.text_in(caption, first, role, c.label, Align::Center);
            }
            if let Some(icon) = &p.badge {
                let d = f.px(18.0).min(diameter * 0.5);
                let disc = Rect::new(face.right - d * 0.78, face.top - d * 0.06, d, d);
                f.fill(disc, d / 2.0, c.elevated);
                if let Some((id, name)) = badge {
                    let target = disc.place(f.px(22.0), f.px(22.0), Align::Center, Align::Center);
                    f.wash(id, target, target.width() / 2.0, true);
                    f.focus_ring(id, target, target.width() / 2.0);
                    f.hit(id, target, glaze_ui::Role::Button, &name.label, true, Some(true));
                }
                panel::glyph(f, disc, icon, 12.0, c.label);
            }
        }
    }
}
