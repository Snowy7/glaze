//! To do: the title and what is left, a track of what is done, the tasks (a round check, the
//! text, a delete button on hover) and the add field. Short widgets keep only the open tasks.
use super::{ADD_TASK, Ctx, DELETE_TASK, EDIT_TASK, FIELD, ITEM, field, field_in_place};
use crate::widgets::model::Place;
use glaze_ui::icons::Icon;
use glaze_ui::{Align, Op, Rect, Rgba, Role, TextRole};
use std::sync::Arc;

pub fn draw(c: &mut Ctx, r: Rect) {
    let color = c.color();
    let s = c.s();
    let m = c.m;
    let (w, h) = (c.rect.width() / s, c.rect.height() / s);
    let compact = h < 124.0;
    let narrow = w < 150.0;
    let done = m.tasks.iter().filter(|t| t.done).count();
    let open = m.tasks.len() - done;
    let mut r = r;
    if !narrow && !compact {
        let (head, rest) = r.take_top(c.f.line(TextRole::Headline), c.px(6.0));
        let count = if m.tasks.is_empty() {
            String::new()
        } else if open == 0 {
            "All done".to_owned()
        } else {
            format!("{open} left")
        };
        let bw = if count.is_empty() { 0.0 } else { c.measure(&count, TextRole::Caption).0 + c.px(12.0) };
        let (badge, title) = head.take_right(bw, c.px(8.0));
        c.text(title, &m.str("title", "To do"), TextRole::Headline, color.label, Align::Start);
        if !count.is_empty() {
            let ink = if open == 0 { Some(color.accent) } else { None };
            c.f.badge(badge.left, badge.center().y, &count, ink);
        }
        r = rest;
        if !m.tasks.is_empty() {
            let (bar, rest) = r.take_top(c.px(4.0), c.px(8.0));
            c.f.progress(bar, done as f32 / m.tasks.len() as f32, Some(color.accent));
            r = rest;
        }
    }
    let control = c.px(c.f.theme.metrics.control);
    let add_top = m.str("addPosition", "bottom") == "top";
    let list = if !compact {
        let (bar, rest) = if add_top {
            r.take_top(control, c.px(8.0))
        } else {
            r.take_bottom(control, c.px(8.0))
        };
        if m.task_edit.is_none() {
            field(c, bar, "Add a task", Some(Icon::Add));
        } else {
            // The field is in a task: a click here goes on with a new one.
            c.f.field_frame(bar, "Add a task", true, false, Some(Icon::Add));
            c.f.wash(ADD_TASK, bar, c.f.control_radius(bar.height()), true);
            c.hit(ADD_TASK, bar, Role::TextInput, "Add a task");
        }
        rest
    } else {
        r
    };
    let hide_done = m.flag("hideDone", false) || compact;
    let shown: Vec<_> = m.tasks.iter().enumerate().filter(|(_, t)| !hide_done || !t.done).collect();
    if shown.is_empty() {
        let (title, detail) = if m.tasks.is_empty() { ("Nothing to do", None) } else { ("All done", Some("Nice work.")) };
        return c.empty(list, Some(Icon::Check), title, detail);
    }
    let row_h = c.px(if compact { 28.0 } else { 34.0 });
    // A long task takes a second line where there is room for one.
    let style = c.f.font(TextRole::Body);
    let line = c.f.line(TextRole::Body);
    let width = text_width(c, list.width(), row_h);
    let rows: Vec<_> = shown
        .iter()
        .map(|(i, task)| {
            // A task being written shows as much of itself as a few lines hold.
            let written = (m.task_edit == Some(*i)).then(|| m.field.as_ref()?.text().ok()).flatten();
            let max = if compact { 1 } else if written.is_some() { 4 } else { 2 };
            let lines = c.f.text.lines(written.as_deref().unwrap_or(&task.text), &style, width, max);
            (*i, *task, row_h + line * (lines.len().max(1) - 1) as f32, lines)
        })
        .collect();
    c.scroll(list, rows.iter().map(|row| row.2).sum(), |c, top| {
        let mut y = top;
        for (i, task, height, lines) in &rows {
            // Rows out of sight cost nothing.
            if y + height > list.top && y < list.bottom {
                task_row(c, Rect::new(list.left, y, list.width(), *height), row_h, *i, &task.text, lines, task.done);
            }
            y += height;
        }
    });
}

/// The width a task's words have in a row `width` px wide.
fn text_width(c: &Ctx, width: f32, row_h: f32) -> f32 {
    let rest = width - c.px(18.0) - c.px(4.0) - c.px(6.0);
    let delete = if rest >= c.px(110.0) { row_h - c.px(8.0) + c.px(4.0) } else { 0.0 };
    rest - delete - c.px(4.0)
}

fn task_row(c: &mut Ctx, row: Rect, row_h: f32, i: usize, text: &str, lines: &[Arc<str>], done: bool) {
    let color = c.color();
    let check_id = ITEM + i as u32;
    let edit_id = EDIT_TASK + i as u32;
    let delete_id = DELETE_TASK + i as u32;
    let d = c.px(18.0);
    let (check_box, rest) = row.take_left(d + c.px(4.0), c.px(6.0));
    let check = check_box.place(d, d, Align::Center, Align::Center);
    // The check: a quiet ring of fill when open, the accent with a tick when done.
    if done {
        c.f.fill(check, d / 2.0, color.accent);
        c.icon(check, Icon::Check, 12.0, color.on_accent);
    } else {
        c.f.fill(check, d / 2.0, color.fill);
    }
    c.f.wash(check_id, check, d / 2.0, true);
    c.f.focus_ring(check_id, check, d / 2.0);
    c.f.hit(check_id, check_box, Role::CheckBox, text, true, Some(done));
    // Narrow widgets give the whole row to the text (delete is a hover control anyway).
    let del = row_h - c.px(8.0);
    let deletable = rest.width() >= c.px(110.0);
    let (del_box, text_box) = if deletable { rest.take_right(del, c.px(4.0)) } else { (Rect::default(), rest) };
    let radius = c.px(6.0);
    if c.m.task_edit == Some(i) {
        c.f.fill(text_box.inset(glaze_ui::Insets::xy(-c.px(4.0), c.px(3.0))), radius, color.well);
        field_in_place(c, Rect { left: text_box.left + c.px(2.0), ..text_box }, lines.len().max(1));
        c.hit(FIELD, text_box, Role::TextInput, "Edit task");
        return;
    }
    c.control(edit_id, text_box, radius, Role::Button, &format!("Edit {text}"), None);
    let style = c.f.font(TextRole::Body);
    let line = c.f.line(TextRole::Body);
    let mut y = (text_box.center().y - line * lines.len() as f32 / 2.0).round();
    let mut from = 0;
    for words in lines {
        let (tw, th) = c.f.text.measure(words, &style);
        let rect = Rect::new(text_box.left + c.px(2.0), y + ((line - th) / 2.0).round(), tw, th);
        // Where the line is in the task, for the caret of a click on it.
        let own = words.trim_end_matches('…').trim();
        let at = text[from..].find(own).map_or(from, |at| from + at);
        from = at + own.len();
        c.m.places.borrow_mut().push(Place { hit: edit_id, rect, at, text: own.to_owned(), style: style.clone() });
        c.f.push(Op::Emphasis {
            rect,
            text: words.clone(),
            style: style.clone(),
            color: if done { color.secondary } else { color.label },
            italic: false,
            strike: done,
        });
        y += line;
    }
    let hovered = matches!(c.m.hover, Some(h) if h == edit_id || h == delete_id || h == check_id);
    if !deletable {
        return;
    }
    let at = del_box.place(del, del, Align::Center, Align::Center);
    c.control(delete_id, at, del / 2.0, Role::Button, "Delete task", None);
    c.icon(at, Icon::Close, 12.0, if hovered { color.secondary } else { Rgba::TRANSPARENT });
}
