use crate::{
    app::{Media, Message, format_time},
    audio::{PRESETS, Sound},
    subtitles,
};
use glaze_app::{
    glaze_ui::{
        Role, TextRole,
        el::{self, Align, El, Justify, col, row, text, token},
        icons::Icon,
    },
    kit::{Button, ButtonKind, Select, Slider, Switch},
    parts,
};
use serde::{Deserialize, Serialize};

#[derive(Default)]
pub struct Panel {
    pub tab: usize,
    select: Option<&'static str>,
    /// "Custom" was picked, so the equalizer's bands are out.
    bands: bool,
    pub devices: Vec<(String, String)>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub sound: Sound,
    pub picture: [i8; 4],
    pub device: String,
    pub size: i32,
    pub offset: i32,
    pub lift: i32,
    pub background: i32,
    pub colour: usize,
    pub encoding: usize,
}
impl Default for Prefs {
    fn default() -> Self {
        Self {
            sound: Default::default(),
            picture: [0; 4],
            device: String::new(),
            size: 18,
            offset: 0,
            lift: 0,
            background: 74,
            colour: 0,
            encoding: 0,
        }
    }
}
impl Media {
    pub fn offset(&mut self, by: i32) {
        self.store.prefs.offset = self
            .store
            .prefs
            .offset
            .saturating_add(by)
            .clamp(-10000, 10000);
        self.sync_time_gate();
        self.save_settings();
        self.toast(
            Icon::Clock,
            format!("Subtitles {:+} ms", self.store.prefs.offset),
        );
    }
    fn update_sound(&mut self) {
        for e in self
            .engine
            .iter()
            .chain(self.music.next.iter().map(|n| &n.engine))
            .chain(self.music.tail.iter().map(|t| &t.0))
        {
            e.audio.lock().unwrap().sound = self.store.prefs.sound;
        }
        self.save_settings();
    }
    fn switch_output(&mut self, id: String) {
        if let Some(e) = &self.engine
            && e.endpoint(&id).is_err()
        {
            self.toast(Icon::Warning, "Can't switch this output");
            return;
        }
        if let Some(next) = &self.music.next
            && next.engine.endpoint(&id).is_err()
        {
            self.music.next = None;
            self.music.tried = false;
        }
        if self.music.tail.take().is_some() {
            self.update_volume();
        }
        self.store.prefs.device = id;
        self.save_settings();
    }
    fn update_picture(&mut self) {
        if let Some(e) = &self.engine
            && e.picture(self.store.prefs.picture).is_err()
        {
            self.toast(Icon::Warning, "Windows couldn't adjust the picture");
        }
        self.save_settings();
    }
    pub fn show_tab(&mut self, i: usize) {
        self.panel.tab = i;
        if i == 1 && !self.fixture_mode {
            self.handle.spawn("media-assistant", |h| {
                h.send(Message::Assistant(glaze_assist::ready()))
            });
        }
        self.panel.select = None;
        self.show_queue = true;
        if i == 2 && !self.fixture_mode {
            self.handle.spawn("media-devices", |h| {
                h.send(Message::Devices(crate::engine::devices()))
            });
        }
    }
    /// Puts the open tab's settings back.
    fn reset_tab(&mut self) {
        let p = &mut self.store.prefs;
        match self.panel.tab {
            1 => {
                *p = Prefs {
                    sound: p.sound,
                    picture: p.picture,
                    device: p.device.clone(),
                    ..Default::default()
                };
                self.encoding(0);
                self.sync_time_gate();
            }
            2 => {
                p.sound = Default::default();
                self.panel.bands = false;
                self.store.fade = 0;
                self.music.sleep = None;
                self.music.minutes = 0;
                self.switch_output(String::new());
                self.update_sound();
                self.sync_time_gate();
            }
            _ => {
                p.picture = [0; 4];
                self.reframe(|f| *f = Default::default());
                self.update_picture();
            }
        }
    }
    fn encoding(&mut self, i: usize) {
        self.store.prefs.encoding = i;
        self.save_settings();
        let epoch = self.engine_gen;
        if let Some(sub) = self.active_subtitle.and_then(|i| self.subtitles.get(i))
            && let Some(path) = sub.path.clone()
        {
            let label = sub.label.clone();
            self.handle.spawn("media-encoding", move |h| {
                match subtitles::load_file(&path, label, i) {
                    Ok(t) => h.send(Message::SubtitleLoaded(epoch, t)),
                    Err(e) => h.send(Message::Toast(Icon::Warning, e.to_string())),
                }
            });
        }
    }
}
fn choice(
    m: &Media,
    label: &'static str,
    items: Vec<String>,
    idx: usize,
    f: impl Fn(&mut Media, usize) + 'static,
) -> El<Media> {
    let idx = idx.min(items.len().saturating_sub(1));
    row()
        .gap(8.)
        .align(Align::Center)
        .child(text(label).w(75.).font(TextRole::Callout))
        .child(
            Select::new(
                label,
                items,
                idx,
                m.panel.select == Some(label),
                move |m: &mut Media, open| m.panel.select = open.then_some(label),
                f,
            )
            .key(label)
            .build()
            .grow(1.)
            .min_w(0.),
        )
}
fn slider(
    label: &'static str,
    v: i32,
    lo: i32,
    hi: i32,
    step: i32,
    units: &str,
    f: impl Fn(&mut Media, i32) + 'static,
) -> El<Media> {
    let span = (hi - lo) as f32;
    let v = v.clamp(lo, hi);
    let mut bar = Slider::new(label, (v - lo) as f32 / span)
        .key(label)
        .step(step as f32 / span)
        .on_change(move |m, x| f(m, lo + (x * span / step as f32).round() as i32 * step));
    if lo < 0 {
        bar = bar.from_middle();
    }
    row()
        .align(Align::Center)
        .gap(8.)
        .h(30.)
        .child(text(label).w(75.).font(TextRole::Callout))
        .child(bar.build().grow(1.).min_w(0.))
        .child(
            text(format!("{v}{units}"))
                .w(64.)
                .font(TextRole::Footnote)
                .text_align(el::TextAlign::End)
                .color(token::SECONDARY),
        )
}
fn strings<const N: usize>(a: [&str; N]) -> Vec<String> {
    a.map(str::to_string).into()
}
fn toggle(label: &'static str, on: bool, f: impl Fn(&mut Media) + 'static) -> El<Media> {
    row()
        .h(32.)
        .align(Align::Center)
        .child(text(label).grow(1.))
        .child(Switch::new(label, on).key(label).on_toggle(f).build())
}
pub fn build(m: &Media, width: f32) -> El<Media> {
    let mut tabs = row()
        .pad_x(8.)
        .align(Align::Center)
        .justify(Justify::Between)
        .h(44.)
        .focus_group(el::Orientation::Horizontal);
    for (i, label) in ["Queue", "Subtitles", "Sound", "Picture", "Info"]
        .into_iter()
        .enumerate()
    {
        let selected = i == m.panel.tab;
        tabs = tabs.child(parts::chosen(
            row()
                .key(format!("tab-{i}"))
                .role(Role::Tab)
                .label(label)
                .selected(selected)
                .align(Align::Center)
                .h(30.)
                .pad_x(7.)
                .radius(8.)
                .hovered(|e| e.fill(parts::HOVER))
                .on_press(move |m: &mut Media| m.show_tab(i))
                .child(text(label).font(TextRole::Callout).color(if selected {
                    token::LABEL
                } else {
                    token::SECONDARY
                })),
            selected,
        ));
    }
    let root = col().w(width).h_full().fill(parts::SIDE).child(tabs);
    if m.panel.tab == 0 {
        return root.child(crate::view::queue_panel(m, width).h(0.).grow(1.));
    }
    let p = &m.store.prefs;
    let mut body = col()
        .key(format!("settings-{}", m.panel.tab))
        .scroll(el::Axis::Vertical)
        .h(0.)
        .grow(1.)
        .pad_x(16.)
        .pad_y(10.)
        .gap(6.);
    // The tab names the page; this line says what its settings are kept for.
    let kept = match m.panel.tab {
        1 => Some("Kept for every file"),
        2 if m.has_video => Some("Kept for every file"),
        2 => Some("Kept for every file, except the sleep timer"),
        3 => Some("Colors are kept for every file"),
        _ => None,
    };
    if let Some(kept) = kept {
        body = body.child(
            row()
                .h(30.)
                .align(Align::Center)
                .child(
                    text(kept)
                        .font(TextRole::Footnote)
                        .color(token::SECONDARY)
                        .grow(1.)
                        .min_w(0.),
                )
                .child(
                    Button::new("Reset")
                        .kind(ButtonKind::Plain)
                        .on_press(Media::reset_tab)
                        .build(),
                ),
        );
    }
    match m.panel.tab {
        1 => {
            let mut items = vec!["Off".into()];
            items.extend(m.subtitles.iter().map(|s| s.label.clone()));
            body = body
                .child(choice(
                    m,
                    "Track",
                    items,
                    m.active_subtitle.map_or(0, |i| i + 1),
                    |m, i| m.select_subtitle(i.checked_sub(1)),
                ))
                .child(
                    Button::new("Load subtitle files…")
                        .kind(ButtonKind::Gray)
                        .on_press(Media::pick_subtitle)
                        .build(),
                )
                .child(choice(
                    m,
                    "Encoding",
                    strings(["Auto", "UTF-8", "Western", "Arabic", "Cyrillic", "Japanese"]),
                    p.encoding,
                    Media::encoding,
                ))
                .child(choice(
                    m,
                    "Color",
                    strings(["White", "Yellow", "Cyan"]),
                    p.colour,
                    |m, i| {
                        m.store.prefs.colour = i;
                        m.save_settings();
                    },
                ))
                .child(slider("Size", p.size, 12, 36, 1, " px", |m, v| {
                    m.store.prefs.size = v;
                    m.save_settings();
                }))
                .child(slider("Raise", p.lift, 0, 50, 1, "%", |m, v| {
                    m.store.prefs.lift = v;
                    m.save_settings();
                }))
                .child(slider("Backdrop", p.background, 0, 100, 1, "%", |m, v| {
                    m.store.prefs.background = v;
                    m.save_settings();
                }))
                .child(slider(
                    "Timing",
                    p.offset,
                    -10000,
                    10000,
                    100,
                    " ms",
                    |m, v| {
                        m.store.prefs.offset = v;
                        m.sync_time_gate();
                        m.save_settings();
                    },
                ))
                .child(
                    text("G earlier    H later    ·    0.1 s")
                        .font(TextRole::Footnote)
                        .color(token::SECONDARY),
                )
                .children(crate::translate::controls(m));
        }
        2 => {
            let mut devices = vec!["System default".into()];
            devices.extend(m.panel.devices.iter().map(|d| d.1.clone()));
            let s = p.sound;
            body = body
                .child(choice(
                    m,
                    "Output",
                    devices,
                    m.panel
                        .devices
                        .iter()
                        .position(|d| d.0 == p.device)
                        .map_or(0, |i| i + 1),
                    |m, i| {
                        let id = i
                            .checked_sub(1)
                            .and_then(|j| m.panel.devices.get(j))
                            .map(|d| d.0.clone())
                            .unwrap_or_default();
                        m.switch_output(id);
                    },
                ))
                .child(toggle("Voice boost", s.voice, |m| {
                    m.store.prefs.sound.voice ^= true;
                    m.update_sound();
                }))
                .child(toggle("Even out volume", s.level, |m| {
                    m.store.prefs.sound.level ^= true;
                    m.update_sound();
                }))
                .child(slider(
                    "Balance",
                    s.balance.into(),
                    -100,
                    100,
                    1,
                    "",
                    |m, v| {
                        m.store.prefs.sound.balance = v as i8;
                        m.update_sound();
                    },
                ))
                .child(slider(
                    "Delay",
                    s.delay.into(),
                    0,
                    1000,
                    10,
                    " ms",
                    |m, v| {
                        m.store.prefs.sound.delay = v as u16;
                        m.update_sound();
                    },
                ));
            if !m.has_video {
                body = body
                    .child(toggle("Visualizer", s.meter, |m| {
                        m.store.prefs.sound.meter ^= true;
                        m.update_sound();
                    }))
                    .child(slider(
                        "Crossfade",
                        m.store.fade.into(),
                        0,
                        10,
                        1,
                        " s",
                        |m, v| {
                            m.store.fade = v as u8;
                            m.save_settings();
                            m.sync_time_gate();
                        },
                    ))
                    .child(choice(
                        m,
                        "Sleep",
                        strings(["Off", "15 minutes", "30 minutes", "60 minutes"]),
                        [0, 15, 30, 60]
                            .iter()
                            .position(|v| *v == m.music.minutes)
                            .unwrap_or_default(),
                        |m, i| m.sleep_after([0, 15, 30, 60][i]),
                    ));
            }
            let mut presets: Vec<_> = PRESETS.iter().map(|a| a.0.to_string()).collect();
            presets.push("Custom".into());
            let preset = PRESETS.iter().position(|a| a.1 == s.eq);
            let bands = m.panel.bands || preset.is_none();
            let picked = preset.filter(|_| !bands).unwrap_or(PRESETS.len());
            body = body.child(choice(m, "Equalizer", presets, picked, |m, i| {
                // Custom starts from the sound of the preset before it.
                m.panel.bands = i == PRESETS.len();
                if let Some(p) = PRESETS.get(i) {
                    m.store.prefs.sound.eq = p.1;
                    m.update_sound();
                }
            }));
            let names = [
                "31 Hz", "62 Hz", "125 Hz", "250 Hz", "500 Hz", "1 kHz", "2 kHz", "4 kHz", "8 kHz",
                "16 kHz",
            ];
            for (i, hz) in names.into_iter().enumerate().filter(|_| bands) {
                body = body.child(slider(
                    hz,
                    s.eq[i].into(),
                    -12,
                    12,
                    1,
                    " dB",
                    move |m, v| {
                        m.store.prefs.sound.eq[i] = v as i8;
                        m.update_sound();
                    },
                ));
            }
        }
        3 => {
            for (i, label) in ["Brightness", "Contrast", "Saturation", "Warmth"]
                .into_iter()
                .enumerate()
            {
                body = body.child(slider(
                    label,
                    p.picture[i].into(),
                    -100,
                    100,
                    1,
                    "%",
                    move |m, v| {
                        m.store.prefs.picture[i] = v as i8;
                        m.update_picture();
                    },
                ));
            }
            body = body
                .child(section("This video"))
                .child(choice(
                    m,
                    "Aspect",
                    strings(["Original", "16∶9", "4∶3", "Cinema"]),
                    m.video.framing.aspect,
                    |m, i| m.reframe(|f| f.aspect = i),
                ))
                .child(toggle("Fill window (Z)", m.video.framing.fill, |m| {
                    m.reframe(|f| f.fill = !f.fill)
                }))
                .child(
                    Button::new("Rotate 90° (R)")
                        .kind(ButtonKind::Gray)
                        .on_press(|m: &mut Media| m.reframe(|f| f.turns = (f.turns + 1) % 4))
                        .build(),
                )
                .child(
                    Button::new("Save frame (S)")
                        .kind(ButtonKind::Gray)
                        .on_press(Media::capture)
                        .build(),
                );
        }
        _ => {
            if let Some(t) = m.queue.current_track() {
                body = body
                    .child(text(t.file_name()).font(TextRole::Headline).wrap(3).selectable())
                    .child(fact("Length", format_time(m.duration)));
                if let Some((w, h)) = t.dimensions {
                    let hdr = if t.hdr { " · HDR" } else { "" };
                    body = body.child(fact("Size", format!("{w} × {h}{hdr}")));
                }
                if let Some(d) = &t.format_detail {
                    body = body.child(fact("Format", d.clone()));
                }
                if m.audio_tracks.len() > 1 {
                    body = body.child(section("Audio"));
                    for track in &m.audio_tracks {
                        let i = track.stream_index;
                        body = body.child(line(
                            format!("audio/{i}"),
                            track.label.clone(),
                            None,
                            track.selected,
                            move |m| m.select_audio_track(i),
                        ));
                    }
                }
                let chapters = &m.video.chapters;
                if !chapters.is_empty() {
                    body = body.child(section("Chapters"));
                }
                let here = chapters.iter().rposition(|(at, _)| *at <= m.position);
                for (i, (at, title)) in chapters.iter().enumerate() {
                    let at = *at;
                    body = body.child(line(
                        format!("chapter/{i}"),
                        title.clone(),
                        Some(format_time(at)),
                        here == Some(i),
                        move |m| m.seek(at),
                    ));
                }
            }
        }
    }
    root.child(body)
}
/// A heading in line with the rows under it.
fn section(title: &'static str) -> El<Media> {
    text(title)
        .font(TextRole::Subheadline)
        .color(token::SECONDARY)
        .role(Role::Heading)
        .label(title)
        .pad_y(6.)
}
fn fact(name: &'static str, value: String) -> El<Media> {
    row()
        .h(26.)
        .align(Align::Center)
        .child(text(name).w(75.).color(token::SECONDARY))
        .child(text(value).grow(1.).min_w(0.).selectable())
}
/// One of a list to pick from, with what it starts at on its right.
fn line(
    key: String,
    name: String,
    value: Option<String>,
    here: bool,
    pick: impl Fn(&mut Media) + 'static,
) -> El<Media> {
    let row = row()
        .key(key)
        .h(34.)
        .pad_x(10.)
        .gap(8.)
        .align(Align::Center)
        .radius(8.)
        .role(Role::ListItem)
        .label(name.clone())
        .hovered(|e| e.fill(parts::HOVER))
        .on_press(pick)
        .child(text(name).grow(1.).min_w(0.))
        .children(value.map(|value| {
            text(value)
                .font(TextRole::Footnote)
                .color(token::SECONDARY)
        }));
    parts::chosen(row, here)
}
