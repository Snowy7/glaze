//! A photo frame: the picture filling the widget to its edges (**bleed**), on a light mount
//! (**matte**), or as a **polaroid** with its caption. A click shows the next photo; a change
//! crossfades.
use super::{Ctx, PRIMARY};
use glaze_ui::icons::Icon;
use glaze_ui::{Align, Op, Rect, Role, Scheme, Style, TextRole, Theme};
use std::sync::Arc;

pub fn draw(c: &mut Ctx, r: Rect) {
    let variant = c.m.str("variant", "bleed");
    c.hit(PRIMARY, c.rect, Role::Button, "Next photo");
    let Some(image) = c.m.photo.current.clone() else {
        if let Some(error) = c.m.error.clone() {
            return c.empty(r, Some(Icon::Photo), "Your photos", Some(&error));
        }
        // Nothing is said while the first one is on its way.
        let looking = c.m.fetching || c.m.photo.looked.is_none();
        if looking && c.m.paused.is_none() {
            return;
        }
        let folder = c.m.str("folder", "");
        let title = match std::path::Path::new(&folder).file_name() {
            Some(name) => format!("No pictures in {}", name.to_string_lossy()),
            None => "No pictures yet".into(),
        };
        return c.waiting(r, Icon::Photo, &title, Some("Click to choose some"));
    };
    // The paper of a mount or a print is light whatever the scheme.
    let paper = Theme::new(Style::Liquid, Scheme::Light, c.color().accent).color;
    let contain = c.m.str("fit", "cover") == "contain";
    let (whole, corner) = (c.rect, super::plate_radius(c.m, c.rect, c.s()));
    // A picture inside a mount has corners that follow the mount's.
    let inside = |c: &Ctx, by: f32| (corner - by).max(c.px(3.0));
    let (area, radius) = match variant.as_str() {
        "matte" => {
            c.f.fill(whole, corner, paper.knob.with_alpha(0.94));
            let mount = (whole.width().min(whole.height()) * 0.07).clamp(c.px(8.0), c.px(20.0)).round();
            (whole.inflate(-mount), inside(c, mount))
        }
        "polaroid" => {
            c.f.fill(whole, corner, paper.knob.with_alpha(0.96));
            let band = (whole.width().min(whole.height()) * 0.17).clamp(c.px(24.0), c.px(54.0)).round();
            let side = c.px(10.0);
            let photo = Rect::new(whole.left + side, whole.top + side, whole.width() - 2.0 * side, whole.height() - side - band);
            let caption = c.m.str("caption", "");
            if !caption.is_empty() {
                let at = Rect::new(photo.left, photo.bottom, photo.width(), band);
                c.text(at, &caption, TextRole::Callout, paper.label, Align::Center);
            }
            (photo, inside(c, side))
        }
        // Around a whole picture the plate shows, so it keeps the distance every widget has.
        _ if contain => (r, c.px(4.0)),
        _ => (whole, corner),
    };
    let fraction = c.m.photo.fade.map_or(1.0, |start| {
        (c.instant.saturating_duration_since(start).as_secs_f32() / 0.35).clamp(0.0, 1.0)
    });
    if fraction < 1.0
        && let Some(previous) = c.m.photo.previous.clone()
    {
        picture(c, area, radius, &previous, 1.0, contain);
    }
    picture(c, area, radius, &image, fraction, contain);
}

/// `image` in `rect`: covering it (a centred crop, never stretched) or contained in it.
fn picture(c: &mut Ctx, rect: Rect, radius: f32, image: &Arc<glaze_ui::Image>, opacity: f32, contain: bool) {
    let ratio = if contain {
        (rect.width() / image.width as f32).min(rect.height() / image.height as f32)
    } else {
        (rect.width() / image.width as f32).max(rect.height() / image.height as f32)
    };
    let (rect, source) = if contain {
        let (w, h) = (image.width as f32 * ratio, image.height as f32 * ratio);
        (rect.place(w, h, Align::Center, Align::Center), None)
    } else {
        let (w, h) = (rect.width() / ratio, rect.height() / ratio);
        (
            rect,
            Some(Rect::new((image.width as f32 - w) / 2.0, (image.height as f32 - h) / 2.0, w, h)),
        )
    };
    c.f.push(Op::RoundedImage { rect, image: image.clone(), opacity, source, radius });
}
