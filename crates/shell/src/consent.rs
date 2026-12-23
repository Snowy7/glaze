//! One quiet upgrade prompt. New profiles get the same choice during Studio setup.
use anyhow::{Context, Result};
use glaze_config::{Config, PrivacyConfig};
use glaze_ui::{
    ButtonKind, DisplayList, Event, Frame, Interaction, Kind, Rect, Role, Surface, SurfaceId, TextRole,
    Theme, Ui, interact::Response,
};

const DETAILS: u32 = 1;
const LATER: u32 = 2;
const SHARE: u32 = 3;
const DECLINE: u32 = 4;

pub struct Card {
    surface: Surface,
    input: Interaction,
    theme: Theme,
    expanded: bool,
    failed: bool,
}

impl Card {
    pub fn open(ui: &mut Ui) -> Result<Option<Self>> {
        if !glaze_telemetry::available()
            || !glaze_telemetry::prompt_due(Config::load()?.privacy)
            || glaze_desktop::fullscreen_app_in_front()
        {
            return Ok(None);
        }
        let path = glaze_config::dir()?.join("studio.json");
        if !path.is_file() {
            return Ok(None);
        }
        let studio: serde_json::Value = serde_json::from_slice(&std::fs::read(path)?)?;
        if setup_ahead(&studio) || welcoming() {
            return Ok(None);
        }
        let surface = Surface::new(Kind::Popup { activate: false }, "Glaze privacy", Role::Pane)?;
        surface.set_no_activate(true);
        let mut card = Self {
            surface,
            input: Interaction::default(),
            theme: crate::flyouts::look::Look::load(&ui.text).theme(),
            expanded: false,
            failed: false,
        };
        card.paint(ui)?;
        card.surface.show();
        Ok(Some(card))
    }

    fn paint(&mut self, ui: &mut Ui) -> Result<()> {
        let monitor = glaze_desktop::monitor_infos()
            .into_iter()
            .find(|m| m.primary)
            .context("no primary display")?;
        let work = monitor.work;
        let mut scale = monitor.dpi as f32 / 96.0;
        let (list, width, height) = loop {
            let width = (420.0 * scale).ceil().min(work.width as f32 - 24.0);
            let (list, height) = view(
                ui,
                &self.theme,
                &self.input,
                width,
                scale,
                self.expanded,
                self.failed,
            );
            if height + 24.0 <= work.height as f32 || scale <= 0.8 {
                break (list, width, height);
            }
            scale *= 0.9;
        };
        let origin = (work.x + work.width - width as i32 - 12, work.y + 12);
        self.surface
            .present(ui, origin, (width as u32, height as u32), list)?;
        Ok(())
    }
}

/// Studio's setup is still to come, and asks the same question itself.
fn setup_ahead(studio: &serde_json::Value) -> bool {
    studio["onboarding_revision"].as_u64().unwrap_or(0) < glaze_config::ONBOARDING_REVISION
}

/// Studio's full-screen setup or What's new is open: its black curtains cover the displays.
fn welcoming() -> bool {
    use windows::{Win32::UI::WindowsAndMessaging::FindWindowW, core::w};
    // SAFETY: a search by class name only.
    unsafe { FindWindowW(w!("glaze.studio.curtain"), None) }.is_ok()
}

fn view(
    ui: &mut Ui,
    theme: &Theme,
    input: &Interaction,
    width: f32,
    scale: f32,
    expanded: bool,
    failed: bool,
) -> (DisplayList, f32) {
    let mut f = Frame::new(&mut ui.text, theme, scale, input);
    let pad = f.px(20.0);
    let gap = f.px(8.0);
    let w = width - pad * 2.0;
    let mut y = pad;
    y += f.paragraph(
        pad,
        y,
        w,
        "Help improve Glaze?",
        TextRole::Title3,
        theme.color.label,
        4,
    ) + gap;
    y += f.paragraph(pad, y, w, "Share usage and error reports with the Glaze team through PostHog? Change either choice anytime in Privacy.", TextRole::Body, theme.color.secondary, 12) + gap;
    let h = f.px(theme.metrics.control.max(36.0));
    let more = if expanded {
        "Hide details"
    } else {
        "What's included"
    };
    f.button(
        DETAILS,
        Rect::new(pad, y, w, h),
        more,
        None,
        ButtonKind::Plain,
        true,
    );
    y += h + gap;
    if expanded {
        for line in glaze_telemetry::INCLUDED {
            y += f.paragraph(pad, y, w, line, TextRole::Callout, theme.color.secondary, 16) + gap;
        }
    }
    if failed {
        y += f.paragraph(
            pad,
            y,
            w,
            "Couldn't save your choice. Try again in Privacy.",
            TextRole::Callout,
            theme.color.label,
            6,
        ) + gap;
    }
    let stacked = f.button_size("Don't share", false).0 * 2.0 + gap > w;
    let size = if stacked { w } else { (w - gap) / 2.0 };
    f.button(
        SHARE,
        Rect::new(pad, y, size, h),
        "Share",
        None,
        ButtonKind::Gray,
        true,
    );
    if stacked {
        y += h + gap;
    }
    f.button(
        DECLINE,
        Rect::new(width - pad - size, y, size, h),
        "Don't share",
        None,
        ButtonKind::Gray,
        true,
    );
    y += h + gap;
    f.button(
        LATER,
        Rect::new(pad, y, w, h),
        "Maybe later",
        None,
        ButtonKind::Plain,
        true,
    );
    let height = (y + h + pad - gap).ceil();
    f.list.ops.insert(
        0,
        glaze_ui::Op::Fill {
            rect: Rect::new(0.0, 0.0, width, height),
            radius: f.px(theme.radius.surface),
            color: theme.color.elevated.with_alpha(0.97),
        },
    );
    (f.list, height)
}

fn choose(share: bool) -> Result<()> {
    let mut config = Config::load()?;
    if config.privacy.unanswered() {
        config.privacy = PrivacyConfig {
            usage: Some(share),
            errors: Some(share),
        };
        config.save()?;
        glaze_telemetry::consent_changed()?;
    }
    Ok(())
}

pub fn refresh(slot: &mut Option<Card>, ui: &mut Ui) {
    if let Some(card) = slot {
        if !Config::load().is_ok_and(|c| glaze_telemetry::prompt_due(c.privacy)) {
            *slot = None;
            return;
        }
        card.theme = crate::flyouts::look::Look::load(&ui.text).theme();
        let _ = card.paint(ui);
    }
}

pub fn handle(slot: &mut Option<Card>, ui: &mut Ui, id: SurfaceId, event: &Event) -> bool {
    let Some(card) = slot.as_mut().filter(|c| c.surface.id() == id) else {
        return false;
    };
    let action = match event {
        Event::Close | Event::Key(27) => Response::Activate(LATER),
        Event::DpiChanged(_) | Event::SettingChanged => Response::Redraw,
        _ => card.input.handle(card.surface.shown(), event),
    };
    match action {
        Response::Activate(DETAILS) => card.expanded = !card.expanded,
        Response::Activate(LATER) => {
            let _ = glaze_telemetry::dismiss_prompt();
            *slot = None;
            return true;
        }
        Response::Activate(choice @ (SHARE | DECLINE)) => {
            if choose(choice == SHARE).is_ok() {
                *slot = None;
                return true;
            }
            card.failed = true;
        }
        Response::Redraw => {}
        _ => return true,
    }
    let _ = card.paint(ui);
    true
}

#[test]
fn consent_choices_have_equal_weight() {
    use glaze_ui::{Scheme, theme::SYSTEM_BLUE};
    let mut ui = Ui::new().unwrap();
    for (name, scheme, width, expanded) in [
        ("dark", Scheme::Dark, 420.0, false),
        ("light", Scheme::Light, 340.0, true),
    ] {
        let theme = Theme::liquid(scheme, SYSTEM_BLUE);
        let (list, height) = view(
            &mut ui,
            &theme,
            &Interaction::default(),
            width,
            1.0,
            expanded,
            false,
        );
        let rect = |id| list.hits.iter().find(|h| h.id == id).unwrap().rect;
        assert_eq!(rect(SHARE).width(), rect(DECLINE).width());
        assert!(!rect(SHARE).intersects(&rect(DECLINE)));
        if let Some(dir) = std::env::var_os("GLAZE_CONSENT_SHOTS") {
            let image = glaze_ui::render(&mut ui, &list, width as u32, height as u32).unwrap();
            glaze_ui::golden::write(
                &image,
                &std::path::PathBuf::from(dir).join(format!("card-{name}.png")),
            )
            .unwrap();
        }
    }
}

#[test]
fn setup_asks_first_when_it_is_still_to_come() {
    use serde_json::json;
    // The second is an installation from before setup was numbered: it sees the new one.
    for studio in [json!({}), json!({"first_run_done": true}), json!({"first_run_done": true, "onboarding_revision": 1})] {
        assert!(setup_ahead(&studio), "{studio}");
    }
    assert!(!setup_ahead(&json!({"onboarding_revision": glaze_config::ONBOARDING_REVISION})));
}
