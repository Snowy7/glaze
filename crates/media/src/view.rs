//! Calm, macOS/Linear-inspired views for Glaze Media:
//! - Start screen (0, 1, or many recent files + drop target)
//! - Video stage (edge-to-edge on pure black, fading title band & floating control bar, subtitles)
//! - Music screen (large cover art, title/artist/album, calm editorial layout)
//! - Picture-in-Picture compact view
//! - Queue side panel (virtualized rows, drag reordering, remove, context menu)
use crate::{
    app::{Media, OpenMenu, QUEUE_ROW_H, QueueDrag, SPEEDS, format_speed, format_time, handle_keys},
    icons,
    probe::Kind,
    queue::RepeatMode,
};
use glaze_app::{
    Model,
    glaze_ui::{
        Cursor, Rgba, Role, TextRole,
        el::{
            self, Align, El, Justify, Paint, PointerEvent, PointerPhase, Side, TextAlign,
            Transition, Tx, WheelEvent, col, el, icon, row, text, token,
        },
        icons::Icon,
    },
    icons as app_icons,
    kit::{Button, ButtonKind, Menu, MenuItem, Toast, Toaster},
    parts::{self, TITLE, TitleBar},
    when,
};
use std::time::{Duration, UNIX_EPOCH};

const QUEUE_WIDE: f32 = 304.0;
const QUEUE_NARROW: f32 = 256.0;
const HUD_HIDE_DELAY: Duration = Duration::from_millis(2500);

/// Translucent floating surface over video (adapts to owner's light/dark theme tokens).
const HUD_SURFACE: Paint = Paint::Theme(|t| t.color.surface.with_alpha(0.88));
/// Subtitle pill backdrop (high contrast over bright or dark video frames).
const SUBTITLE_BG: Rgba = Rgba::new(0.0, 0.0, 0.0, 0.74);
const PURE_BLACK: Rgba = Rgba::new(0.0, 0.0, 0.0, 1.0);
const PURE_WHITE: Rgba = Rgba::new(1.0, 1.0, 1.0, 1.0);

pub fn view(m: &Media) -> El<Media> {
    let page = if m.queue.is_empty() {
        start_screen(m)
    } else if m.error.is_some() {
        error_screen(m)
    } else if m.pip {
        pip_screen(m)
    } else if m.is_video_view() {
        video_screen(m)
    } else {
        music_screen(m)
    };

    // Wrap in an outer container so glaze_app's root `.fill(base)` never overwrites a child's
    // pure-black video stage fill.
    el().w_full()
        .h_full()
        .child(page.w_full().h_full())
        .on_key(handle_keys)
        .on_drop_files(|m: &mut Media, paths| {
            m.open_paths(paths.to_vec(), false);
        })
        .dropping(|e| e.border(2.0, token::ACCENT))
        .overlay(active_menu(m))
        .overlay(toasts(m).build())
}

// ---- Start screen -------------------------------------------------------------------------

fn start_screen(m: &Media) -> El<Media> {
    let title = TitleBar::new("Media").trailing(parts::tool(
        Icon::Folder,
        "Open files… (Ctrl+O)",
        |m: &mut Media| m.pick_files(false),
    ));

    let body = if m.store.recent.is_empty() {
        parts::empty(
            Icon::Video,
            "Open a video or song",
            "Drop files anywhere on the window, or choose files to start playing.",
            Some(
                Button::new("Open files…")
                    .key("open-files")
                    .kind(ButtonKind::Filled)
                    .icon(Icon::Folder)
                    .on_press(|m: &mut Media| m.pick_files(false))
                    .build(),
            ),
        )
    } else {
        recent_body(m)
    };

    parts::page(&m.window, title, body)
}

fn recent_body(m: &Media) -> El<Media> {
    let header = row()
        .w_full()
        .align(Align::Center)
        .gap(16.0)
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text("Recent")
                        .font(TextRole::Title1)
                        .color(token::LABEL)
                        .role(Role::Heading)
                        .label("Recent"),
                )
                .child(
                    text("Drop files anywhere on the window to play")
                        .font(TextRole::Footnote)
                        .color(token::SECONDARY),
                ),
        )
        .child(
            Button::new("Clear")
                .key("clear-recent")
                .kind(ButtonKind::Plain)
                .on_press(|m: &mut Media| {
                    m.store.clear_recent();
                    if !m.fixture_mode {
                        m.store.save();
                    }
                })
                .build(),
        )
        .child(
            Button::new("Open files…")
                .key("open-files")
                .kind(ButtonKind::Filled)
                .icon(Icon::Folder)
                .on_press(|m: &mut Media| m.pick_files(false))
                .build(),
        );

    let count = m.store.recent.len();
    let list = el::virtual_list("recent-list", count, 62.0, |range| {
        range.map(|idx| recent_row(m, idx)).collect()
    })
    .w_full()
    .h(0.0)
    .grow(1.0);

    col()
        .w_full()
        .h_full()
        .align(Align::Center)
        .pad_x(28.0)
        .pad_y(20.0)
        .child(
            col()
                .w_full()
                .max_w(780.0)
                .h_full()
                .gap(16.0)
                .child(header)
                .child(list),
        )
}

fn recent_row(m: &Media, index: usize) -> El<Media> {
    let entry = &m.store.recent[index];
    let glyph = if entry.is_video {
        Icon::Video
    } else {
        Icon::Music
    };
    let resume = m.store.saved_position(&entry.path);
    let mut meta_parts = Vec::new();
    if !entry.artist.is_empty() {
        meta_parts.push(entry.artist.clone());
    } else if let Some(folder) = entry.path.parent().and_then(|p| p.file_name()) {
        meta_parts.push(folder.to_string_lossy().into_owned());
    }
    if let Some(pos) = resume {
        meta_parts.push(format!("Resume at {}", format_time(pos)));
    } else if let Some(dur) = entry.duration
        && dur > 0.0
    {
        meta_parts.push(format_time(dur));
    }
    let subtitle = meta_parts.join(" · ");

    let date_text = if entry.opened_at > 0 {
        let st = UNIX_EPOCH + Duration::from_secs(entry.opened_at);
        when::date(&when::local(st))
    } else {
        String::new()
    };

    let remove_path = entry.path.clone();
    row()
        .key(format!("recent/{index}"))
        .w_full()
        .h(56.0)
        .pad_x(12.0)
        .gap(12.0)
        .align(Align::Center)
        .radius(10.0)
        .role(Role::Button)
        .label(entry.title.clone())
        .hovered(|e| e.fill(parts::HOVER))
        .on_press(move |m: &mut Media| m.open_recent(index))
        .on_context_menu(move |m: &mut Media, x, y| {
            m.menu = Some(OpenMenu::RecentItem(index, x, y));
        })
        .child(
            row()
                .size(38.0)
                .radius(8.0)
                .fill(token::FILL)
                .align(Align::Center)
                .justify(Justify::Center)
                .child(icon(glyph).size(18.0).color(token::SECONDARY)),
        )
        .child(
            col()
                .w(0.0)
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text(entry.title.clone())
                        .font(TextRole::Headline)
                        .color(token::LABEL)
                        .w_full()
                        .min_w(0.0),
                )
                .children((!subtitle.is_empty()).then(|| {
                    text(subtitle)
                        .font(TextRole::Footnote)
                        .color(if resume.is_some() {
                            token::ACCENT
                        } else {
                            token::SECONDARY
                        })
                        .w_full()
                        .min_w(0.0)
                })),
        )
        .children((!date_text.is_empty()).then(|| {
            text(date_text)
                .font(TextRole::Footnote)
                .color(token::TERTIARY)
        }))
        .child(
            parts::tool(Icon::Close, "Remove from recent", move |m: &mut Media| {
                m.store.remove_recent(&remove_path);
                if !m.fixture_mode {
                    m.store.save();
                }
            })
            .key(format!("recent-remove/{index}"))
            .size(28.0)
            .opacity(0.65)
            .hovered(|e| e.opacity(1.0).fill(token::FILL)),
        )
}

// ---- Video screen (edge-to-edge on pure black, fading title band + floating bar) ----------

fn video_screen(m: &Media) -> El<Media> {
    let (win_w, win_h) = m.window.size();
    let queue_open = m.show_queue && !m.window.is_fullscreen();
    if queue_open {
        // With the queue panel open, keep a full-width title bar so window caption buttons stay
        // anchored at the top-right corner of the window above the queue panel.
        let queue_w = queue_width(win_w);
        let stage_w = (win_w - queue_w).max(260.0);
        let stage_h = (win_h - TITLE).max(200.0);
        let stage = video_stage(m, stage_w, stage_h, false);
        return col()
            .w_full()
            .h_full()
            .child(video_title_bar(m, win_w).w_full().h(TITLE))
            .child(
                row()
                    .w_full()
                    .h(0.0)
                    .grow(1.0)
                    .child(stage.w(stage_w).h_full())
                    .child(queue_panel(m, queue_w)),
            );
    }

    video_stage(m, win_w.max(260.0), win_h.max(200.0), true)
        .w_full()
        .h_full()
}

fn video_stage(m: &Media, stage_w: f32, stage_h: f32, floating_title: bool) -> El<Media> {
    let hud_shown = m.hud_visible();
    let mut stage = if m.uses_live_underlay() {
        // Live mode: punch a transparent hole for the DirectComposition video underlay below.
        el::native("video").key("video-stage").clip()
    } else {
        // Headless / fixture mode: pure black stage with the still frame centered to fit.
        let mut s = el().key("video-stage").clip().fill(PURE_BLACK);
        if let Some(frame) = &m.fixture_frame {
            let (fw, fh) = (frame.width as f32, frame.height as f32);
            let k = (stage_w / fw).min(stage_h / fh);
            let (dw, dh) = ((fw * k).round(), (fh * k).round());
            let (dx, dy) = (((stage_w - dw) / 2.0).round(), ((stage_h - dh) / 2.0).round());
            s = s.child(
                el::image(frame.clone())
                    .key("fixture-frame")
                    .absolute(dx, dy)
                    .w(dw)
                    .h(dh),
            );
        }
        s
    };

    stage = stage
        .on_pointer(stage_pointer)
        .on_wheel(stage_wheel)
        .on_context_menu(|m: &mut Media, x, y| {
            m.menu = Some(OpenMenu::StageContext(x, y));
            m.wake_hud();
        });

    // Bottom overlay column: guarantees subtitles ALWAYS sit cleanly above the floating control
    // bar (or bottom margin when HUD fades out) without ever overlapping or clipping.
    let bar_w = (stage_w - 32.0).clamp(240.0, 820.0);
    let sub_max_w = (stage_w - 64.0).clamp(220.0, 760.0);
    let mut bottom_stack = col()
        .key("video-bottom-stack")
        .absolute(0.0, 0.0)
        .w(stage_w)
        .h(stage_h)
        .justify(Justify::End)
        .align(Align::Center)
        .gap(22.0)
        .pad_x(16.0)
        .pad_y(if hud_shown { 16.0 } else { 28.0 });

    if let Some(sub_text) = m.active_subtitle_text() {
        let mut pill = col()
            .key("subtitles")
            .pad_x(16.0)
            .pad_y(8.0)
            .gap(2.0)
            .radius(8.0)
            .max_w(sub_max_w)
            .align(Align::Center)
            .fill(SUBTITLE_BG);
        for line in sub_text.lines().take(3) {
            pill = pill.child(
                text(line.to_owned())
                    .font(TextRole::Headline)
                    .text_size(16.0)
                    .color(PURE_WHITE)
                    .text_align(TextAlign::Center)
                    .wrap(2)
                    .max_w(sub_max_w - 32.0),
            );
        }
        bottom_stack = bottom_stack.child(pill);
    }

    if hud_shown {
        let bottom_bar = floating_controls(m, bar_w)
            .key("video-bottom-hud")
            .w(bar_w)
            .fill(HUD_SURFACE)
            .radius(14.0)
            .shadow()
            .transition(Transition::fade())
            .on_pointer(hud_pointer);
        bottom_stack = bottom_stack.child(bottom_bar);
    }

    if m.active_subtitle_text().is_some() || hud_shown {
        stage = stage.child(bottom_stack);
    }

    if hud_shown && floating_title {
        let top_bar = video_title_bar(m, stage_w)
            .key("video-top-hud")
            .absolute(0.0, 0.0)
            .w(stage_w)
            .h(TITLE)
            .fill(HUD_SURFACE)
            .transition(Transition::fade())
            .on_pointer(hud_pointer);
        stage = stage.child(top_bar);
    }

    // One-shot 2.5 s auto-hide timer (armed only while playing with HUD awake and untouched).
    if m.should_auto_hide_hud() {
        stage = stage.child(
            el().key(format!("hud-rest/{}", m.hud_gen))
                .absolute(0.0, 0.0)
                .on_timeout(HUD_HIDE_DELAY, |m: &mut Media| m.hide_hud()),
        );
    }

    stage
}

fn video_title_bar(m: &Media, stage_w: f32) -> El<Media> {
    let track = m.queue.current_track();
    let title_str = track.map(|t| t.title.clone()).unwrap_or_else(|| "Media".into());
    let detail = if stage_w >= 620.0 {
        let mut bits = Vec::new();
        if m.queue.len() > 1 {
            bits.push(format!("{} of {}", m.queue.current + 1, m.queue.len()));
        }
        if let Some(t) = track {
            if let Some((w, h)) = t.dimensions {
                bits.push(format!("{w}×{h}"));
            }
            if t.hdr {
                bits.push("HDR".into());
            }
        }
        (!bits.is_empty()).then(|| bits.join(" · "))
    } else {
        None
    };

    if m.window.is_fullscreen() {
        let mut bar = row()
            .pad_x(12.0)
            .gap(8.0)
            .align(Align::Center)
            .child(
                parts::tool(Icon::ChevronLeft, "Back to start", Media::stop_to_start)
                    .key("back-start"),
            )
            .child(
                row()
                    .grow(1.0)
                    .min_w(0.0)
                    .gap(10.0)
                    .align(Align::Center)
                    .child(text(title_str).font(TextRole::Headline).color(token::LABEL))
                    .children(detail.map(|d| {
                        text(d)
                            .font(TextRole::Footnote)
                            .color(token::SECONDARY)
                            .min_w(0.0)
                    })),
            );
        bar = bar.child(parts::tool(
            app_icons::LEAVE_FULL_SCREEN,
            "Leave full screen (Esc)",
            Media::toggle_fullscreen,
        ));
        return bar;
    }

    let mut bar = TitleBar::new(title_str).leading(
        parts::tool(Icon::ChevronLeft, "Back to start", Media::stop_to_start).key("back-start"),
    );
    if let Some(d) = detail {
        bar = bar.detail(d);
    }
    bar = bar
        .trailing(parts::tool(
            Icon::Folder,
            "Open files… (Ctrl+O)",
            |m: &mut Media| m.pick_files(false),
        ))
        .trailing(parts::tool(
            icons::PIP,
            "Picture-in-picture (I)",
            Media::toggle_pip,
        ))
        .trailing(parts::chosen(
            parts::tool(icons::QUEUE, "Queue (Q)", Media::toggle_queue),
            m.show_queue,
        ))
        .trailing(parts::tool(
            app_icons::FULL_SCREEN,
            "Full screen (F)",
            Media::toggle_fullscreen,
        ));
    bar.build(m.window.is_maximized())
}

fn floating_controls(m: &Media, bar_w: f32) -> El<Media> {
    col()
        .pad_x(16.0)
        .pad_y(10.0)
        .gap(6.0)
        .child(seek_bar(m, (bar_w - 32.0).max(120.0)))
        .child(transport_row(m, bar_w - 32.0, true))
}

// ---- Music screen (calm editorial cover-art layout) ---------------------------------------

fn music_screen(m: &Media) -> El<Media> {
    let (win_w, win_h) = m.window.size();
    let queue_w = queue_width(win_w);
    let stage_w = if m.show_queue {
        (win_w - queue_w).max(320.0)
    } else {
        win_w
    };
    let stage_h = (win_h - TITLE).max(260.0);

    let mut title = TitleBar::new("Media").leading(
        parts::tool(Icon::ChevronLeft, "Back to start", Media::stop_to_start).key("back-start"),
    );
    if m.queue.len() > 1 {
        title = title.detail(format!("{} of {}", m.queue.current + 1, m.queue.len()));
    }
    title = title
        .trailing(parts::tool(
            Icon::Folder,
            "Open files… (Ctrl+O)",
            |m: &mut Media| m.pick_files(false),
        ))
        .trailing(parts::tool(
            icons::PIP,
            "Mini player (I)",
            Media::toggle_pip,
        ))
        .trailing(parts::chosen(
            parts::tool(icons::QUEUE, "Queue (Q)", Media::toggle_queue),
            m.show_queue,
        ));

    let body_content = music_body(m, stage_w, stage_h);
    let body = if m.show_queue {
        row()
            .w_full()
            .h_full()
            .child(body_content.grow(1.0).min_w(0.0).h_full())
            .child(queue_panel(m, queue_w))
    } else {
        body_content.w_full().h_full()
    };

    parts::page(&m.window, title, body)
}

fn music_body(m: &Media, stage_w: f32, stage_h: f32) -> El<Media> {
    let Some(track) = m.queue.current_track() else {
        return el();
    };
    let art_side = (stage_h - 246.0).clamp(136.0, 296.0).min(stage_w - 64.0).max(120.0);
    let controls_w = (stage_w - 64.0).clamp(260.0, 580.0);

    let artwork = match &track.cover {
        Some(img) => el()
            .key("cover-art")
            .size(art_side)
            .radius(16.0)
            .shadow()
            .child(
                el::image(img.clone())
                    .size(art_side)
                    .radius(16.0)
                    .role(Role::Image)
                    .label(format!("Cover art for {}", track.title)),
            ),
        None => row()
            .key("cover-placeholder")
            .size(art_side)
            .radius(16.0)
            .fill(token::WELL)
            .align(Align::Center)
            .justify(Justify::Center)
            .child(icon(Icon::Music).size((art_side * 0.28).clamp(36.0, 68.0)).color(token::TERTIARY)),
    };

    let sub = track.subtitle();
    let meta = col()
        .w_full()
        .max_w(controls_w)
        .align(Align::Center)
        .gap(4.0)
        .child(
            text(track.title.clone())
                .font(TextRole::Title2)
                .color(token::LABEL)
                .text_align(TextAlign::Center)
                .max_w(controls_w),
        )
        .children((!sub.is_empty()).then(|| {
            text(sub)
                .font(TextRole::Body)
                .color(token::SECONDARY)
                .text_align(TextAlign::Center)
                .max_w(controls_w)
        }))
        .children(track.format_detail.as_ref().map(|fmt| {
            text(fmt.clone())
                .font(TextRole::Caption)
                .color(token::TERTIARY)
                .text_align(TextAlign::Center)
                .pad_y(2.0)
        }));

    let controls = col()
        .w(controls_w)
        .gap(10.0)
        .child(seek_bar(m, controls_w))
        .child(transport_row(m, controls_w, false));

    col()
        .key("music-stage")
        .align(Align::Center)
        .justify(Justify::Center)
        .pad_x(32.0)
        .pad_y(20.0)
        .gap(20.0)
        .on_context_menu(|m: &mut Media, x, y| {
            m.menu = Some(OpenMenu::StageContext(x, y));
        })
        .child(artwork)
        .child(meta)
        .child(controls)
}

// ---- Picture-in-Picture compact view ------------------------------------------------------

fn pip_screen(m: &Media) -> El<Media> {
    let (w, h) = m.window.size();
    let mut stage = if m.is_video_view() {
        if m.uses_live_underlay() {
            el::native("video").key("video-stage").clip()
        } else {
            let mut s = el().key("video-stage").clip().fill(PURE_BLACK);
            if let Some(frame) = &m.fixture_frame {
                let (fw, fh) = (frame.width as f32, frame.height as f32);
                let k = (w / fw).min(h / fh);
                let (dw, dh) = ((fw * k).round(), (fh * k).round());
                s = s.child(
                    el::image(frame.clone())
                        .absolute(((w - dw) / 2.0).round(), ((h - dh) / 2.0).round())
                        .w(dw)
                        .h(dh),
                );
            }
            s
        }
    } else {
        // Music mini-player.
        let track = m.queue.current_track();
        let art = track.and_then(|t| t.cover.clone());
        let title = track.map(|t| t.title.clone()).unwrap_or_default();
        let sub = track.map(crate::queue::Track::subtitle).unwrap_or_default();
        col()
            .w_full()
            .h_full()
            .pad(14.0)
            .gap(10.0)
            .justify(Justify::Center)
            .child(
                row()
                    .gap(12.0)
                    .align(Align::Center)
                    .child(match art {
                        Some(img) => el::image(img).size(56.0).radius(8.0),
                        None => row()
                            .size(56.0)
                            .radius(8.0)
                            .fill(token::WELL)
                            .align(Align::Center)
                            .justify(Justify::Center)
                            .child(icon(Icon::Music).size(22.0).color(token::TERTIARY)),
                    })
                    .child(
                        col()
                            .grow(1.0)
                            .min_w(0.0)
                            .gap(2.0)
                            .child(text(title).font(TextRole::Headline).color(token::LABEL))
                            .children((!sub.is_empty()).then(|| {
                                text(sub).font(TextRole::Footnote).color(token::SECONDARY)
                            })),
                    ),
            )
    };

    stage = stage.w_full().h_full().on_pointer(stage_pointer).on_wheel(stage_wheel);

    if m.hud_visible() || !m.is_video_view() {
        let title_str = m
            .queue
            .current_track()
            .map(|t| t.title.clone())
            .unwrap_or_else(|| "Media".into());
        let top = row()
            .key(parts::CAPTION)
            .absolute(0.0, 0.0)
            .w(w)
            .h(38.0)
            .pad_x(10.0)
            .gap(6.0)
            .align(Align::Center)
            .fill(HUD_SURFACE)
            .on_pointer(hud_pointer)
            .child(
                text(title_str)
                    .font(TextRole::Footnote)
                    .color(token::LABEL)
                    .grow(1.0)
                    .min_w(0.0),
            )
            .child(
                parts::tool(icons::PIP, "Return to full window (Esc)", Media::toggle_pip)
                    .size(28.0),
            )
            .child(
                parts::tool(Icon::Close, "Close", |m: &mut Media| {
                    if m.may_close() {
                        m.window.close();
                    }
                })
                .key(parts::CLOSE)
                .size(28.0),
            );

        let bottom = row()
            .key("pip-controls")
            .absolute(10.0, (h - 46.0).max(40.0))
            .w((w - 20.0).max(160.0))
            .h(36.0)
            .pad_x(10.0)
            .gap(6.0)
            .align(Align::Center)
            .radius(10.0)
            .fill(HUD_SURFACE)
            .on_pointer(hud_pointer)
            .child(parts::enabled(
                parts::tool(Icon::Previous, "Previous (P)", Media::prev_track).size(28.0),
                m.queue.has_prev() || m.position > 3.0,
            ))
            .child(
                parts::tool(
                    if m.playing { Icon::Pause } else { Icon::Play },
                    if m.playing { "Pause (Space)" } else { "Play (Space)" },
                    Media::toggle_play,
                )
                .size(30.0)
                .radius(15.0)
                .fill(token::ACCENT)
                .color(token::ON_ACCENT),
            )
            .child(parts::enabled(
                parts::tool(Icon::Next, "Next (N)", |m: &mut Media| m.next_track(true)).size(28.0),
                m.queue.has_next(),
            ))
            .child(
                el().grow(1.0)
                    .min_w(0.0)
                    .child(seek_track_only(m)),
            )
            .child(
                parts::tool(
                    volume_icon(m.volume, m.muted),
                    if m.muted { "Unmute (M)" } else { "Mute (M)" },
                    Media::toggle_mute,
                )
                .size(28.0),
            );

        stage = stage.child(top).child(bottom);
    }

    if m.should_auto_hide_hud() {
        stage = stage.child(
            el().key(format!("hud-rest/{}", m.hud_gen))
                .absolute(0.0, 0.0)
                .on_timeout(HUD_HIDE_DELAY, |m: &mut Media| m.hide_hud()),
        );
    }

    stage
}

// ---- Error screen -------------------------------------------------------------------------

fn error_screen(m: &Media) -> El<Media> {
    let title_str = m
        .queue
        .current_track()
        .map(|t| t.title.clone())
        .unwrap_or_else(|| "Media".into());
    let title = TitleBar::new(title_str)
        .leading(
            parts::tool(Icon::ChevronLeft, "Back to start", Media::stop_to_start).key("back-start"),
        )
        .trailing(parts::tool(
            Icon::Folder,
            "Open files… (Ctrl+O)",
            |m: &mut Media| m.pick_files(false),
        ))
        .trailing(parts::chosen(
            parts::tool(icons::QUEUE, "Queue (Q)", Media::toggle_queue),
            m.show_queue,
        ));

    let err = m.error.as_ref().unwrap();
    let mut actions = row().gap(8.0).child(
        Button::new("Open another file…")
            .key("error-open")
            .kind(ButtonKind::Filled)
            .icon(Icon::Folder)
            .on_press(|m: &mut Media| m.pick_files(false))
            .build(),
    );
    if m.queue.len() > 1 {
        actions = actions.child(
            Button::new("Next in queue")
                .key("error-next")
                .kind(ButtonKind::Gray)
                .on_press(|m: &mut Media| m.next_track(true))
                .build(),
        );
    }
    let body = parts::empty(
        Icon::Warning,
        err.title.clone(),
        err.detail.clone(),
        Some(actions),
    );
    parts::page(&m.window, title, body)
}

// ---- Shared seek bar & transport controls -------------------------------------------------

fn seek_bar(m: &Media, total_w: f32) -> El<Media> {
    let left_label = format_time(m.position);
    let right_label = if m.show_remaining && m.duration > 0.0 {
        format!("-{}", format_time((m.duration - m.position).max(0.0)))
    } else {
        format_time(m.duration)
    };
    let time_w = if m.duration >= 3600.0 { 56.0 } else { 44.0 };
    let track_w = (total_w - time_w * 2.0 - 20.0).max(80.0);

    let mut track_box = el()
        .key("seek-bar")
        .w(track_w)
        .h(26.0)
        .role(Role::Slider)
        .label("Playback position")
        .value(left_label.clone())
        .range(0.0, m.duration.max(1.0), 5.0, m.position)
        .cursor(Cursor::Hand)
        .on_step(|m: &mut Media, delta| m.seek_by(delta))
        .on_pointer(seek_pointer)
        .child(seek_track_visual(m, track_w));

    // Floating timestamp pill at pointer hover / scrub position.
    if let Some((frac, _)) = m.seek_hover
        && m.duration > 0.0
    {
        let tip = format_time(frac * m.duration);
        let pill_w = if m.duration >= 3600.0 { 58.0 } else { 46.0 };
        let px = (frac as f32 * track_w - pill_w / 2.0).clamp(0.0, (track_w - pill_w).max(0.0));
        track_box = track_box.child(
            row()
                .key("seek-preview")
                .absolute(px, -26.0)
                .w(pill_w)
                .h(22.0)
                .radius(6.0)
                .fill(token::ELEVATED)
                .shadow()
                .align(Align::Center)
                .justify(Justify::Center)
                .child(text(tip).font(TextRole::Caption).color(token::LABEL)),
        );
    }

    row()
        .w_full()
        .h(26.0)
        .gap(10.0)
        .align(Align::Center)
        .child(
            row()
                .w(time_w)
                .justify(Justify::End)
                .child(text(left_label).font(TextRole::Footnote).color(token::SECONDARY)),
        )
        .child(track_box)
        .child(
            row()
                .key("time-right")
                .w(time_w)
                .h(24.0)
                .radius(6.0)
                .align(Align::Center)
                .justify(Justify::Start)
                .role(Role::Button)
                .label("Toggle time remaining or total duration")
                .tooltip("Switch between time left and total duration")
                .on_press(|m: &mut Media| m.show_remaining = !m.show_remaining)
                .child(text(right_label).font(TextRole::Footnote).color(token::SECONDARY)),
        )
}

fn seek_track_only(m: &Media) -> El<Media> {
    let frac = if m.duration > 0.0 {
        (m.position / m.duration).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    row()
        .key("pip-seek")
        .w_full()
        .h(22.0)
        .align(Align::Center)
        .cursor(Cursor::Hand)
        .on_pointer(seek_pointer)
        .child(
            row()
                .w_full()
                .h(4.0)
                .radius(2.0)
                .fill(token::FILL)
                .child(el().h(4.0).w(0.0).grow(frac).radius(2.0).fill(token::ACCENT))
                .child(el().h(4.0).w(0.0).grow(1.0 - frac)),
        )
}

fn seek_track_visual(m: &Media, track_w: f32) -> El<Media> {
    let frac = if m.duration > 0.0 {
        (m.position / m.duration).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let active = m.seek_hover.is_some() || m.seeking;
    let bar_h = if active { 6.0 } else { 4.0 };
    let bar_y = (26.0 - bar_h) / 2.0;
    let fill_w = (frac * track_w).round();

    let mut vis = el()
        .w(track_w)
        .h(26.0)
        .child(
            el().absolute(0.0, bar_y)
                .w(track_w)
                .h(bar_h)
                .radius(bar_h / 2.0)
                .fill(token::FILL),
        );

    if let Some((hover_frac, _)) = m.seek_hover {
        let hw = (hover_frac as f32 * track_w).round();
        vis = vis.child(
            el().absolute(0.0, bar_y)
                .w(hw)
                .h(bar_h)
                .radius(bar_h / 2.0)
                .fill(parts::HOVER),
        );
    }

    vis = vis.child(
        el().absolute(0.0, bar_y)
            .w(fill_w)
            .h(bar_h)
            .radius(bar_h / 2.0)
            .fill(token::ACCENT),
    );

    let knob = if active { 14.0 } else { 10.0 };
    let kx = (fill_w - knob / 2.0).clamp(0.0, (track_w - knob).max(0.0));
    vis.child(
        el().absolute(kx, (26.0 - knob) / 2.0)
            .size(knob)
            .radius(knob / 2.0)
            .fill(token::KNOB)
            .shadow(),
    )
}

fn transport_row(m: &Media, avail_w: f32, is_video: bool) -> El<Media> {
    let compact = avail_w < 540.0;
    let show_vol_slider = avail_w >= 430.0;
    let vol_slider_w = if compact { 60.0 } else { 88.0 };

    // Left: Mute + Volume slider.
    let mut left = row()
        .w(0.0)
        .grow(1.0)
        .align(Align::Center)
        .gap(6.0)
        .child(
            parts::tool(
                volume_icon(m.volume, m.muted),
                if m.muted { "Unmute (M)" } else { "Mute (M)" },
                Media::toggle_mute,
            )
            .key("mute"),
        );
    if show_vol_slider {
        left = left.child(volume_slider(m, vol_slider_w));
    }

    // Center: Shuffle, Previous, Play/Pause, Next, Repeat.
    let play_glyph = if m.ended {
        icons::REPLAY
    } else if m.playing {
        Icon::Pause
    } else {
        Icon::Play
    };
    let play_label = if m.ended {
        "Replay (Space)"
    } else if m.playing {
        "Pause (Space)"
    } else {
        "Play (Space)"
    };
    let play_btn = row()
        .key("play-pause")
        .size(40.0)
        .radius(20.0)
        .fill(token::ACCENT)
        .color(token::ON_ACCENT)
        .cascade_ink()
        .align(Align::Center)
        .justify(Justify::Center)
        .role(Role::Button)
        .label(play_label)
        .tooltip(play_label)
        .on_press(Media::toggle_play)
        .child(icon(play_glyph).size(19.0));

    let repeat_glyph = if m.queue.repeat == RepeatMode::One {
        icons::REPEAT_ONE
    } else {
        Icon::Repeat
    };

    let mut center = row().align(Align::Center).gap(if compact { 2.0 } else { 6.0 });
    if !compact {
        center = center.child(parts::chosen(
            parts::tool(Icon::Shuffle, "Shuffle", |m: &mut Media| {
                m.queue.toggle_shuffle();
            })
            .key("shuffle"),
            m.queue.shuffle,
        ));
    }
    center = center
        .child(parts::enabled(
            parts::tool(Icon::Previous, "Previous (P)", Media::prev_track).key("prev"),
            m.queue.has_prev() || m.position > 3.0,
        ))
        .child(play_btn)
        .child(parts::enabled(
            parts::tool(Icon::Next, "Next (N)", |m: &mut Media| m.next_track(true)).key("next"),
            m.queue.has_next(),
        ));
    if !compact {
        center = center.child(parts::chosen(
            parts::tool(repeat_glyph, m.queue.repeat.tooltip(), |m: &mut Media| {
                m.queue.cycle_repeat();
            })
            .key("repeat"),
            m.queue.repeat != RepeatMode::Off,
        ));
    }

    // Right: Speed, Subtitles (video), Audio tracks (when >1).
    let speed_btn = row()
        .key("speed-btn")
        .h(32.0)
        .pad_x(8.0)
        .radius(8.0)
        .align(Align::Center)
        .justify(Justify::Center)
        .role(Role::Button)
        .label(format!("Playback speed {}", format_speed(m.speed)))
        .tooltip("Playback speed ([ and ])")
        .color(if (m.speed - 1.0).abs() > 0.05 {
            token::ACCENT
        } else {
            token::LABEL
        })
        .cascade_ink()
        .on_press(|m: &mut Media| {
            m.menu = match m.menu {
                Some(OpenMenu::Speed) => None,
                _ => Some(OpenMenu::Speed),
            };
        })
        .child(text(format_speed(m.speed)).font(TextRole::Callout));

    let speed_btn = if (m.speed - 1.0).abs() > 0.05 {
        speed_btn.fill(parts::CHOSEN)
    } else {
        speed_btn
    };

    let mut right = row()
        .w(0.0)
        .grow(1.0)
        .justify(Justify::End)
        .align(Align::Center)
        .gap(4.0)
        .child(speed_btn);

    if is_video {
        right = right.child(parts::chosen(
            parts::tool(icons::CAPTIONS, "Subtitles (C)", |m: &mut Media| {
                m.menu = match m.menu {
                    Some(OpenMenu::Subtitles) => None,
                    _ => Some(OpenMenu::Subtitles),
                };
            })
            .key("subtitles-btn"),
            m.active_subtitle.is_some(),
        ));
    }

    if m.audio_tracks.len() > 1 {
        right = right.child(
            parts::tool(icons::AUDIO_TRACK, "Audio track (V)", |m: &mut Media| {
                m.menu = match m.menu {
                    Some(OpenMenu::AudioTracks) => None,
                    _ => Some(OpenMenu::AudioTracks),
                };
            })
            .key("audio-tracks-btn"),
        );
    }

    row()
        .w_full()
        .h(42.0)
        .align(Align::Center)
        .gap(8.0)
        .child(left)
        .child(center)
        .child(right)
}

fn volume_slider(m: &Media, width: f32) -> El<Media> {
    let level = if m.muted { 0.0 } else { m.volume };
    let fill_w = (level * width).round();
    el()
        .key("volume-slider")
        .w(width)
        .h(26.0)
        .role(Role::Slider)
        .label(format!("Volume {:.0}%", level * 100.0))
        .range(0.0, 1.0, 0.05, f64::from(level))
        .cursor(Cursor::Hand)
        .on_step(|m: &mut Media, delta| m.step_volume(delta as f32))
        .on_drag(|m: &mut Media, x, _| m.set_volume(x))
        .child(
            el().absolute(0.0, 11.0)
                .w(width)
                .h(4.0)
                .radius(2.0)
                .fill(token::FILL),
        )
        .child(
            el().absolute(0.0, 11.0)
                .w(fill_w)
                .h(4.0)
                .radius(2.0)
                .fill(token::ACCENT),
        )
        .child(
            el().absolute((fill_w - 6.0).clamp(0.0, (width - 12.0).max(0.0)), 7.0)
                .size(12.0)
                .radius(6.0)
                .fill(token::KNOB),
        )
}

fn volume_icon(volume: f32, muted: bool) -> Icon {
    if muted || volume <= 0.005 {
        Icon::Mute
    } else if volume < 0.34 {
        Icon::Volume(0)
    } else if volume < 0.68 {
        Icon::Volume(1)
    } else {
        Icon::Volume(2)
    }
}

// ---- Queue side panel (virtual rows, drag reorder, remove) --------------------------------

fn queue_width(win_w: f32) -> f32 {
    if win_w < 900.0 { QUEUE_NARROW } else { QUEUE_WIDE }
}

fn queue_panel(m: &Media, width: f32) -> El<Media> {
    let header = row()
        .w_full()
        .h(TITLE)
        .pad_x(14.0)
        .gap(8.0)
        .align(Align::Center)
        .child(
            text("Queue")
                .font(TextRole::Headline)
                .color(token::LABEL)
                .role(Role::Heading)
                .label("Queue"),
        )
        .child(
            text(m.queue.len().to_string())
                .font(TextRole::Footnote)
                .color(token::SECONDARY)
                .grow(1.0),
        )
        .child(
            parts::tool(Icon::Add, "Add files to queue", |m: &mut Media| {
                m.pick_files(true);
            })
            .size(30.0),
        )
        .children((m.queue.len() > 1).then(|| {
            parts::tool(Icon::Delete, "Keep only current item", Media::clear_queue_others).size(30.0)
        }))
        .child(parts::tool(Icon::Close, "Close queue (Q)", Media::toggle_queue).size(30.0));

    let list = el::virtual_list("queue-list", m.queue.len(), QUEUE_ROW_H, |range| {
        range.map(|idx| queue_row(m, idx)).collect()
    })
    .w_full()
    .h(0.0)
    .grow(1.0)
    .pad_x(8.0)
    .pad_y(4.0);

    col()
        .key("queue-panel")
        .w(width)
        .h_full()
        .fill(parts::SIDE)
        .on_drop_files(|m: &mut Media, paths| m.open_paths(paths.to_vec(), true))
        .dropping(|e| e.border(2.0, token::ACCENT))
        .child(header)
        .child(list)
}

fn queue_row(m: &Media, index: usize) -> El<Media> {
    let track = &m.queue.items[index];
    let current = index == m.queue.current;
    let dragging = m.queue_drag.filter(|d| d.active);
    let is_dragged = dragging.is_some_and(|d| d.from == index);
    let drop_above = dragging.is_some_and(|d| d.over == index && d.from > index);
    let drop_below = dragging.is_some_and(|d| d.over == index && d.from < index);

    let sub = track.subtitle();
    let dur = track.duration.filter(|&d| d > 0.0).map(format_time);

    let glyph = if current {
        if m.playing { Icon::Play } else { Icon::Pause }
    } else if track.kind == Kind::Video {
        Icon::Video
    } else {
        Icon::Music
    };

    let mut item = row()
        .key(format!("queue-row/{index}"))
        .w_full()
        .h(QUEUE_ROW_H - 4.0)
        .pad_x(8.0)
        .gap(8.0)
        .align(Align::Center)
        .radius(8.0)
        .role(Role::ListItem)
        .label(track.title.clone())
        .selected(current)
        .opacity(if is_dragged { 0.45 } else { 1.0 })
        .cursor(if dragging.is_some() {
            Cursor::Grabbing
        } else {
            Cursor::Arrow
        })
        .on_pointer(move |m: &mut Media, e: &PointerEvent, tx: &mut Tx| {
            queue_row_pointer(m, index, e, tx)
        })
        .on_context_menu(move |m: &mut Media, x, y| {
            m.menu = Some(OpenMenu::QueueItem(index, x, y));
        })
        .child(
            icon(Icon::Grip)
                .size(14.0)
                .color(token::TERTIARY)
                .cursor(Cursor::Grab),
        )
        .child(
            icon(glyph)
                .size(15.0)
                .color(if current { token::ACCENT } else { token::SECONDARY }),
        )
        .child(
            col()
                .w(0.0)
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .child(
                    text(track.title.clone())
                        .font(if current {
                            TextRole::Headline
                        } else {
                            TextRole::Body
                        })
                        .color(if current { token::ACCENT } else { token::LABEL })
                        .w_full()
                        .min_w(0.0),
                )
                .children((!sub.is_empty()).then(|| {
                    text(sub)
                        .font(TextRole::Caption)
                        .color(token::SECONDARY)
                        .w_full()
                        .min_w(0.0)
                })),
        )
        .children(dur.map(|d| {
            text(d).font(TextRole::Caption).color(token::TERTIARY)
        }))
        .child(
            parts::tool(Icon::Close, "Remove from queue", move |m: &mut Media| {
                m.remove_queue_item(index);
            })
            .key(format!("queue-remove/{index}"))
            .size(26.0)
            .opacity(0.6)
            .hovered(|e| e.opacity(1.0).fill(token::FILL)),
        );

    if current {
        item = item.fill(parts::CHOSEN);
    } else {
        item = item.hovered(|e| e.fill(parts::HOVER));
    }

    let mut wrapper = col().w_full().h(QUEUE_ROW_H).justify(Justify::Center);
    if drop_above {
        wrapper = wrapper.child(el().w_full().h(2.0).radius(1.0).fill(token::ACCENT));
    }
    wrapper = wrapper.child(item);
    if drop_below {
        wrapper = wrapper.child(el().w_full().h(2.0).radius(1.0).fill(token::ACCENT));
    }
    wrapper
}

// ---- Pointer & wheel handlers -------------------------------------------------------------

fn stage_pointer(m: &mut Media, e: &PointerEvent, _tx: &mut Tx) -> bool {
    match e.phase {
        PointerPhase::Hover => {
            let changed = m.hud_hovered || !m.hud_awake || m.seek_hover.is_some();
            m.hud_hovered = false;
            m.seek_hover = None;
            if m.is_video_view() {
                m.wake_hud();
                return true;
            }
            changed
        }
        PointerPhase::Down if e.clicks == 2 => {
            if m.is_video_view() {
                m.toggle_fullscreen();
                return true;
            }
            false
        }
        PointerPhase::Down if e.clicks == 1 => {
            m.hud_focused = false;
            if m.menu.is_some() {
                m.menu = None;
                return true;
            }
            m.wake_hud();
            true
        }
        _ => false,
    }
}

fn hud_pointer(m: &mut Media, e: &PointerEvent, _tx: &mut Tx) -> bool {
    if e.phase == PointerPhase::Hover {
        let was = m.hud_hovered;
        m.hud_hovered = true;
        m.hud_awake = true;
        return !was;
    }
    false
}

fn stage_wheel(m: &mut Media, w: &WheelEvent, _tx: &mut Tx) -> bool {
    if m.queue.is_empty() {
        return false;
    }
    let notches = (w.delta / 120.0).clamp(-3.0, 3.0);
    if notches.abs() > 0.01 {
        m.step_volume(notches * 0.05);
        return true;
    }
    false
}

fn seek_pointer(m: &mut Media, e: &PointerEvent, tx: &mut Tx) -> bool {
    let w = e.size.0.max(1.0);
    let frac = (e.local.x / w).clamp(0.0, 1.0) as f64;
    match e.phase {
        PointerPhase::Hover => {
            m.hud_hovered = true;
            m.seek_hover = Some((frac, e.local.x));
            true
        }
        PointerPhase::Down | PointerPhase::Move => {
            tx.instant();
            m.hud_hovered = true;
            m.seeking = true;
            m.seek_hover = Some((frac, e.local.x));
            if m.duration > 0.0 {
                m.seek(frac * m.duration);
            }
            true
        }
        PointerPhase::Up | PointerPhase::Cancel => {
            m.seeking = false;
            if m.duration > 0.0 && e.phase == PointerPhase::Up {
                m.seek(frac * m.duration);
            }
            true
        }
    }
}

fn queue_row_pointer(m: &mut Media, index: usize, e: &PointerEvent, tx: &mut Tx) -> bool {
    match e.phase {
        PointerPhase::Down => {
            m.queue_drag = Some(QueueDrag {
                from: index,
                over: index,
                start_y: e.at.y,
                active: false,
            });
            false
        }
        PointerPhase::Move => {
            let Some(mut drag) = m.queue_drag else {
                return false;
            };
            let dy = e.at.y - drag.start_y;
            if !drag.active && dy.abs() < 6.0 {
                return false;
            }
            tx.instant();
            drag.active = true;
            let shift = (dy / QUEUE_ROW_H).round() as isize;
            let last = m.queue.len().saturating_sub(1) as isize;
            drag.over = (drag.from as isize + shift).clamp(0, last) as usize;
            let changed = m.queue_drag.is_none_or(|old| !old.active || old.over != drag.over);
            m.queue_drag = Some(drag);
            changed
        }
        PointerPhase::Up => {
            let Some(drag) = m.queue_drag.take() else {
                return false;
            };
            if drag.active {
                if drag.from != drag.over {
                    m.move_queue_item(drag.from, drag.over);
                }
            } else {
                m.play_index(index);
            }
            true
        }
        PointerPhase::Cancel => m.queue_drag.take().is_some(),
        PointerPhase::Hover => false,
    }
}

// ---- Menus & toasts -----------------------------------------------------------------------

fn active_menu(m: &Media) -> Option<el::Overlay<Media>> {
    let menu = m.menu.as_ref()?;
    Some(match *menu {
        OpenMenu::Speed => {
            let mut build = Menu::new().section("Playback speed");
            for &s in SPEEDS {
                let selected = (m.speed - s).abs() < 0.05;
                let label = if (s - 1.0).abs() < 0.05 {
                    "Normal (1×)".into()
                } else {
                    format_speed(s)
                };
                build = build.item(
                    MenuItem::new(label)
                        .radio(selected)
                        .on_press(move |m: &mut Media| m.set_speed(s)),
                );
            }
            build
                .on_dismiss(|m| m.menu = None)
                .overlay()
                .anchor("speed-btn")
                .side(Side::Top)
        }
        OpenMenu::Subtitles => {
            let mut build = Menu::new().section("Subtitles").item(
                MenuItem::new("Off")
                    .radio(m.active_subtitle.is_none())
                    .on_press(|m: &mut Media| m.select_subtitle(None)),
            );
            for (i, sub) in m.subtitles.iter().enumerate() {
                build = build.item(
                    MenuItem::new(sub.label.clone())
                        .radio(m.active_subtitle == Some(i))
                        .on_press(move |m: &mut Media| m.select_subtitle(Some(i))),
                );
            }
            build = build.separator().item(
                MenuItem::new("Load subtitle file…")
                    .icon(Icon::Folder)
                    .on_press(Media::pick_subtitle),
            );
            build
                .on_dismiss(|m| m.menu = None)
                .overlay()
                .anchor("subtitles-btn")
                .side(Side::Top)
        }
        OpenMenu::AudioTracks => {
            let mut build = Menu::new().section("Audio track");
            for track in &m.audio_tracks {
                let idx = track.stream_index;
                build = build.item(
                    MenuItem::new(track.label.clone())
                        .radio(track.selected)
                        .on_press(move |m: &mut Media| m.select_audio_track(idx)),
                );
            }
            build
                .on_dismiss(|m| m.menu = None)
                .overlay()
                .anchor("audio-tracks-btn")
                .side(Side::Top)
        }
        OpenMenu::StageContext(x, y) => {
            let path = m.queue.current_track().map(|t| t.path.clone());
            let mut build = Menu::new()
                .item(
                    MenuItem::new(if m.playing { "Pause" } else { "Play" })
                        .icon(if m.playing { Icon::Pause } else { Icon::Play })
                        .shortcut("Space")
                        .on_press(Media::toggle_play),
                )
                .item(
                    MenuItem::new("Previous")
                        .icon(Icon::Previous)
                        .shortcut("P")
                        .disabled(!m.queue.has_prev() && m.position <= 3.0)
                        .on_press(Media::prev_track),
                )
                .item(
                    MenuItem::new("Next")
                        .icon(Icon::Next)
                        .shortcut("N")
                        .disabled(!m.queue.has_next())
                        .on_press(|m: &mut Media| m.next_track(true)),
                )
                .separator();
            if m.is_video_view() {
                build = build
                    .item(
                        MenuItem::new(if m.window.is_fullscreen() {
                            "Leave full screen"
                        } else {
                            "Full screen"
                        })
                        .icon(app_icons::FULL_SCREEN)
                        .shortcut("F")
                        .on_press(Media::toggle_fullscreen),
                    )
                    .item(
                        MenuItem::new("Load subtitle file…")
                            .icon(icons::CAPTIONS)
                            .on_press(Media::pick_subtitle),
                    );
            }
            build = build
                .item(
                    MenuItem::new(if m.pip {
                        "Exit picture-in-picture"
                    } else {
                        "Picture-in-picture"
                    })
                    .icon(icons::PIP)
                    .shortcut("I")
                    .on_press(Media::toggle_pip),
                )
                .item(
                    MenuItem::new(if m.show_queue { "Hide queue" } else { "Show queue" })
                        .icon(icons::QUEUE)
                        .shortcut("Q")
                        .on_press(Media::toggle_queue),
                )
                .separator()
                .item(
                    MenuItem::new("Open files…")
                        .icon(Icon::Folder)
                        .shortcut("Ctrl+O")
                        .on_press(|m: &mut Media| m.pick_files(false)),
                );
            if let Some(path) = path {
                build = build.item(
                    MenuItem::new("Show in folder")
                        .icon(Icon::External)
                        .on_press(move |m: &mut Media| m.reveal(path.clone())),
                );
            }
            build.on_dismiss(|m| m.menu = None).overlay().at(x, y)
        }
        OpenMenu::QueueItem(index, x, y) => {
            let path = m.queue.items.get(index).map(|t| t.path.clone());
            let len = m.queue.len();
            let mut build = Menu::new()
                .item(
                    MenuItem::new("Play")
                        .icon(Icon::Play)
                        .on_press(move |m: &mut Media| m.play_index(index)),
                )
                .item(
                    MenuItem::new("Move up")
                        .icon(Icon::ArrowUp)
                        .disabled(index == 0)
                        .on_press(move |m: &mut Media| {
                            if index > 0 {
                                m.move_queue_item(index, index - 1);
                            }
                        }),
                )
                .item(
                    MenuItem::new("Move down")
                        .icon(Icon::ArrowDown)
                        .disabled(index + 1 >= len)
                        .on_press(move |m: &mut Media| m.move_queue_item(index, index + 1)),
                )
                .separator();
            if let Some(path) = path {
                build = build.item(
                    MenuItem::new("Show in folder")
                        .icon(Icon::Folder)
                        .on_press(move |m: &mut Media| m.reveal(path.clone())),
                );
            }
            build = build.item(
                MenuItem::new("Remove from queue")
                    .icon(Icon::Delete)
                    .on_press(move |m: &mut Media| m.remove_queue_item(index)),
            );
            build.on_dismiss(|m| m.menu = None).overlay().at(x, y)
        }
        OpenMenu::RecentItem(index, x, y) => {
            let path = m.store.recent.get(index).map(|r| r.path.clone());
            let mut build = Menu::new().item(
                MenuItem::new("Play")
                    .icon(Icon::Play)
                    .on_press(move |m: &mut Media| m.open_recent(index)),
            );
            if let Some(path) = path {
                let del_path = path.clone();
                build = build
                    .item(
                        MenuItem::new("Show in folder")
                            .icon(Icon::Folder)
                            .on_press(move |m: &mut Media| m.reveal(path.clone())),
                    )
                    .separator()
                    .item(
                        MenuItem::new("Remove from recent")
                            .icon(Icon::Delete)
                            .on_press(move |m: &mut Media| {
                                m.store.remove_recent(&del_path);
                                if !m.fixture_mode {
                                    m.store.save();
                                }
                            }),
                    );
            }
            build.on_dismiss(|m| m.menu = None).overlay().at(x, y)
        }
    })
}

fn toasts(m: &Media) -> Toaster<Media> {
    m.notes.iter().fold(Toaster::new(), |stack, note| {
        let id = note.id;
        stack.child(
            Toast::new(format!("toast/{id}"), note.text.clone())
                .icon(note.icon)
                .timeout(Duration::from_secs(3), move |m: &mut Media| {
                    m.dismiss_toast(id);
                }),
        )
    })
}
