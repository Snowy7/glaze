//! Shared native view for the Steam and Epic Games widgets (`steam` and `epic`).
//!
//! Layouts adapt smoothly to the widget box:
//! - **Small** (`w < 235 DIP`): the last/running game's cover art filling the tile, frosted
//!   translucent bottom shelf with guaranteed >=4.5:1 contrast, name, status and Play.
//! - **Medium** (`w >= 235, h < 245 DIP`): "Continue" — hero card for the last game beside up
//!   to three recent games.
//! - **Large** (`w >= 235, h >= 245 DIP`): scrollable cover grid with running/updating status
//!   and playtime.
//! - **Epic "Free this week"**: face option (`variant = "free"`), and shown automatically when
//!   Epic is installed with no installed games.

use super::Ctx;
use crate::integrations::games::{
    ArtKey, FREE_GAME, GET_LAUNCHER, LAUNCH_GAME, OPEN_STORE, REFRESH_FREE, pick_art,
};
use crate::widgets::model::{Model, Widget};
use glaze_integrations::games::{
    FreeGame, Game, Platform, Snapshot, epic::format_free_end, format_playtime,
};
use glaze_integrations::{Availability, Data};
use glaze_ui::icons::{Icon, IconPath};
use glaze_ui::{
    Align, ButtonKind, HitId, Image, Insets, Op, Palette, Rect, Rgba, Role, Scheme, TextRole, Theme,
};
use std::sync::Arc;

/// Lucide `gamepad-2` outline on a 24-unit grid.
static GAMEPAD: IconPath = IconPath {
    name: "gamepad-2",
    d: "M6 11h4M8 9v4M15 12h.01M18 10h.01M17.32 5H6.68a4 4 0 0 0-3.978 3.59c-.006.052-.01.101-.017.152C2.604 9.416 2 14.456 2 16a3 3 0 0 0 3 3c1 0 1.5-.5 2-1l1.414-1.414A2 2 0 0 1 9.828 16h4.344a2 2 0 0 1 1.414.586L17 18c.5.5 1 1 2 1a3 3 0 0 0 3-3c0-1.545-.604-6.584-.685-7.258-.007-.05-.011-.1-.017-.151A4 4 0 0 0 17.32 5z",
};

/// Lucide `gift` outline on a 24-unit grid (used for Epic's weekly free games).
static GIFT: IconPath = IconPath {
    name: "gift",
    d: "M20 12v10H4V12M2 7h20v5H2zM12 22V7M12 7H7.5a2.5 2.5 0 0 1 0-5C11 2 12 7 12 7zM12 7h4.5a2.5 2.5 0 0 0 0-5C13 2 12 7 12 7z",
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum SizeMode {
    Small,
    Medium,
    Large,
}

fn size_mode(rect: Rect, scale: f32) -> SizeMode {
    let w = rect.width() / scale;
    let h = rect.height() / scale;
    if w < 235.0 {
        SizeMode::Small
    } else if h < 245.0 {
        SizeMode::Medium
    } else {
        SizeMode::Large
    }
}

fn platform_of(kind: Widget) -> Platform {
    match kind {
        Widget::Epic => Platform::Epic,
        _ => Platform::Steam,
    }
}

fn platform_name(platform: Platform) -> &'static str {
    match platform {
        Platform::Steam => "Steam",
        Platform::Epic => "Epic Games",
    }
}

/// Computes the exact cover-art keys currently needed by `widget` at `rect`/`scale`, so
/// `integrations::games::sync` decodes them off the UI thread at the drawn size.
pub fn needed_art(widget: &Model, snapshot: &Snapshot, rect: Rect, scale: f32) -> Vec<ArtKey> {
    let platform = platform_of(widget.kind);
    let mode = size_mode(rect, scale);
    let pad = ((rect.width().min(rect.height()) / scale * 0.09).clamp(12.0, 20.0) * scale).round();
    let body = rect.inflate(-pad);

    if platform == Platform::Epic
        && (widget.str("variant", "library") == "free"
            || (snapshot.epic.installed && snapshot.epic.games.is_empty()))
    {
        return needed_free_art(&snapshot.epic.free_games, rect, body, scale, mode);
    }

    let games = match platform {
        Platform::Steam => &snapshot.steam.games,
        Platform::Epic => &snapshot.epic.games,
    };
    if games.is_empty() {
        return Vec::new();
    }

    let mut out = Vec::new();
    match mode {
        SizeMode::Small => {
            if let Some(src) = pick_art(
                games[0].cover_art.as_ref(),
                games[0].wide_art.as_ref(),
                rect.width(),
                rect.height(),
            ) {
                out.push(ArtKey::quantized(src, rect.width(), rect.height()));
            }
        }
        SizeMode::Medium => {
            let hero_w = if games.len() == 1 {
                body.width()
            } else {
                (body.width() * 0.42).round()
            };
            let hero_h = body.height();
            if let Some(src) = pick_art(
                games[0].cover_art.as_ref(),
                games[0].wide_art.as_ref(),
                hero_w,
                hero_h,
            ) {
                out.push(ArtKey::quantized(src, hero_w, hero_h));
            }
            let thumb = (30.0 * scale).round();
            for g in games.iter().skip(1).take(3) {
                if let Some(src) = pick_art(g.cover_art.as_ref(), g.wide_art.as_ref(), thumb, thumb)
                {
                    out.push(ArtKey::quantized(src, thumb, thumb));
                }
            }
        }
        SizeMode::Large => {
            let (cols, card_w, art_h, card_h, gap) = grid_metrics(body, scale);
            let row_stride = card_h + gap;
            let scroll = widget.scroll.max(0.0) * scale;
            let first_row = (scroll / row_stride).floor().max(0.0) as usize;
            let visible_rows = ((body.height() / row_stride).ceil() as usize).max(1) + 2;
            let start = first_row.saturating_mul(cols);
            let end = (first_row + visible_rows)
                .saturating_mul(cols)
                .min(games.len());
            for g in &games[start..end] {
                if let Some(src) = pick_art(g.cover_art.as_ref(), g.wide_art.as_ref(), card_w, art_h)
                {
                    out.push(ArtKey::quantized(src, card_w, art_h));
                }
            }
        }
    }
    out
}

fn needed_free_art(
    free: &[FreeGame],
    rect: Rect,
    body: Rect,
    scale: f32,
    mode: SizeMode,
) -> Vec<ArtKey> {
    if free.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    match mode {
        SizeMode::Small => {
            if let Some(src) = pick_art(
                free[0].cover_art.as_ref(),
                free[0].wide_art.as_ref(),
                rect.width(),
                rect.height(),
            ) {
                out.push(ArtKey::quantized(src, rect.width(), rect.height()));
            }
        }
        SizeMode::Medium => {
            let count = free.len().min(2);
            let w = body.width() / count as f32;
            let h = body.height();
            for g in free.iter().take(count) {
                if let Some(src) = pick_art(g.cover_art.as_ref(), g.wide_art.as_ref(), w, h) {
                    out.push(ArtKey::quantized(src, w, h));
                }
            }
        }
        SizeMode::Large => {
            let w = (body.width() * 0.45).max(120.0 * scale);
            let h = (88.0 * scale).round();
            for g in free.iter().take(8) {
                if let Some(src) = pick_art(g.cover_art.as_ref(), g.wide_art.as_ref(), w, h) {
                    out.push(ArtKey::quantized(src, w, h));
                }
            }
        }
    }
    out
}

pub fn draw(c: &mut Ctx, body: Rect) {
    let platform = platform_of(c.m.kind);
    let Some(Data::Games(snapshot)) = c.m.integration.snapshot.data.as_ref() else {
        if matches!(c.m.integration.snapshot.availability, Availability::Unavailable(_))
            && c.m.paused.is_none()
        {
            return draw_not_installed(c, body, platform);
        }
        return c.waiting(
            body,
            Icon::Path(&GAMEPAD),
            platform_name(platform),
            Some("Reading your library…"),
        );
    };

    if platform == Platform::Epic {
        let face = c.m.str("variant", "library");
        if face == "free" {
            return draw_epic_free(c, body, snapshot);
        }
        if !snapshot.epic.installed {
            return draw_not_installed(c, body, Platform::Epic);
        }
        if snapshot.epic.games.is_empty() {
            return draw_epic_free(c, body, snapshot);
        }
        draw_library(c, body, Platform::Epic, &snapshot.epic.games);
    } else {
        if !snapshot.steam.installed {
            return draw_not_installed(c, body, Platform::Steam);
        }
        if snapshot.steam.games.is_empty() {
            return draw_empty_library(c, body, Platform::Steam);
        }
        draw_library(c, body, Platform::Steam, &snapshot.steam.games);
    }
}

/// Launcher not installed: one calm line and a link to get it.
fn draw_not_installed(c: &mut Ctx, body: Rect, platform: Platform) {
    let color = c.color();
    let mode = size_mode(c.rect, c.s());
    let (title, cta) = match platform {
        Platform::Steam => ("Steam isn't installed", "Get Steam"),
        Platform::Epic => ("Epic Games isn't installed", "Get Epic Games"),
    };
    let rest = if mode != SizeMode::Small && body.height() >= c.px(130.0) {
        c.header(body, Icon::Path(&GAMEPAD), platform_name(platform))
    } else {
        body
    };
    let show_icon = rest.height() >= c.px(110.0);
    let icon_h = if show_icon { c.px(26.0) + c.px(6.0) } else { 0.0 };
    let role = if mode == SizeMode::Small {
        TextRole::Callout
    } else {
        TextRole::Headline
    };
    let style = c.f.font(role);
    let line_h = c.f.line(role);
    let lines = c.f.text.lines(title, &style, rest.width(), 2);
    let btn_h = c.px(if rest.height() < c.px(92.0) { 26.0 } else { 30.0 });
    let gap = c.px(8.0);
    let total = icon_h + lines.len() as f32 * line_h + gap + btn_h;
    let mut y = (rest.top + ((rest.height() - total) / 2.0).max(0.0)).round();
    if show_icon {
        c.icon(
            Rect::new(rest.left, y, rest.width(), c.px(26.0)),
            Icon::Path(&GAMEPAD),
            24.0,
            color.tertiary,
        );
        y += icon_h;
    }
    for line in &lines {
        c.styled(
            Rect::new(rest.left, y, rest.width(), line_h),
            line,
            &style,
            color.secondary,
            Align::Center,
            Align::Center,
        );
        y += line_h;
    }
    y += gap;
    let short_cta = if rest.width() < c.px(130.0) {
        match platform {
            Platform::Steam => "Get Steam",
            Platform::Epic => "Get Epic",
        }
    } else {
        cta
    };
    let (bw, _) = c.f.button_size(short_cta, rest.width() >= c.px(135.0));
    let bw = bw.min(rest.width());
    let btn = Rect::new(
        rest.left + ((rest.width() - bw) / 2.0).round(),
        y.min(rest.bottom - btn_h).max(rest.top),
        bw,
        btn_h,
    );
    let icon = (rest.width() >= c.px(135.0)).then_some(Icon::External);
    c.f.button(GET_LAUNCHER, btn, short_cta, icon, ButtonKind::Tinted, true);
}

fn draw_empty_library(c: &mut Ctx, body: Rect, platform: Platform) {
    let rest = if size_mode(c.rect, c.s()) != SizeMode::Small && body.height() >= c.px(130.0) {
        c.header(body, Icon::Path(&GAMEPAD), platform_name(platform))
    } else {
        body
    };
    let detail = match platform {
        Platform::Steam => "Installed games appear here automatically",
        Platform::Epic => "Installed Epic games appear here automatically",
    };
    c.empty(
        rest,
        Some(Icon::Path(&GAMEPAD)),
        "No games installed",
        (rest.height() >= c.px(95.0)).then_some(detail),
    );
}

fn draw_library(c: &mut Ctx, body: Rect, platform: Platform, games: &[Game]) {
    match size_mode(c.rect, c.s()) {
        SizeMode::Small => draw_small_game(c, &games[0], 0),
        SizeMode::Medium => draw_medium_continue(c, body, platform, games),
        SizeMode::Large => draw_large_grid(c, body, platform, games),
    }
}

/// Small: the last game's cover art filling the tile, name, status and Play.
fn draw_small_game(c: &mut Ctx, game: &Game, index: usize) {
    let rect = c.rect;
    let radius = super::plate_radius(c.m, rect, c.s());
    let art = game_art(c.m, game, rect.width(), rect.height());
    draw_hero_card(c, rect, radius, game, index, art, true);
}

/// Medium: "Continue" with the last game hero card on the left and up to three recents on the right.
fn draw_medium_continue(c: &mut Ctx, body: Rect, platform: Platform, games: &[Game]) {
    let color = c.color();
    let h_dip = c.rect.height() / c.s();
    let content = if h_dip >= 152.0 {
        let (head, rest) = body.take_top(c.f.line(TextRole::Subheadline), c.px(8.0));
        let (glyph, label_area) = head.take_left(c.px(16.0), c.px(6.0));
        c.icon(glyph, Icon::Path(&GAMEPAD), 14.0, color.accent);
        let badge = medium_header_status(platform, games);
        let style = c.f.font(TextRole::Caption);
        let bw = c.f.text.measure(&badge, &style).0.min(label_area.width() * 0.48);
        let (right, left) = label_area.take_right(bw + c.px(4.0), c.px(6.0));
        c.text(left, "Continue", TextRole::Subheadline, color.secondary, Align::Start);
        c.text(right, &badge, TextRole::Caption, color.tertiary, Align::End);
        rest
    } else {
        body
    };

    let card_r = c.inner_radius().min(c.px(14.0));
    if games.len() == 1 {
        let art = game_art(c.m, &games[0], content.width(), content.height());
        draw_hero_card(c, content, card_r, &games[0], 0, art, false);
        return;
    }

    let gap = c.px(10.0);
    let max_hero = (content.width() - gap - c.px(100.0)).max(c.px(72.0)).min(content.width() * 0.5);
    let hero_w = (content.width() * 0.42).min(max_hero).max(c.px(72.0).min(content.width() * 0.45)).round();
    let (hero_rect, recents_rect) = content.take_left(hero_w, gap);
    let hero_art = game_art(c.m, &games[0], hero_rect.width(), hero_rect.height());
    draw_hero_card(c, hero_rect, card_r, &games[0], 0, hero_art, false);

    // Up to 3 recent games stacked neatly on the right.
    let recents = &games[1..games.len().min(4)];
    let row_gap = c.px(4.0);
    let min_row = c.px(28.0);
    let max_fit = ((recents_rect.height() + row_gap) / (min_row + row_gap))
        .floor()
        .max(1.0) as usize;
    let shown = recents.len().min(max_fit);
    let row_h = ((recents_rect.height() - row_gap * (shown - 1) as f32) / shown as f32).floor();
    let row_r = card_r.min(c.px(10.0));
    let thumb = (row_h - c.px(10.0))
        .min(c.px(32.0))
        .max(c.px(18.0))
        .min((row_h - c.px(4.0)).max(c.px(12.0)))
        .round();
    let show_meta = row_h >= c.px(36.0);

    for (i, game) in recents.iter().take(shown).enumerate() {
        let y = recents_rect.top + i as f32 * (row_h + row_gap);
        let row = Rect::new(recents_rect.left, y, recents_rect.width(), row_h);
        let hit_id = LAUNCH_GAME + (i + 1) as u32;
        c.f.fill(row, row_r, color.card);
        c.control(hit_id, row, row_r, Role::Button, &format!("Play {}", game.name), None);

        let inner = row.inset(Insets::xy(c.px(6.0), c.px(4.0)));
        let (thumb_slot, text_area) = inner.take_left(thumb, c.px(7.0));
        let thumb_rect = thumb_slot.place(thumb, thumb, Align::Start, Align::Center);
        let thumb_r = (thumb * 0.22).clamp(c.px(4.0), c.px(7.0));
        if let Some(img) = game_art(c.m, game, thumb, thumb) {
            draw_cover_rounded(c, thumb_rect, thumb_r, &img);
        } else {
            draw_monogram_box(c, thumb_rect, thumb_r, &game.name);
        }

        let show_icon = text_area.width() >= c.px(86.0);
        let (play_slot, text_slot) = if show_icon {
            text_area.take_right(c.px(16.0), c.px(4.0))
        } else {
            (Rect::default(), text_area)
        };
        if !play_slot.is_empty() {
            if game.running {
                let dot = c.px(7.0);
                let d = play_slot.place(dot, dot, Align::Center, Align::Center);
                c.f.fill(d, dot / 2.0, color.success);
            } else if game.update.is_some() {
                c.icon(play_slot, Icon::Download, 12.0, color.secondary);
            } else {
                c.icon(play_slot, Icon::Play, 11.0, color.tertiary);
            }
        }

        let name_role = if row_h >= c.px(44.0) && text_slot.width() >= c.px(120.0) {
            TextRole::Callout
        } else {
            TextRole::Footnote
        };
        if show_meta {
            let meta = compact_meta_text(game, text_slot.width() < c.px(95.0));
            if !meta.is_empty() {
                let name_h = c.f.line(name_role);
                let meta_h = c.f.line(TextRole::Caption);
                let block = name_h + meta_h;
                let top = text_slot.top + ((text_slot.height() - block) / 2.0).max(0.0).round();
                title_text(
                    c,
                    Rect::new(text_slot.left, top, text_slot.width(), name_h),
                    &game.name,
                    name_role,
                    color.label,
                );
                c.text(
                    Rect::new(text_slot.left, top + name_h, text_slot.width(), meta_h),
                    &meta,
                    TextRole::Caption,
                    color.secondary,
                    Align::Start,
                );
                continue;
            }
        }
        title_text(c, text_slot, &game.name, name_role, color.label);
    }
}

fn medium_header_status(platform: Platform, games: &[Game]) -> String {
    if let Some(running) = games.iter().find(|g| g.running) {
        return format!("Playing · {}", running.name);
    }
    if let Some(updating) = games.iter().find(|g| g.update.is_some()) {
        return updating
            .update
            .as_ref()
            .map(|u| u.label.clone())
            .unwrap_or_else(|| "Updating".into());
    }
    platform_name(platform).into()
}

/// Large: scrollable cover grid with running/updating status and playtime.
fn draw_large_grid(c: &mut Ctx, body: Rect, platform: Platform, games: &[Game]) {
    let color = c.color();
    let (head, viewport) = body.take_top(c.f.line(TextRole::Subheadline), c.px(10.0));
    let (glyph, label_area) = head.take_left(c.px(16.0), c.px(6.0));
    c.icon(glyph, Icon::Path(&GAMEPAD), 14.0, color.accent);

    let summary = if let Some(running) = games.iter().find(|g| g.running) {
        format!("Playing · {}", running.name)
    } else if let Some(updating) = games.iter().find(|g| g.update.is_some()) {
        let count = games.iter().filter(|g| g.update.is_some()).count();
        if count == 1 {
            updating
                .update
                .as_ref()
                .map(|u| format!("{} · {}", updating.name, u.label))
                .unwrap_or_else(|| "Updating".into())
        } else {
            format!("{count} updating")
        }
    } else {
        let plural = if games.len() == 1 { "" } else { "s" };
        format!("{} game{plural}", games.len())
    };
    let cap_style = c.f.font(TextRole::Caption);
    let sw = c.f.text.measure(&summary, &cap_style).0.min(label_area.width() * 0.58);
    let (right, left) = label_area.take_right(sw + c.px(4.0), c.px(6.0));
    c.text(left, platform_name(platform), TextRole::Subheadline, color.secondary, Align::Start);
    c.text(right, &summary, TextRole::Caption, color.tertiary, Align::End);

    let (cols, card_w, art_h, card_h, gap) = grid_metrics(viewport, c.s());
    let rows = games.len().div_ceil(cols);
    let total_h = rows as f32 * card_h + rows.saturating_sub(1) as f32 * gap;
    let card_r = c.inner_radius().min(c.px(12.0));
    let dark = dark_scrim_palette(c);

    c.scroll(viewport, total_h, |c, top| {
        let title_h = c.f.line(TextRole::Footnote);
        let meta_h = c.f.line(TextRole::Caption);
        let pad_x = c.px(7.0);
        let pad_y = c.px(6.0);

        for (i, game) in games.iter().enumerate() {
            let col = i % cols;
            let row = i / cols;
            let x = viewport.left + col as f32 * (card_w + gap);
            let y = top + row as f32 * (card_h + gap);
            let card = Rect::new(x, y, card_w, card_h);
            // Skip cards completely outside the scroll viewport for cheap large libraries.
            if card.bottom < viewport.top - card_h || card.top > viewport.bottom + card_h {
                continue;
            }
            let hit_id = LAUNCH_GAME + i as u32;
            c.f.fill(card, card_r, color.card);
            c.control(
                hit_id,
                card,
                card_r,
                Role::Button,
                &if game.running {
                    format!("{} (Playing)", game.name)
                } else {
                    format!("Play {}", game.name)
                },
                None,
            );

            let art_rect = Rect::new(card.left, card.top, card.width(), art_h);
            let art = game_art(c.m, game, art_rect.width(), art_rect.height());
            if let Some(img) = art {
                // Clip cover cleanly to the card's rounded top corners.
                let mut ops = Vec::new();
                ops.push(cover_image_op(art_rect, &img, 1.0));
                if let Some(upd) = &game.update {
                    push_progress_bar_ops(&mut ops, art_rect, upd.fraction(), c.s(), dark.accent, dark.surface);
                }
                c.f.push(Op::RoundedClipped {
                    rect: art_rect,
                    radius: card_r,
                    ops: ops.into(),
                });
                if game.running {
                    draw_art_status_pill(c, art_rect, "Playing", dark.success, &dark);
                } else if let Some(upd) = &game.update {
                    draw_art_status_pill(c, art_rect, &short_update_pill(upd), dark.accent, &dark);
                }
            } else {
                draw_calm_art_placeholder(c, art_rect, card_r, &game.name);
                if let Some(upd) = &game.update
                    && let Some(frac) = upd.fraction()
                {
                    let bar = Rect::new(
                        art_rect.left + c.px(8.0),
                        art_rect.bottom - c.px(8.0),
                        art_rect.width() - c.px(16.0),
                        c.px(3.5),
                    );
                    c.f.progress(bar, frac, Some(color.accent));
                }
                if game.running {
                    draw_plain_status_pill(c, art_rect, "Playing", color.success);
                } else if let Some(upd) = &game.update {
                    draw_plain_status_pill(c, art_rect, &short_update_pill(upd), color.accent);
                }
            }

            let caption_top = art_rect.bottom + pad_y;
            let text_w = (card.width() - 2.0 * pad_x).max(0.0);
            title_text(
                c,
                Rect::new(card.left + pad_x, caption_top, text_w, title_h),
                &game.name,
                TextRole::Footnote,
                color.label,
            );
            let meta = card_caption_text(game);
            let meta_text = if meta.is_empty() { "Ready" } else { meta.as_str() };
            c.text(
                Rect::new(card.left + pad_x, caption_top + title_h, text_w, meta_h),
                meta_text,
                TextRole::Caption,
                color.secondary,
                Align::Start,
            );
        }
    });
}

fn grid_metrics(viewport: Rect, scale: f32) -> (usize, f32, f32, f32, f32) {
    let gap = (10.0 * scale).round();
    let width_dip = viewport.width() / scale;
    let cols = ((width_dip + 10.0) / 118.0).floor().clamp(2.0, 5.0) as usize;
    let card_w = ((viewport.width() - gap * (cols - 1) as f32) / cols as f32)
        .floor()
        .max(60.0 * scale);
    let art_h = (card_w * 1.05).clamp(64.0 * scale, 150.0 * scale).round();
    // Title line + caption line + vertical padding.
    let caption_h = (42.0 * scale).round();
    let card_h = art_h + caption_h;
    (cols, card_w, art_h, card_h, gap)
}

/// Draws a full-bleed cover card (Small tile or Medium Hero) with a frosted translucent bottom
/// shelf over cover art (>=4.5:1 contrast over any artwork, no gradient sticker) or a calm
/// theme-native tile when artwork is missing.
fn draw_hero_card(
    c: &mut Ctx,
    rect: Rect,
    radius: f32,
    game: &Game,
    index: usize,
    art: Option<Arc<Image>>,
    full_widget: bool,
) {
    let hit_id = LAUNCH_GAME + index as u32;
    let color = c.color();
    let compact = rect.width() / c.s() < 165.0 || rect.height() / c.s() < 135.0;
    let label = if game.running {
        format!("{} (Playing)", game.name)
    } else {
        format!("Play {}", game.name)
    };

    if let Some(img) = art {
        let dark = dark_scrim_palette(c);
        let pad_x = c.px(if compact { 9.0 } else { 12.0 });
        let pad_y = c.px(if compact { 7.0 } else { 9.0 });
        let title_role = if compact {
            TextRole::Callout
        } else {
            TextRole::Headline
        };
        let title_h = c.f.line(title_role);
        let meta = card_caption_text(game);
        let show_meta = !meta.is_empty() && rect.height() >= c.px(110.0);
        let meta_h = if show_meta { c.f.line(TextRole::Caption) } else { 0.0 };
        let bar_h = if game.update.as_ref().and_then(|u| u.fraction()).is_some() {
            c.px(3.5)
        } else {
            0.0
        };
        let shelf_h = (title_h + meta_h + 2.0 * pad_y + bar_h)
            .max(c.px(if compact { 44.0 } else { 52.0 }))
            .min(rect.height() * 0.56)
            .round();
        let shelf = Rect::new(rect.left, rect.bottom - shelf_h, rect.width(), shelf_h);

        // Cover art + frosted shelf clipped cleanly to the card's rounded corners.
        let mut ops = Vec::with_capacity(6);
        ops.push(cover_image_op(rect, &img, 1.0));
        ops.push(Op::BackdropBlur {
            rect: shelf,
            radius: 0.0,
            sigma: c.px(12.0),
            opacity: 1.0,
        });
        // Deep translucent charcoal from the dark kit surface: >=7.5:1 for white label text
        // and >=4.6:1 for secondary text even over pure white artwork.
        ops.push(Op::Fill {
            rect: shelf,
            radius: 0.0,
            color: dark.surface.with_alpha(0.78),
        });
        if let Some(upd) = &game.update
            && let Some(frac) = upd.fraction()
        {
            let bar = Rect::new(shelf.left, shelf.top, shelf.width(), c.px(3.0));
            ops.push(Op::Fill {
                rect: bar,
                radius: 0.0,
                color: dark.label.with_alpha(0.18),
            });
            ops.push(Op::Fill {
                rect: Rect::new(bar.left, bar.top, (bar.width() * frac).round(), bar.height()),
                radius: 0.0,
                color: dark.accent,
            });
        }
        c.f.push(Op::RoundedClipped {
            rect,
            radius,
            ops: ops.into(),
        });

        // Hover/press wash & hit on the card itself.
        card_control(c, hit_id, rect, radius, Role::Button, &label, full_widget);

        // Top-left status pill when running or updating.
        if game.running {
            draw_art_status_pill(c, rect, "Playing", dark.success, &dark);
        } else if let Some(upd) = &game.update {
            draw_art_status_pill(c, rect, &short_update_pill(upd), dark.accent, &dark);
        }

        // Shelf content: game title + meta on the left, circular Play disc on the right.
        let inner = Rect::new(
            shelf.left + pad_x,
            shelf.top + bar_h + pad_y,
            (shelf.width() - 2.0 * pad_x).max(0.0),
            (shelf.height() - bar_h - 2.0 * pad_y).max(0.0),
        );
        let btn_d = c.px(if compact { 26.0 } else { 30.0 });
        let (btn_slot, text_area) = if !game.running && inner.width() >= c.px(88.0) {
            inner.take_right(btn_d, c.px(8.0))
        } else {
            (Rect::default(), inner)
        };
        if !btn_slot.is_empty() {
            let disc = btn_slot.place(btn_d, btn_d, Align::Center, Align::Center);
            c.f.fill(disc, btn_d / 2.0, dark.label);
            c.icon(disc, Icon::Play, if compact { 11.0 } else { 13.0 }, dark.surface.with_alpha(1.0));
        }

        let block_h = title_h + meta_h;
        let ty = text_area.top + ((text_area.height() - block_h) / 2.0).max(0.0).round();
        title_text(
            c,
            Rect::new(text_area.left, ty, text_area.width(), title_h),
            &game.name,
            title_role,
            dark.label,
        );
        if show_meta {
            c.text(
                Rect::new(text_area.left, ty + title_h, text_area.width(), meta_h),
                &meta,
                TextRole::Caption,
                dark.label.with_alpha(0.84),
                Align::Start,
            );
        }
    } else {
        // Art missing: calm theme-native tile with the name, no broken image.
        if !full_widget {
            c.f.fill(rect, radius, color.card);
        }
        card_control(c, hit_id, rect, radius, Role::Button, &label, full_widget);
        let inset = c.px(if compact { 10.0 } else { 14.0 });
        let inner = rect.inset(Insets::all(inset));

        // Top row: quiet icon + optional status pill.
        let top_h = c.px(22.0);
        let (top_row, rest) = inner.take_top(top_h, c.px(6.0));
        let (icon_box, status_area) = top_row.take_left(c.px(20.0), c.px(6.0));
        c.icon(icon_box, Icon::Path(&GAMEPAD), 18.0, color.tertiary);
        if game.running {
            draw_inline_status(c, status_area, "Playing", color.success);
        } else if let Some(upd) = &game.update {
            draw_inline_status(c, status_area, &short_update_pill(upd), color.accent);
        }

        // Bottom action row: Play pill (or Playing label) + optional playtime.
        let action_h = c.px(if compact { 26.0 } else { 30.0 });
        let (bottom_row, mid) = rest.take_bottom(action_h, c.px(6.0));
        if let Some(upd) = &game.update
            && let Some(frac) = upd.fraction()
            && mid.height() >= c.px(32.0)
        {
            let (bar_slot, text_mid) = mid.take_bottom(c.px(6.0), c.px(6.0));
            let bar = Rect::new(bar_slot.left, bar_slot.center().y - c.px(2.0), bar_slot.width(), c.px(4.0));
            c.f.progress(bar, frac, Some(color.accent));
            draw_calm_title_block(c, text_mid, game, compact);
        } else {
            draw_calm_title_block(c, mid, game, compact);
        }

        if game.running {
            let dot = c.px(7.0);
            let (dot_r, txt_r) = bottom_row.take_left(dot, c.px(6.0));
            c.f.fill(dot_r.place(dot, dot, Align::Center, Align::Center), dot / 2.0, color.success);
            c.text(txt_r, "Playing", TextRole::Callout, color.label, Align::Start);
        } else {
            let style = c.f.font(TextRole::Footnote);
            let (tw, _) = c.f.text.measure("Play", &style);
            let icon_w = c.px(11.0);
            let icon_gap = c.px(5.0);
            let content_w = icon_w + icon_gap + tw;
            let bw = (content_w + c.px(22.0)).min(bottom_row.width()).round();
            let pill = Rect::new(bottom_row.left, bottom_row.top, bw, action_h);
            c.f.fill(pill, action_h / 2.0, color.accent);
            let group = pill.place(content_w.min(bw - c.px(8.0)), action_h, Align::Center, Align::Center);
            let (ico, lbl) = group.take_left(icon_w, icon_gap);
            c.icon(ico, Icon::Play, 11.0, color.on_accent);
            c.text(lbl, "Play", TextRole::Footnote, color.on_accent, Align::Start);
        }
    }
}

fn draw_calm_title_block(c: &mut Ctx, area: Rect, game: &Game, compact: bool) {
    let color = c.color();
    let role = if compact {
        TextRole::Headline
    } else {
        TextRole::Title3
    };
    let style = c.f.font(role);
    let line_h = c.f.line(role);
    let max_lines = if area.height() >= line_h * 2.0 + c.f.line(TextRole::Caption) {
        2
    } else {
        1
    };
    let lines = c.f.text.lines(&game.name, &style, area.width(), max_lines);
    let meta = game_meta_text(game);
    let meta_h = if !meta.is_empty() && area.height() >= lines.len() as f32 * line_h + c.f.line(TextRole::Caption) {
        c.f.line(TextRole::Caption)
    } else {
        0.0
    };
    let total = lines.len() as f32 * line_h + meta_h;
    let mut y = area.top + ((area.height() - total) / 2.0).max(0.0).round();
    for line in lines {
        c.styled(
            Rect::new(area.left, y, area.width(), line_h),
            &line,
            &style,
            color.label,
            Align::Start,
            Align::Center,
        );
        y += line_h;
    }
    if meta_h > 0.0 {
        c.text(
            Rect::new(area.left, y, area.width(), meta_h),
            &meta,
            TextRole::Caption,
            color.secondary,
            Align::Start,
        );
    }
}

/// Epic "Free this week" face across Small, Medium, and Large sizes.
fn draw_epic_free(c: &mut Ctx, body: Rect, snapshot: &Snapshot) {
    let color = c.color();
    let mode = size_mode(c.rect, c.s());
    let free = &snapshot.epic.free_games;

    if free.is_empty() {
        let rest = if mode != SizeMode::Small && body.height() >= c.px(130.0) {
            c.header(body, Icon::Path(&GIFT), "Free this week")
        } else {
            body
        };
        if let Some(err) = &snapshot.free_games_error {
            let show_icon = rest.height() >= c.px(110.0);
            let btn_h = c.px(28.0);
            let (btn_row, top_area) = rest.take_bottom(btn_h, c.px(8.0));
            c.empty(
                top_area,
                show_icon.then_some(Icon::Path(&GIFT)),
                "Free games unavailable",
                (top_area.height() >= c.px(75.0)).then_some(err.as_str()),
            );
            let (rw, _) = c.f.button_size("Retry", false);
            let (sw, _) = c.f.button_size("Store", false);
            let gap = c.px(8.0);
            let total_w = (rw + sw + gap).min(btn_row.width());
            let start_x = btn_row.left + ((btn_row.width() - total_w) / 2.0).round();
            let rw = (rw).min((total_w - gap) * 0.5);
            let sw = (total_w - gap - rw).max(0.0);
            c.f.button(REFRESH_FREE, Rect::new(start_x, btn_row.top, rw, btn_h), "Retry", None, ButtonKind::Gray, true);
            c.f.button(OPEN_STORE, Rect::new(start_x + rw + gap, btn_row.top, sw, btn_h), "Store", None, ButtonKind::Tinted, true);
            return;
        }
        if snapshot.epic.free_fetched_at_ms.is_none() {
            return c.waiting(
                rest,
                Icon::Path(&GIFT),
                "Free this week",
                Some("Checking Epic Games Store…"),
            );
        }
        let btn_h = c.px(28.0);
        let (btn_row, top_area) = rest.take_bottom(btn_h, c.px(8.0));
        c.empty(top_area, Some(Icon::Path(&GIFT)), "No free games right now", None);
        let (sw, _) = c.f.button_size("Epic Store", true);
        let sw = sw.min(btn_row.width());
        let btn = Rect::new(btn_row.left + ((btn_row.width() - sw) / 2.0).round(), btn_row.top, sw, btn_h);
        c.f.button(OPEN_STORE, btn, "Epic Store", Some(Icon::External), ButtonKind::Tinted, true);
        return;
    }

    match mode {
        SizeMode::Small => {
            let rect = c.rect;
            let radius = super::plate_radius(c.m, rect, c.s());
            draw_free_card(c, rect, radius, &free[0], 0, true, true);
        }
        SizeMode::Medium => {
            let h_dip = c.rect.height() / c.s();
            let has_header = h_dip >= 152.0;
            let content = if has_header {
                let (head, rest) = body.take_top(c.f.line(TextRole::Subheadline), c.px(8.0));
                let (glyph, label_area) = head.take_left(c.px(16.0), c.px(6.0));
                c.icon(glyph, Icon::Path(&GIFT), 14.0, color.accent);
                let style = c.f.font(TextRole::Caption);
                let right_txt = "Epic Games";
                let rw = c.f.text.measure(right_txt, &style).0;
                let (right, left) = label_area.take_right(rw + c.px(4.0), c.px(6.0));
                c.text(left, "Free this week", TextRole::Subheadline, color.secondary, Align::Start);
                c.text(right, right_txt, TextRole::Caption, color.tertiary, Align::End);
                rest
            } else {
                body
            };
            let card_r = c.inner_radius().min(c.px(14.0));
            let count = if free.len() >= 2 && content.width() >= c.px(270.0) {
                2
            } else {
                1
            };
            if count == 1 {
                draw_free_card(c, content, card_r, &free[0], 0, false, !has_header);
            } else {
                let gap = c.px(10.0);
                let w = ((content.width() - gap) / 2.0).floor();
                draw_free_card(c, Rect::new(content.left, content.top, w, content.height()), card_r, &free[0], 0, false, !has_header);
                draw_free_card(c, Rect::new(content.left + w + gap, content.top, content.width() - w - gap, content.height()), card_r, &free[1], 1, false, !has_header);
            }
        }
        SizeMode::Large => {
            let (head, viewport) = body.take_top(c.f.line(TextRole::Subheadline), c.px(10.0));
            let (glyph, label_area) = head.take_left(c.px(16.0), c.px(6.0));
            c.icon(glyph, Icon::Path(&GIFT), 14.0, color.accent);
            let style = c.f.font(TextRole::Caption);
            let right_txt = "Epic Games Store";
            let rw = c.f.text.measure(right_txt, &style).0.min(label_area.width() * 0.5);
            let (right, left) = label_area.take_right(rw + c.px(4.0), c.px(6.0));
            c.text(left, "Free this week", TextRole::Subheadline, color.secondary, Align::Start);
            c.text(right, right_txt, TextRole::Caption, color.tertiary, Align::End);

            let card_r = c.inner_radius().min(c.px(14.0));
            let gap = c.px(10.0);
            let card_h = if free.len() == 1 {
                viewport.height()
            } else {
                ((viewport.height() - gap) / 2.0).clamp(c.px(110.0), c.px(180.0)).round()
            };
            let total_h = free.len() as f32 * card_h + free.len().saturating_sub(1) as f32 * gap;
            c.scroll(viewport, total_h, |c, top| {
                for (i, item) in free.iter().enumerate() {
                    let y = top + i as f32 * (card_h + gap);
                    let card = Rect::new(viewport.left, y, viewport.width(), card_h);
                    draw_free_card(c, card, card_r, item, i, false, false);
                }
            });
        }
    }
}

fn draw_free_card(
    c: &mut Ctx,
    rect: Rect,
    radius: f32,
    item: &FreeGame,
    index: usize,
    full_widget: bool,
    show_badge: bool,
) {
    let hit_id = FREE_GAME + index as u32;
    let color = c.color();
    let compact = rect.width() / c.s() < 175.0 || rect.height() / c.s() < 135.0;
    let compact_btn = rect.width() / c.s() < 185.0;
    let end_label = format_free_end(item.end_at_ms);
    let art = pick_art(
        item.cover_art.as_ref(),
        item.wide_art.as_ref(),
        rect.width(),
        rect.height(),
    )
    .and_then(|src| c.m.integration.games.art(&src, rect.width(), rect.height()));
    let a11y = format!("{} — {}, open in Epic Games Store", item.title, end_label);

    if let Some(img) = art {
        let dark = dark_scrim_palette(c);
        let pad_x = c.px(if compact { 9.0 } else { 12.0 });
        let pad_y = c.px(if compact { 7.0 } else { 9.0 });
        let title_role = if compact { TextRole::Callout } else { TextRole::Headline };
        let title_h = c.f.line(title_role);
        let meta_h = c.f.line(TextRole::Caption);
        let shelf_h = (title_h + meta_h + 2.0 * pad_y)
            .max(c.px(if compact { 46.0 } else { 54.0 }))
            .min(rect.height() * 0.58)
            .round();
        let shelf = Rect::new(rect.left, rect.bottom - shelf_h, rect.width(), shelf_h);

        let ops = vec![
            cover_image_op(rect, &img, 1.0),
            Op::BackdropBlur {
                rect: shelf,
                radius: 0.0,
                sigma: c.px(12.0),
                opacity: 1.0,
            },
            Op::Fill {
                rect: shelf,
                radius: 0.0,
                color: dark.surface.with_alpha(0.78),
            },
        ];
        c.f.push(Op::RoundedClipped {
            rect,
            radius,
            ops: ops.into(),
        });
        card_control(c, hit_id, rect, radius, Role::Link, &a11y, full_widget);

        if show_badge {
            let pill_text = if rect.width() < c.px(150.0) { "Free" } else { "Free this week" };
            draw_art_status_pill(c, rect, pill_text, dark.accent, &dark);
        }

        let inner = Rect::new(
            shelf.left + pad_x,
            shelf.top + pad_y,
            (shelf.width() - 2.0 * pad_x).max(0.0),
            (shelf.height() - 2.0 * pad_y).max(0.0),
        );
        let btn_h = c.px(24.0);
        let (btn_w, btn_text) = if compact_btn {
            (c.px(26.0), "")
        } else {
            let (w, _) = c.f.button_size("Store", false);
            (w.min(inner.width() * 0.36).max(c.px(52.0)), "Store")
        };
        let (btn_slot, text_area) = if inner.width() >= c.px(90.0) {
            inner.take_right(btn_w, c.px(8.0))
        } else {
            (Rect::default(), inner)
        };
        if !btn_slot.is_empty() {
            let pill = btn_slot.place(btn_w, btn_h, Align::End, Align::Center);
            c.f.fill(pill, btn_h / 2.0, dark.label);
            if btn_text.is_empty() {
                c.icon(pill, Icon::External, 12.0, dark.surface.with_alpha(1.0));
            } else {
                c.text(pill, btn_text, TextRole::Footnote, dark.surface.with_alpha(1.0), Align::Center);
            }
        }
        let block_h = title_h + meta_h;
        let ty = text_area.top + ((text_area.height() - block_h) / 2.0).max(0.0).round();
        title_text(
            c,
            Rect::new(text_area.left, ty, text_area.width(), title_h),
            &item.title,
            title_role,
            dark.label,
        );
        c.text(
            Rect::new(text_area.left, ty + title_h, text_area.width(), meta_h),
            &end_label,
            TextRole::Caption,
            dark.label.with_alpha(0.84),
            Align::Start,
        );
    } else {
        if !full_widget {
            c.f.fill(rect, radius, color.card);
        }
        card_control(c, hit_id, rect, radius, Role::Link, &a11y, full_widget);
        let inner = rect.inset(Insets::all(c.px(if compact { 10.0 } else { 14.0 })));
        let (top_row, rest) = inner.take_top(c.px(20.0), c.px(6.0));
        let (ico, tag) = top_row.take_left(c.px(18.0), c.px(6.0));
        c.icon(ico, Icon::Path(&GIFT), 15.0, color.accent);
        c.text(tag, "Free", TextRole::Caption, color.accent, Align::Start);

        let btn_h = c.px(if compact { 26.0 } else { 28.0 });
        let (bottom_row, mid) = rest.take_bottom(btn_h, c.px(6.0));
        let title_role = if compact { TextRole::Headline } else { TextRole::Title3 };
        let title_h = c.f.line(title_role);
        let meta_h = c.f.line(TextRole::Caption);
        let block_h = title_h + meta_h;
        let ty = mid.top + ((mid.height() - block_h) / 2.0).max(0.0).round();
        title_text(c, Rect::new(mid.left, ty, mid.width(), title_h), &item.title, title_role, color.label);
        c.text(Rect::new(mid.left, ty + title_h, mid.width(), meta_h), &end_label, TextRole::Caption, color.secondary, Align::Start);

        let cta = if compact { "Store" } else { "Open in Store" };
        let (bw, _) = c.f.button_size(cta, !compact);
        let bw = bw.min(bottom_row.width());
        let pill = Rect::new(bottom_row.left, bottom_row.top, bw, btn_h);
        c.f.fill(pill, btn_h / 2.0, color.accent_wash);
        if !compact {
            let p_in = pill.inset(Insets::xy(c.px(10.0), 0.0));
            let (ic, lb) = p_in.take_left(c.px(14.0), c.px(5.0));
            c.icon(ic, Icon::External, 12.0, color.accent);
            c.text(lb, cta, TextRole::Footnote, color.accent, Align::Start);
        } else {
            c.text(pill, cta, TextRole::Footnote, color.accent, Align::Center);
        }
    }
}

// --- Shared visual primitives ------------------------------------------------------------------

/// Renders a single-line game title cut at word boundaries with an ellipsis (never mid-word
/// when whole words fit), falling back to character ellipsis only if the first word exceeds `rect`.
fn title_text(c: &mut Ctx, rect: Rect, text: &str, role: TextRole, color: Rgba) {
    let style = c.f.font(role);
    let max_w = rect.width().max(0.0);
    let fitted: Arc<str> = if c.f.text.measure(text, &style).0 <= max_w {
        text.into()
    } else {
        let mut best = String::new();
        for word in text.split_whitespace() {
            let trimmed = word.trim_end_matches([':', '-', '·', ',']);
            let probe = if best.is_empty() {
                format!("{trimmed}…")
            } else {
                format!("{best} {trimmed}…")
            };
            if c.f.text.measure(&probe, &style).0 <= max_w {
                if !best.is_empty() {
                    best.push(' ');
                }
                best.push_str(word);
            } else {
                break;
            }
        }
        if best.is_empty() {
            c.f.text.fit(text, &style, max_w)
        } else {
            format!("{}…", best.trim_end_matches([':', '-', '·', ',', ' '])).into()
        }
    };
    let (w, h) = c.f.text.measure(&fitted, &style);
    let at = rect.place(w, h, Align::Start, Align::Center);
    c.f.push(Op::Text {
        rect: at,
        text: fitted,
        style,
        color,
    });
}

/// Card wash, focus ring and hit: when a tile fills the whole widget surface, keep its focus
/// ring inset inside the surface frame so it never clips off the window edge.
fn card_control(
    c: &mut Ctx,
    id: HitId,
    rect: Rect,
    radius: f32,
    role: Role,
    label: &str,
    full_widget: bool,
) {
    c.f.wash(id, rect, radius, true);
    if full_widget {
        let inset = c.px(4.0);
        c.f.focus_ring(id, rect.inflate(-inset), (radius - inset).max(0.0));
    } else {
        c.f.focus_ring(id, rect, radius);
    }
    c.f.hit(id, rect, role, label, true, None);
}

/// Dark kit palette for frosted scrims over arbitrary user cover artwork (mirrors `photo.rs`'s
/// `Theme::new(..., Scheme::Light, ...)` for mount paper).
fn dark_scrim_palette(c: &Ctx) -> Palette {
    Theme::new(c.f.theme.style, Scheme::Dark, c.color().accent).color
}

fn game_art(m: &Model, game: &Game, w: f32, h: f32) -> Option<Arc<Image>> {
    let src = pick_art(game.cover_art.as_ref(), game.wide_art.as_ref(), w, h)?;
    m.integration.games.art(&src, w, h)
}

fn cover_image_op(rect: Rect, image: &Arc<Image>, opacity: f32) -> Op {
    let ratio = (rect.width() / image.width as f32).max(rect.height() / image.height as f32);
    let (w, h) = (rect.width() / ratio, rect.height() / ratio);
    Op::Image {
        rect,
        image: image.clone(),
        opacity,
        source: Some(Rect::new(
            (image.width as f32 - w) / 2.0,
            (image.height as f32 - h) / 2.0,
            w,
            h,
        )),
    }
}

fn draw_cover_rounded(c: &mut Ctx, rect: Rect, radius: f32, image: &Arc<Image>) {
    let ratio = (rect.width() / image.width as f32).max(rect.height() / image.height as f32);
    let (w, h) = (rect.width() / ratio, rect.height() / ratio);
    c.f.push(Op::RoundedImage {
        rect,
        image: image.clone(),
        opacity: 1.0,
        source: Some(Rect::new(
            (image.width as f32 - w) / 2.0,
            (image.height as f32 - h) / 2.0,
            w,
            h,
        )),
        radius,
    });
}

fn draw_monogram_box(c: &mut Ctx, rect: Rect, radius: f32, name: &str) {
    let color = c.color();
    c.f.fill(rect, radius, color.fill);
    let ch = name
        .chars()
        .find(|ch| ch.is_alphanumeric())
        .unwrap_or('G')
        .to_uppercase()
        .to_string();
    c.text(rect, &ch, TextRole::Subheadline, color.secondary, Align::Center);
}

fn draw_calm_art_placeholder(c: &mut Ctx, rect: Rect, radius: f32, name: &str) {
    let color = c.color();
    c.f.fill(rect, radius, color.well);
    let initial = name
        .chars()
        .find(|ch| ch.is_alphanumeric())
        .map(|ch| ch.to_uppercase().to_string());
    if let Some(ch) = initial {
        let style = c.display((rect.height() / c.s() * 0.28).clamp(18.0, 30.0), 600);
        c.styled(rect, &ch, &style, color.tertiary, Align::Center, Align::Center);
    } else {
        c.icon(rect, Icon::Path(&GAMEPAD), 22.0, color.tertiary);
    }
}

fn draw_art_status_pill(c: &mut Ctx, container: Rect, text: &str, dot_color: Rgba, dark: &Palette) {
    let inset = c.px(8.0);
    let max_w = (container.width() - 2.0 * inset).max(0.0);
    if max_w < c.px(44.0) {
        return;
    }
    let style = c.f.font(TextRole::Caption);
    let (tw, _) = c.f.text.measure(text, &style);
    let dot = c.px(6.0);
    let pad_x = c.px(7.0);
    let h = c.px(20.0);
    let w = (tw + dot + c.px(5.0) + 2.0 * pad_x).min(max_w).round();
    let pill = Rect::new(container.left + inset, container.top + inset, w, h);
    let r = h / 2.0;
    c.f.push(Op::BackdropBlur {
        rect: pill,
        radius: r,
        sigma: c.px(8.0),
        opacity: 1.0,
    });
    c.f.fill(pill, r, dark.surface.with_alpha(0.78));
    let inner = pill.inset(Insets::xy(pad_x, 0.0));
    let (dot_slot, txt_slot) = inner.take_left(dot, c.px(5.0));
    c.f.fill(dot_slot.place(dot, dot, Align::Center, Align::Center), dot / 2.0, dot_color);
    c.text(txt_slot, text, TextRole::Caption, dark.label, Align::Start);
}

fn draw_plain_status_pill(c: &mut Ctx, container: Rect, text: &str, tone: Rgba) {
    let inset = c.px(7.0);
    let max_w = (container.width() - 2.0 * inset).max(0.0);
    if max_w < c.px(44.0) {
        return;
    }
    let style = c.f.font(TextRole::Caption);
    let (tw, _) = c.f.text.measure(text, &style);
    let dot = c.px(6.0);
    let pad_x = c.px(7.0);
    let h = c.px(20.0);
    let w = (tw + dot + c.px(5.0) + 2.0 * pad_x).min(max_w).round();
    let pill = Rect::new(container.left + inset, container.top + inset, w, h);
    c.f.fill(pill, h / 2.0, c.color().elevated);
    let inner = pill.inset(Insets::xy(pad_x, 0.0));
    let (dot_slot, txt_slot) = inner.take_left(dot, c.px(5.0));
    c.f.fill(dot_slot.place(dot, dot, Align::Center, Align::Center), dot / 2.0, tone);
    c.text(txt_slot, text, TextRole::Caption, c.color().label, Align::Start);
}

fn draw_inline_status(c: &mut Ctx, area: Rect, text: &str, tone: Rgba) {
    let dot = c.px(6.0);
    let style = c.f.font(TextRole::Caption);
    let tw = c.f.text.measure(text, &style).0.min((area.width() - dot - c.px(5.0)).max(0.0));
    let group = area.place(dot + c.px(5.0) + tw, area.height(), Align::End, Align::Center);
    let (dot_slot, txt_slot) = group.take_left(dot, c.px(5.0));
    c.f.fill(dot_slot.place(dot, dot, Align::Center, Align::Center), dot / 2.0, tone);
    c.text(txt_slot, text, TextRole::Caption, tone, Align::Start);
}

fn push_progress_bar_ops(
    ops: &mut Vec<Op>,
    art_rect: Rect,
    fraction: Option<f32>,
    scale: f32,
    accent: Rgba,
    surface: Rgba,
) {
    let Some(frac) = fraction else { return };
    let bar_h = (3.5 * scale).round().max(3.0);
    let bar = Rect::new(art_rect.left, art_rect.bottom - bar_h, art_rect.width(), bar_h);
    ops.push(Op::Fill {
        rect: bar,
        radius: 0.0,
        color: surface.with_alpha(0.78),
    });
    ops.push(Op::Fill {
        rect: Rect::new(bar.left, bar.top, (bar.width() * frac).round(), bar.height()),
        radius: 0.0,
        color: accent,
    });
}

fn game_meta_text(game: &Game) -> String {
    if game.running {
        return "Playing".into();
    }
    if let Some(upd) = &game.update {
        return upd.label.clone();
    }
    format_playtime(game.playtime_minutes)
}

/// Caption for cards that already show a top-left `"Playing"` pill over artwork: avoid
/// repeating `"Playing"` when playtime is available.
fn card_caption_text(game: &Game) -> String {
    if game.running {
        let pt = format_playtime(game.playtime_minutes);
        return if pt.is_empty() {
            "Playing".into()
        } else {
            format!("{pt} played")
        };
    }
    game_meta_text(game)
}

fn compact_meta_text(game: &Game, tight: bool) -> String {
    if game.running {
        return "Playing".into();
    }
    if let Some(upd) = &game.update {
        return if tight {
            short_update_pill(upd)
        } else {
            upd.label.clone()
        };
    }
    format_playtime(game.playtime_minutes)
}

fn short_update_pill(upd: &glaze_integrations::games::UpdateProgress) -> String {
    if upd.paused {
        "Paused".into()
    } else if let Some(frac) = upd.fraction() {
        format!("{}%", (frac * 100.0).round() as u32)
    } else {
        "Updating".into()
    }
}

#[cfg(test)]
pub(crate) fn populate_fixture(m: &mut Model) {
    let mut arts = Vec::new();
    let snap = match m.kind {
        Widget::Epic => tests::sample_epic_snapshot(true, true, &mut arts),
        _ => tests::sample_steam_snapshot(&mut arts),
    };
    m.integration.snapshot = glaze_integrations::Snapshot {
        revision: 1,
        availability: Availability::Live,
        data: Some(Data::Games(snap)),
        action_error: None,
    };
    for (src, img) in arts {
        m.integration.games.set_test_art(src, img);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::time::Stamp;
    use crate::widgets::view::{Frame, view};
    use glaze_integrations::games::{ArtSource, EpicLibrary, SteamLibrary, UpdateProgress};
    use glaze_integrations::Snapshot as IntSnapshot;
    use glaze_ui::calendar::Date;
    use glaze_ui::{DisplayList, Ui, golden, render};
    use glaze_widgets::{layout::Layout, look, registry, storage::Storage};
    use serde_json::json;
    use std::path::PathBuf;
    use std::time::Instant;

    fn stamp() -> Stamp {
        Stamp {
            date: Date {
                year: 2026,
                month: 12,
                day: 21,
            },
            hour: 19,
            minute: 30,
            second: 0,
            ms: 1_797_881_400_000,
        }
    }

    /// Synthesizes a clean deterministic cover artwork bitmap (premultiplied BGRA).
    fn art_tile(w: u32, h: u32, top: [u8; 3], bottom: [u8; 3], accent: [u8; 3]) -> Arc<Image> {
        let mut pixels = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            let t = y as f32 / h.max(2) as f32;
            for x in 0..w {
                let u = x as f32 / w.max(2) as f32;
                let diag = ((u - 0.5).powi(2) + (t - 0.35).powi(2)).sqrt();
                let glow = (1.0 - (diag * 2.2).min(1.0)).powi(2) * 0.55;
                let mix = |i: usize| {
                    let base = top[i] as f32 + (bottom[i] as f32 - top[i] as f32) * t;
                    (base * (1.0 - glow) + accent[i] as f32 * glow).clamp(0.0, 255.0) as u8
                };
                pixels.extend_from_slice(&[mix(2), mix(1), mix(0), 255]);
            }
        }
        Arc::new(Image {
            width: w,
            height: h,
            pixels,
        })
    }

    fn white_art(w: u32, h: u32) -> Arc<Image> {
        Arc::new(Image {
            width: w,
            height: h,
            pixels: [255, 255, 255, 255].repeat((w * h) as usize),
        })
    }

    fn sample_model(widget_id: &str, snapshot: Snapshot) -> Model {
        let reg = registry::builtins();
        let manifest = &reg.get(widget_id).expect("games catalog entry").manifest;
        let mut layout = Layout::default();
        let id = layout.add(widget_id, "test", [0, 0], manifest.size.default);
        let grid = glaze_widgets::layout::Grid::new(
            &layout.grid,
            [96.0; 2],
            glaze_widgets::layout::RectF {
                x: 0.0,
                y: 0.0,
                width: 2560.0,
                height: 1440.0,
            },
        );
        let placed = glaze_widgets::layout::place(
            layout.get(&id).unwrap(),
            manifest,
            &grid,
            &look::defaults(),
        );
        let dir = std::env::temp_dir().join(format!("glaze-games-view-{}", std::process::id()));
        let mut m = Model::new(placed, &mut Storage::new(dir), stamp()).unwrap();
        m.visible = true;
        m.integration.snapshot = IntSnapshot {
            revision: 1,
            availability: Availability::Live,
            data: Some(Data::Games(snapshot)),
            action_error: None,
        };
        m
    }

    pub(super) fn sample_steam_snapshot(m_art: &mut Vec<(ArtSource, Arc<Image>)>) -> Snapshot {
        let a1 = ArtSource::Local(PathBuf::from("sample/cs2.jpg"));
        let a2 = ArtSource::Local(PathBuf::from("sample/hades.jpg"));
        let a3 = ArtSource::Local(PathBuf::from("sample/deadlock.jpg"));
        let a4 = ArtSource::Local(PathBuf::from("sample/portal2.jpg"));
        let a5 = ArtSource::Local(PathBuf::from("sample/bright.jpg"));
        m_art.push((a1.clone(), art_tile(240, 320, [28, 42, 68], [18, 22, 34], [235, 148, 52])));
        m_art.push((a2.clone(), art_tile(240, 320, [74, 24, 30], [26, 16, 28], [232, 82, 68])));
        m_art.push((a3.clone(), art_tile(240, 320, [34, 54, 48], [18, 28, 30], [92, 196, 162])));
        m_art.push((a4.clone(), art_tile(240, 320, [30, 56, 86], [22, 28, 44], [84, 178, 244])));
        m_art.push((a5.clone(), white_art(240, 320)));

        Snapshot {
            steam: SteamLibrary {
                installed: true,
                games: vec![
                    Game {
                        platform: Platform::Steam,
                        id: "1145360".into(),
                        name: "Hades".into(),
                        launch_url: "steam://rungameid/1145360".into(),
                        last_played: 1_797_800_000,
                        playtime_minutes: 3_420,
                        size_bytes: 11_800_000_000,
                        running: true,
                        update: None,
                        cover_art: Some(a2.clone()),
                        wide_art: Some(a2),
                        icon_path: None,
                    },
                    Game {
                        platform: Platform::Steam,
                        id: "730".into(),
                        name: "Counter-Strike 2".into(),
                        launch_url: "steam://rungameid/730".into(),
                        last_played: 1_797_700_000,
                        playtime_minutes: 9_318,
                        size_bytes: 71_800_000_000,
                        running: false,
                        update: Some(UpdateProgress {
                            bytes_done: 420_000_000,
                            bytes_total: 1_000_000_000,
                            paused: false,
                            label: "Updating · 42%".into(),
                        }),
                        cover_art: Some(a1.clone()),
                        wide_art: Some(a1),
                        icon_path: None,
                    },
                    Game {
                        platform: Platform::Steam,
                        id: "1422450".into(),
                        name: "Deadlock".into(),
                        launch_url: "steam://rungameid/1422450".into(),
                        last_played: 1_797_600_000,
                        playtime_minutes: 960,
                        size_bytes: 36_500_000_000,
                        running: false,
                        update: None,
                        cover_art: Some(a3.clone()),
                        wide_art: Some(a3),
                        icon_path: None,
                    },
                    Game {
                        platform: Platform::Steam,
                        id: "620".into(),
                        name: "Portal 2: Perpetual Testing Initiative Edition".into(),
                        launch_url: "steam://rungameid/620".into(),
                        last_played: 1_797_500_000,
                        playtime_minutes: 740,
                        size_bytes: 12_000_000_000,
                        running: false,
                        update: None,
                        cover_art: Some(a4.clone()),
                        wide_art: Some(a4),
                        icon_path: None,
                    },
                    Game {
                        platform: Platform::Steam,
                        id: "400".into(),
                        name: "No Cover Art Classic".into(),
                        launch_url: "steam://rungameid/400".into(),
                        last_played: 1_797_400_000,
                        playtime_minutes: 45,
                        size_bytes: 4_000_000_000,
                        running: false,
                        update: None,
                        cover_art: None,
                        wide_art: None,
                        icon_path: None,
                    },
                    Game {
                        platform: Platform::Steam,
                        id: "500".into(),
                        name: "Bright Snow Cover".into(),
                        launch_url: "steam://rungameid/500".into(),
                        last_played: 1_797_300_000,
                        playtime_minutes: 120,
                        size_bytes: 6_000_000_000,
                        running: false,
                        update: None,
                        cover_art: Some(a5.clone()),
                        wide_art: Some(a5),
                        icon_path: None,
                    },
                    Game {
                        platform: Platform::Steam,
                        id: "250820".into(),
                        name: "SteamVR".into(),
                        launch_url: "steam://rungameid/250820".into(),
                        last_played: 1_797_200_000,
                        playtime_minutes: 493,
                        size_bytes: 5_800_000_000,
                        running: false,
                        update: None,
                        cover_art: None,
                        wide_art: None,
                        icon_path: None,
                    },
                ],
            },
            epic: EpicLibrary::default(),
            free_games_error: None,
        }
    }

    pub(super) fn sample_epic_snapshot(installed: bool, with_games: bool, m_art: &mut Vec<(ArtSource, Arc<Image>)>) -> Snapshot {
        let f1 = ArtSource::Remote("https://cdn1.epicgames.com/celeste.jpg".into());
        let f2 = ArtSource::Remote("https://cdn1.epicgames.com/hollow.jpg".into());
        let g1 = ArtSource::Local(PathBuf::from("sample/alanwake2.jpg"));
        m_art.push((f1.clone(), art_tile(320, 180, [48, 34, 82], [28, 22, 46], [238, 118, 168])));
        m_art.push((f2.clone(), art_tile(320, 180, [24, 40, 62], [14, 18, 30], [122, 182, 232])));
        m_art.push((g1.clone(), art_tile(240, 320, [32, 36, 40], [14, 16, 18], [218, 168, 92])));

        let end_ms = 1_798_128_000_000; // Dec 24, 2026 16:00 UTC
        let games = if with_games {
            vec![
                Game {
                    platform: Platform::Epic,
                    id: "AlanWake2".into(),
                    name: "Alan Wake 2".into(),
                    launch_url: "com.epicgames.launcher://apps/AlanWake2?action=launch&silent=true".into(),
                    last_played: 0,
                    playtime_minutes: 0,
                    size_bytes: 95_000_000_000,
                    running: false,
                    update: None,
                    cover_art: Some(g1.clone()),
                    wide_art: Some(g1),
                    icon_path: None,
                },
                Game {
                    platform: Platform::Epic,
                    id: "RocketLeague".into(),
                    name: "Rocket League".into(),
                    launch_url: "com.epicgames.launcher://apps/RocketLeague?action=launch&silent=true".into(),
                    last_played: 0,
                    playtime_minutes: 0,
                    size_bytes: 28_000_000_000,
                    running: false,
                    update: None,
                    cover_art: None,
                    wide_art: None,
                    icon_path: None,
                },
                Game {
                    platform: Platform::Epic,
                    id: "Control".into(),
                    name: "Control Ultimate Edition".into(),
                    launch_url: "com.epicgames.launcher://apps/Control?action=launch&silent=true".into(),
                    last_played: 0,
                    playtime_minutes: 0,
                    size_bytes: 42_000_000_000,
                    running: false,
                    update: None,
                    cover_art: None,
                    wide_art: None,
                    icon_path: None,
                },
                Game {
                    platform: Platform::Epic,
                    id: "Sifu".into(),
                    name: "Sifu".into(),
                    launch_url: "com.epicgames.launcher://apps/Sifu?action=launch&silent=true".into(),
                    last_played: 0,
                    playtime_minutes: 0,
                    size_bytes: 22_000_000_000,
                    running: false,
                    update: None,
                    cover_art: None,
                    wide_art: None,
                    icon_path: None,
                },
            ]
        } else {
            Vec::new()
        };

        Snapshot {
            steam: SteamLibrary::default(),
            epic: EpicLibrary {
                installed,
                games,
                free_games: vec![
                    FreeGame {
                        id: "celeste".into(),
                        title: "Celeste".into(),
                        end_at_ms: end_ms,
                        store_url: "https://store.epicgames.com/p/celeste".into(),
                        cover_art: Some(f1.clone()),
                        wide_art: Some(f1),
                    },
                    FreeGame {
                        id: "hollow".into(),
                        title: "Hollow Knight: Voidheart Edition".into(),
                        end_at_ms: end_ms,
                        store_url: "https://store.epicgames.com/p/hollow-knight".into(),
                        cover_art: Some(f2.clone()),
                        wide_art: Some(f2),
                    },
                ],
                free_fetched_at_ms: Some(stamp().ms),
                free_expires_at_ms: Some(end_ms),
            },
            free_games_error: None,
        }
    }

    fn bg_gradient(w: u32, h: u32, top: [u8; 3], bottom: [u8; 3]) -> Image {
        let mut pixels = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            let t = y as f32 / h.max(2) as f32;
            let c = |i: usize| (top[i] as f32 + (bottom[i] as f32 - top[i] as f32) * t) as u8;
            for _ in 0..w {
                pixels.extend_from_slice(&[c(2), c(1), c(0), 255]);
            }
        }
        Image {
            width: w,
            height: h,
            pixels,
        }
    }

    fn render_tile(ui: &mut Ui, m: &mut Model, size: (u32, u32), dark: bool) -> (Image, f32) {
        m.placed
            .appearance
            .insert("text".into(), json!(if dark { "light" } else { "dark" }));
        let tokens = crate::widgets::tokens(&m.placed.appearance);
        let list = view(
            m,
            &tokens,
            Frame {
                size,
                scale: 1.0,
                now: stamp(),
                instant: Instant::now(),
                editing: false,
            },
            &mut ui.text,
        );
        // Every interactive hit must stay inside the widget frame.
        for hit in &list.hits {
            assert!(
                hit.rect.left >= -0.5
                    && hit.rect.top >= -0.5
                    && hit.rect.right <= size.0 as f32 + 0.5
                    && hit.rect.bottom <= size.1 as f32 + 0.5,
                "hit {:?} escapes {size:?}: {:?}",
                hit.label,
                hit.rect
            );
        }
        let rect = Rect::new(0.0, 0.0, size.0 as f32, size.1 as f32);
        (
            render(ui, &list, size.0, size.1).unwrap(),
            super::super::plate_radius(m, rect, 1.0),
        )
    }

    #[test]
    fn scrim_over_pure_white_art_meets_wcag_4_5_contrast() {
        let mut ui = Ui::new().unwrap();
        let art_src = ArtSource::Local(PathBuf::from("white.jpg"));
        let snap = Snapshot {
            steam: SteamLibrary {
                installed: true,
                games: vec![Game {
                    platform: Platform::Steam,
                    id: "1".into(),
                    name: "Snowfield".into(),
                    launch_url: "steam://rungameid/1".into(),
                    last_played: 1_797_800_000,
                    playtime_minutes: 120,
                    size_bytes: 1_000,
                    running: false,
                    update: None,
                    cover_art: Some(art_src.clone()),
                    wide_art: Some(art_src.clone()),
                    icon_path: None,
                }],
            },
            ..Default::default()
        };
        let mut m = sample_model("steam", snap);
        m.integration.games.set_test_art(art_src, white_art(240, 240));
        let (img, _) = render_tile(&mut ui, &mut m, (200, 160), false);
        // Sample the frosted shelf background near the bottom-left margin (under text).
        let px = img.pixel(6, 152);
        let bg = Rgba::rgb8([px[2], px[1], px[0]], 1.0);
        let white = Rgba::rgb8([255, 255, 255], 1.0);
        let ratio = glaze_ui::theme::contrast(white, bg);
        assert!(
            ratio >= 4.5,
            "scrim over pure white art must achieve >= 4.5:1 contrast, got {ratio:.2} (bg={bg:?})"
        );
    }

    #[test]
    fn large_cover_grid_scrolls_and_clips_hits() {
        let mut ui = Ui::new().unwrap();
        let mut arts = Vec::new();
        let snap = sample_steam_snapshot(&mut arts);
        let mut m = sample_model("steam", snap);
        for (src, img) in arts {
            m.integration.games.set_test_art(src, img);
        }
        let tokens = crate::widgets::tokens(&m.placed.appearance);
        let frame = || Frame {
            size: (380, 260),
            scale: 1.0,
            now: stamp(),
            instant: Instant::now(),
            editing: false,
        };
        let top_list = view(&m, &tokens, frame(), &mut ui.text);
        assert!(m.scroll_max.get() > 0.0, "7 games should scroll in 380x260");
        m.scroll = m.scroll_max.get();
        let bot_list = view(&m, &tokens, frame(), &mut ui.text);
        assert!(bot_list.damage(&top_list).is_some(), "scrolling updates frame");
        assert!(
            bot_list.hits.iter().any(|h| h.id == LAUNCH_GAME + 6),
            "last game becomes reachable after scroll"
        );
        assert!(
            bot_list
                .hits
                .iter()
                .all(|h| h.rect.top >= 0.0 && h.rect.bottom <= 260.0),
            "all hits clipped to viewport"
        );
    }

    #[test]
    fn games_golden_sheets_cover_every_size_and_state_in_light_and_dark() {
        let mut ui = Ui::new().unwrap();
        let evidence_dir = std::env::var_os("GLAZE_GAMES_EVIDENCE").map(PathBuf::from);
        if let Some(dir) = &evidence_dir {
            let _ = std::fs::create_dir_all(dir);
        }

        // Build Steam sheet (Small states, Medium states, Large grid) in Dark + Light.
        let mut steam_arts = Vec::new();
        let full_steam = sample_steam_snapshot(&mut steam_arts);

        let make_steam = |snap: Snapshot| -> Model {
            let mut m = sample_model("steam", snap);
            for (src, img) in &steam_arts {
                m.integration.games.set_test_art(src.clone(), img.clone());
            }
            m
        };

        // Row 1 (Small 200x148): Playing, Updating, Bright white art, Missing art, Not installed
        let mut s_updating = full_steam.clone();
        s_updating.steam.games.remove(0); // Counter-Strike 2 (Updating 42%) first
        let mut s_bright = full_steam.clone();
        s_bright.steam.games = vec![full_steam.steam.games[5].clone()];
        let mut s_no_art = full_steam.clone();
        s_no_art.steam.games = vec![full_steam.steam.games[4].clone()];
        let s_not_installed = Snapshot::default();
        let mut s_one = full_steam.clone();
        s_one.steam.games.truncate(1);

        let mut steam_rows: Vec<Vec<(&str, (u32, u32), Model)>> = vec![
            vec![
                ("Small · Playing", (200, 148), make_steam(full_steam.clone())),
                ("Small · Updating", (200, 148), make_steam(s_updating)),
                ("Small · White art", (200, 148), make_steam(s_bright)),
                ("Small · No art", (200, 148), make_steam(s_no_art)),
                ("Small · Not installed", (200, 148), make_steam(s_not_installed.clone())),
            ],
            vec![
                ("Medium · Continue (4)", (360, 200), make_steam(full_steam.clone())),
                ("Medium · 1 game", (304, 200), make_steam(s_one)),
                ("Medium · Not installed", (304, 200), make_steam(s_not_installed)),
            ],
            vec![
                ("Large · Cover grid", (460, 320), make_steam(full_steam)),
            ],
        ];
        render_sheet(
            &mut ui,
            &mut steam_rows,
            &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/widgets/golden/games-steam-sheet.png"),
            evidence_dir.as_ref().map(|d| d.join("games-steam-sheet.png")).as_deref(),
        );

        // Build Epic sheet (Small / Medium / Large, library + free this week + empty auto-free + not installed).
        let mut epic_arts = Vec::new();
        let epic_installed = sample_epic_snapshot(true, true, &mut epic_arts);
        let epic_empty_installed = sample_epic_snapshot(true, false, &mut epic_arts);
        let epic_not_installed = sample_epic_snapshot(false, false, &mut epic_arts);

        let make_epic = |snap: Snapshot, face: &str| -> Model {
            let mut m = sample_model("epic", snap);
            m.placed.settings.insert("variant".into(), json!(face));
            for (src, img) in &epic_arts {
                m.integration.games.set_test_art(src.clone(), img.clone());
            }
            m
        };

        let mut epic_free_no_art = epic_empty_installed.clone();
        epic_free_no_art.epic.free_games[0].cover_art = None;
        epic_free_no_art.epic.free_games[0].wide_art = None;

        let mut epic_rows: Vec<Vec<(&str, (u32, u32), Model)>> = vec![
            vec![
                ("Small · Free", (200, 148), make_epic(epic_installed.clone(), "free")),
                ("Small · Free (no art)", (200, 148), make_epic(epic_free_no_art, "free")),
                ("Small · Library", (200, 148), make_epic(epic_installed.clone(), "library")),
                ("Small · Not installed", (200, 148), make_epic(epic_not_installed.clone(), "library")),
            ],
            vec![
                ("Medium · Continue", (360, 200), make_epic(epic_installed.clone(), "library")),
                ("Medium · 0 games -> Free", (360, 200), make_epic(epic_empty_installed, "library")),
                ("Medium · Not installed", (260, 200), make_epic(epic_not_installed, "library")),
            ],
            vec![
                ("Large · Cover grid", (408, 304), make_epic(epic_installed.clone(), "library")),
                ("Large · Free this week", (408, 304), make_epic(epic_installed, "free")),
            ],
        ];
        render_sheet(
            &mut ui,
            &mut epic_rows,
            &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/widgets/golden/games-epic-sheet.png"),
            evidence_dir.as_ref().map(|d| d.join("games-epic-sheet.png")).as_deref(),
        );
    }

    fn render_sheet(
        ui: &mut Ui,
        rows: &mut [Vec<(&str, (u32, u32), Model)>],
        golden_path: &PathBuf,
        evidence_path: Option<&std::path::Path>,
    ) {
        let margin = 20.0;
        let label_h = 20.0;
        let row_w = |row: &[(&str, (u32, u32), Model)]| -> f32 {
            row.iter().map(|(_, (w, _), _)| *w as f32 + margin).sum::<f32>() + margin
        };
        let row_h = |row: &[(&str, (u32, u32), Model)]| -> f32 {
            row.iter().map(|(_, (_, h), _)| *h as f32).fold(0.0, f32::max) + label_h + margin
        };
        let width = rows.iter().map(|r| row_w(r)).fold(0.0, f32::max).ceil();
        let half = rows.iter().map(|r| row_h(r)).sum::<f32>() + margin;
        let height = (half * 2.0).ceil();

        let mut list = DisplayList::default();
        for (pass, dark) in [true, false].into_iter().enumerate() {
            let top = pass as f32 * half;
            let (from, to) = if dark {
                ([22, 30, 58], [40, 70, 96])
            } else {
                ([150, 190, 230], [228, 214, 196])
            };
            list.ops.push(Op::Image {
                rect: Rect::new(0.0, top, width, half),
                image: Arc::new(bg_gradient(8, 64, from, to)),
                opacity: 1.0,
                source: None,
            });
            let glass = if dark {
                Rgba::rgb8([28, 28, 30], 0.62)
            } else {
                Rgba::rgb8([245, 245, 247], 0.62)
            };
            let label_color = if dark {
                Rgba::new(1.0, 1.0, 1.0, 0.78)
            } else {
                Rgba::new(0.0, 0.0, 0.0, 0.68)
            };
            let label_style = Theme::new(glaze_ui::Style::Liquid, Scheme::Dark, glaze_ui::theme::SYSTEM_BLUE)
                .font
                .style(TextRole::Footnote, 1.0);
            let mut y = top + margin;
            for row in rows.iter_mut() {
                let mut x = margin;
                let max_h = row.iter().map(|(_, (_, h), _)| *h as f32).fold(0.0, f32::max);
                for (name, size, model) in row.iter_mut() {
                    let (shot, radius) = render_tile(ui, model, *size, dark);
                    let rect = Rect::new(x, y + label_h, size.0 as f32, size.1 as f32);
                    list.ops.push(Op::Text {
                        rect: Rect::new(x + 2.0, y, size.0 as f32, 16.0),
                        text: (*name).into(),
                        style: label_style.clone(),
                        color: label_color,
                    });
                    list.ops.push(Op::Shadow {
                        rect,
                        radius,
                        spread: 12.0,
                        drop: 4.0,
                        color: Rgba::new(0.0, 0.0, 0.0, if dark { 0.30 } else { 0.12 }),
                    });
                    list.ops.push(Op::Fill { rect, radius, color: glass });
                    list.ops.push(Op::Image {
                        rect,
                        image: Arc::new(shot),
                        opacity: 1.0,
                        source: None,
                    });
                    x += size.0 as f32 + margin;
                }
                y += max_h + label_h + margin;
            }
        }
        let image = render(ui, &list, width as u32, height as u32).unwrap();
        if let Some(path) = evidence_path {
            let _ = golden::write(&image, path);
        }
        golden::check(&image, golden_path).unwrap();
    }

    #[test]
    fn steam_and_epic_default_goldens() {
        let mut ui = Ui::new().unwrap();
        let evidence_dir = std::env::var_os("GLAZE_GAMES_EVIDENCE").map(PathBuf::from);
        if let Some(dir) = &evidence_dir {
            let _ = std::fs::create_dir_all(dir);
        }
        let stamp_default = Stamp {
            date: Date { year: 2026, month: 11, day: 4 },
            hour: 14,
            minute: 37,
            second: 0,
            ms: 1_793_792_220_000,
        };
        for id in ["steam", "epic"] {
            let mut m = sample_model(id, Snapshot::default());
            populate_fixture(&mut m);
            let tokens = crate::widgets::tokens(&m.placed.appearance);
            let mut list = view(
                &m,
                &tokens,
                Frame {
                    size: (360, 240),
                    scale: 1.0,
                    now: stamp_default,
                    instant: Instant::now(),
                    editing: false,
                },
                &mut ui.text,
            );
            list.ops.insert(
                0,
                Op::Fill {
                    rect: Rect::new(0.0, 0.0, 360.0, 240.0),
                    radius: 0.0,
                    color: Rgba::rgb8([36, 43, 53], 1.0),
                },
            );
            let image = render(&mut ui, &list, 360, 240).unwrap();
            if let Some(dir) = &evidence_dir {
                let _ = golden::write(&image, &dir.join(format!("{id}.png")));
            }
            golden::check(
                &image,
                &PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("src/widgets/golden/{id}.png")),
            )
            .unwrap();
        }
    }

    #[test]
    fn launcher_entries_adds_steam_and_epic_without_duplicates() {
        use glaze_bars::flyouts::index::App;
        use glaze_integrations::games::LauncherGame;

        let mut apps = vec![App {
            id: "start:hades".into(),
            name: "Hades".into(),
            path: r"shell:AppsFolder\Hades".into(),
            icon: None,
            keywords: vec![],
            packaged: false,
        }];
        let discovered = vec![
            LauncherGame {
                platform: Platform::Steam,
                id: "1145360".into(),
                name: "hades".into(),
                launch_url: "steam://rungameid/1145360".into(),
                icon: None,
            },
            LauncherGame {
                platform: Platform::Steam,
                id: "730".into(),
                name: "Counter-Strike 2".into(),
                launch_url: "steam://rungameid/730".into(),
                icon: None,
            },
            LauncherGame {
                platform: Platform::Epic,
                id: "AlanWake2".into(),
                name: "Alan Wake 2".into(),
                launch_url: "com.epicgames.launcher://apps/AlanWake2?action=launch&silent=true".into(),
                icon: None,
            },
        ];
        crate::integrations::append_launcher_games(&mut apps, discovered.clone());
        crate::integrations::append_launcher_games(&mut apps, discovered);
        assert_eq!(apps.len(), 3, "existing Start Menu game and repeat call must not duplicate");
        assert_eq!(apps[1].id, "game:steam:730");
        assert_eq!(apps[1].path, "steam://rungameid/730");
        assert!(apps[1].keywords.contains(&"steam".to_owned()));
        assert_eq!(apps[2].id, "game:epic:AlanWake2");
        assert!(apps[2].path.starts_with("com.epicgames.launcher://apps/"));
        assert!(apps[2].keywords.contains(&"epic".to_owned()));
    }

    #[test]
    fn held_games_widget_without_data_says_paused() {
        let mut ui = Ui::new().unwrap();
        for id in ["steam", "epic"] {
            let mut m = sample_model(id, Snapshot::default());
            m.integration.snapshot = IntSnapshot::default();
            m.paused = Some("Resumes after your game");
            let list = view(
                &m,
                &crate::widgets::tokens(&m.placed.appearance),
                Frame {
                    size: (304, 200),
                    scale: 1.0,
                    now: stamp(),
                    instant: Instant::now(),
                    editing: false,
                },
                &mut ui.text,
            );
            assert!(
                list.ops.iter().any(|op| matches!(op, Op::Text { text, .. } if text.as_ref() == "Paused")),
                "{id} should show Paused when held with no snapshot"
            );
        }
    }
}

