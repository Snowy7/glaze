//! Optional face headings, wrapped supporting text and round media controls.
use super::*;
use glaze_plugin_sdk::view::Command;
use glaze_ui::Op;

pub(super) fn heading(
    f: &mut Frame<'_>,
    rect: Rect,
    title: &str,
    note: Option<&str>,
    link: Option<(HitId, &Command)>,
) -> Rect {
    let (mut head, rest) = rect.take_top(f.px(22.0), f.px(4.0));
    let c = f.theme.color;
    let font = TextRole::Headline;
    if let Some((id, link)) = link {
        let w = f
            .text
            .measure(&link.label, &f.font(TextRole::Subheadline))
            .0
            .ceil()
            + f.px(8.0);
        let (button, room) = head.take_right(w.min(head.width()), f.px(4.0));
        let radius = f.px(f.theme.radius.small);
        f.wash(id, button, radius, true);
        f.text_in(
            button,
            &link.label,
            TextRole::Subheadline,
            c.accent,
            Align::Center,
        );
        f.focus_ring(id, button, radius);
        f.hit(id, button, glaze_ui::Role::Button, &link.label, true, None);
        head = room;
    }
    if let Some(note) = note {
        let w = f.text.measure(note, &f.font(TextRole::Footnote)).0.ceil() + f.px(2.0);
        if head.width() >= w + f.px(60.0) {
            let title_width = f
                .text
                .measure(title, &f.font(font))
                .0
                .ceil()
                .min(head.width() - w - f.px(9.0));
            let (room, detail) = head.take_left(title_width, f.px(9.0));
            f.text_in(
                detail,
                note,
                TextRole::Footnote,
                c.label.with_alpha(0.66),
                Align::Start,
            );
            head = room;
        }
    }
    avatar::line(f, head, title, font, c.label, Align::Start);
    rest
}

fn paragraph_role(f: &Frame<'_>, width: f32) -> TextRole {
    if width < f.px(200.0) {
        TextRole::Footnote
    } else {
        TextRole::Callout
    }
}

pub(super) fn paragraph_height(f: &mut Frame<'_>, text: &str, width: f32) -> f32 {
    let role = paragraph_role(f, width);
    f.line(role) * f.line_count(text, role, width, 8) as f32
}

pub(super) fn paragraph(f: &mut Frame<'_>, rect: Rect, text: &str, centered: bool) {
    let role = paragraph_role(f, rect.width());
    let h = f.line(role);
    let mut top = rect.top;
    let align = if centered { Align::Center } else { Align::Start };
    for line in f.text.lines(text, &f.font(role), rect.width(), 8) {
        f.text_in(
            Rect::new(rect.left, top, rect.width(), h),
            &line,
            role,
            f.theme.color.label.with_alpha(0.74),
            align,
        );
        top += h;
    }
}

pub(super) fn glyph(f: &mut Frame<'_>, rect: Rect, name: &str, size: f32, ink: Rgba) {
    let d = f.px(size);
    let r = rect.place(d, d, Align::Center, Align::Center);
    let at = |x: f32, y: f32| Point::new(r.left + x * d, r.top + y * d);
    let weight = (d * 0.09).max(f.px(1.2));
    match name {
        "phone-down" => {
            // Upturned ends on a horizontal receiver, with a clear space underneath.
            for path in canvas::flatten(
                "M1 15 L1 12 Q1 7 12 7 Q23 7 23 12 L23 15 Q23 17 21 17 L17 16 Q16 16 16 14 L16 12 Q12 11 8 12 L8 14 Q8 16 7 16 L3 17 Q1 17 1 15 Z",
            ) {
                for pair in path.windows(2) {
                    let p = |p: Point| at(p.x / 24.0, p.y / 24.0);
                    f.push(Op::Line {
                        from: p(pair[0]),
                        to: p(pair[1]),
                        width: weight,
                        color: ink,
                    });
                }
            }
        }
        "mic-off" | "headphones-off" => {
            f.icon(rect, icon(name.trim_end_matches("-off")), size, ink);
            f.push(Op::Line {
                from: at(0.05, 0.05),
                to: at(0.95, 0.95),
                width: weight,
                color: ink,
            });
        }
        "pin-filled" => {
            f.icon(rect, Icon::Pin, size, ink);
            f.fill(
                Rect::new(r.left + d * 0.35, r.top + d * 0.16, d * 0.3, d * 0.48),
                weight,
                ink,
            );
        }
        _ => f.icon(rect, icon(name), size, ink),
    }
}

pub(super) fn button(f: &mut Frame<'_>, rect: Rect, view: &View, id: HitId) {
    let View::RoundButton {
        icon,
        label,
        enabled,
        selected,
        color,
        ..
    } = view
    else {
        return;
    };
    let d = f.px(34.0).min(rect.width()).min(rect.height());
    let control = rect.place(d, d, Align::Center, Align::Center);
    let c = f.theme.color;
    let (fill, ink) = if !enabled {
        (c.well, c.tertiary)
    } else if *selected {
        (c.accent, c.on_accent)
    } else if let Some(t) = color {
        let ink = tone(f, Some(t), c.label);
        (ink.with_alpha(0.15), ink)
    } else {
        (c.fill, c.label)
    };
    f.fill(control, d / 2.0, fill);
    f.wash(id, control, d / 2.0, *enabled);
    glyph(f, control, icon, 18.0, ink);
    f.focus_ring(id, control, d / 2.0);
    f.hit(
        id,
        control,
        glaze_ui::Role::Button,
        label,
        *enabled,
        selected.then_some(true),
    );
}
