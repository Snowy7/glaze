use crate::{
    app::App,
    glaze::Reading,
    sample::{Kind, Sample},
};
use glaze_app::{
    files::size,
    glaze_ui::{
        Op, Point, Role, TextRole,
        el::{self, Align, Axis, El, col, row, text, token},
    },
    kit::{Button, ButtonKind, Segmented},
    parts,
};
use std::collections::{HashMap, VecDeque};

pub fn percent(v: Option<f64>) -> String {
    v.map_or_else(|| "—".into(), |n| format!("{n:.1}%"))
}
pub fn rate(v: Option<f64>) -> String {
    v.map_or_else(|| "—".into(), |n| format!("{}/s", size(n as u64)))
}

struct Metric {
    name: String,
    subtitle: String,
    value: Option<f64>,
    rate: bool,
    facts: Vec<(&'static str, String)>,
}
impl Metric {
    fn label(&self) -> String {
        if self.rate {
            rate(self.value)
        } else {
            percent(self.value)
        }
    }
}
fn metrics(s: &Sample) -> Vec<Metric> {
    let time = s.uptime;
    let mut metrics = vec![
        Metric {
            name: "CPU".into(),
            subtitle: format!("{} logical processors", s.cores.len()),
            value: s.cpu,
            rate: false,
            facts: vec![
                (
                    "Speed",
                    if s.speed > 0. {
                        format!("{:.2} GHz", s.speed / 1000.)
                    } else {
                        "—".into()
                    },
                ),
                ("Processes", s.tasks.len().to_string()),
                (
                    "Threads",
                    s.tasks.iter().map(|p| p.threads).sum::<u32>().to_string(),
                ),
                (
                    "Handles",
                    s.tasks
                        .iter()
                        .map(|p| p.handles as u64)
                        .sum::<u64>()
                        .to_string(),
                ),
                (
                    "Up time",
                    format!(
                        "{}d {}h {}m",
                        time / 86400,
                        time / 3600 % 24,
                        time / 60 % 60
                    ),
                ),
            ],
        },
        Metric {
            name: "Memory".into(),
            subtitle: format!("{} installed", size(s.physical)),
            value: (s.physical > 0).then_some(100. - 100. * s.free as f64 / s.physical as f64),
            rate: false,
            facts: vec![
                ("In use", size(s.physical.saturating_sub(s.free))),
                ("Available", size(s.free)),
                ("Cached", size(s.cached)),
                ("Committed", size(s.committed)),
                ("Commit limit", size(s.limit)),
            ],
        },
    ];
    for d in &s.devices {
        let facts = match d.kind {
            Kind::Disk => vec![
                ("Read", rate(Some(d.read))),
                ("Write", rate(Some(d.write))),
                ("Type", d.model.clone()),
            ],
            Kind::Network => vec![
                ("Receive", rate(Some(d.read))),
                ("Send", rate(Some(d.write))),
            ],
            Kind::Gpu => vec![("Utilization", percent(Some(d.value)))],
        };
        metrics.push(Metric {
            name: d.name.clone(),
            subtitle: d.model.clone(),
            value: Some(d.value),
            rate: d.kind != Kind::Gpu,
            facts,
        });
    }
    metrics
}

#[derive(Default)]
pub struct History(HashMap<String, VecDeque<f64>>);
impl History {
    pub fn push(&mut self, s: &Sample) {
        let local = Reading::from(s, &[]);
        let mut values = metrics(s)
            .into_iter()
            .map(|m| (m.name, m.value))
            .collect::<Vec<_>>();
        values.push(("Glaze CPU".into(), Some(local.cpu)));
        values.push(("Resident".into(), Some(local.resident as f64)));
        values.extend(
            s.cores
                .iter()
                .enumerate()
                .map(|(i, v)| (format!("core-{i}"), Some(*v))),
        );
        self.0
            .retain(|k, _| values.iter().any(|(name, _)| k == name));
        for (name, value) in values {
            let line = self.0.entry(name).or_default();
            if line.len() == 60 {
                line.pop_front();
            }
            line.push_back(value.unwrap_or(-1.));
        }
    }
    fn ceiling(&self, key: &str) -> f64 {
        self.0
            .get(key)
            .into_iter()
            .flatten()
            .copied()
            .fold(1., f64::max)
            * 1.12
    }
    fn graph(&self, key: &str, max: f64, large: bool) -> El<App> {
        let values = self.0.get(key).cloned().unwrap_or_default();
        el::paint(move |f, r, _| {
            let color = f.theme.color.accent;
            if large {
                for i in 0..=4 {
                    let y = r.top + i as f32 * r.height() / 4.;
                    f.push(Op::Line {
                        from: Point::new(r.left, y),
                        to: Point::new(r.right, y),
                        width: 1.,
                        color: f.theme.color.separator,
                    });
                }
            }
            let width = f.px(if large { 2. } else { 1.5 });
            // The main graph rounds corners between readings. Don't invent peaks between samples.
            let steps = if large { 4 } else { 1 };
            let point = |i: f32, v: f64| {
                Point::new(
                    r.left + ((60 - values.len()) as f32 + i) * r.width() / 59.,
                    r.bottom - width - (v / max).clamp(0., 1.) as f32 * (r.height() - width * 2.),
                )
            };
            for i in 1..values.len() {
                let (a, b) = (values[i - 1], values[i]);
                if a < 0. || b < 0. {
                    continue;
                }
                let x = (i - 1) as f32;
                let mut from = point(x, a);
                for j in 1..=steps {
                    let t = j as f64 / steps as f64;
                    let to = point(x + t as f32, a + (b - a) * t * t * (3. - 2. * t));
                    f.push(Op::Line {
                        from,
                        to,
                        width,
                        color,
                    });
                    from = to;
                }
            }
        })
        .role(Role::Image)
        .label(format!("{key}, last 60 seconds"))
    }
}
fn metric(label: &str, value: String) -> El<App> {
    col()
        .gap(4.)
        .min_w(0.)
        .child(
            text(label.to_string())
                .font(TextRole::Footnote)
                .color(token::SECONDARY),
        )
        .child(text(value.clone()).tooltip(value).font(TextRole::Title3))
}
pub fn performance(m: &App) -> El<App> {
    let all = metrics(&m.sample);
    let current = all.iter().find(|v| v.name == m.device).unwrap_or(&all[0]);
    let compact = m.window.size().0 < 1020.;
    let mut side = col()
        .w(if compact { 172. } else { 212. })
        .h_full()
        .scroll(Axis::Vertical)
        .gap(4.);
    for item in &all {
        let key = item.name.clone();
        let label = item.label();
        let chart = m.history.graph(
            &key,
            if item.rate {
                m.history.ceiling(&key)
            } else {
                100.
            },
            false,
        );
        let active = key == current.name;
        let tile = row()
            .key(format!("device/{key}"))
            .h(68.)
            .gap(12.)
            .pad_x(10.)
            .radius(10.)
            .align(Align::Center)
            .role(Role::Button)
            .label(format!("{key} {label}"))
            .tooltip(key.clone())
            .child(chart.w(if compact { 42. } else { 64. }).h(32.))
            .child(
                col()
                    .w(0.)
                    .grow(1.)
                    .gap(3.)
                    .child(text(key.clone()).font(TextRole::Headline))
                    .child(text(label).font(TextRole::Footnote).color(token::SECONDARY)),
            )
            .on_press(move |m: &mut App| m.device = key.clone());
        side = side.child(parts::chosen(tile, active));
    }
    let mut top = row()
        .align(Align::Center)
        .gap(12.)
        .child(
            col()
                .w(0.)
                .grow(1.)
                .child(
                    text(current.name.clone())
                        .tooltip(current.name.clone())
                        .font(TextRole::Title1),
                )
                .child(
                    text(current.subtitle.clone())
                        .font(TextRole::Callout)
                        .color(token::SECONDARY),
                ),
        )
        .child(text(current.label()).font(TextRole::Title1));
    let cpu = current.name == "CPU";
    if cpu && !m.sample.cores.is_empty() {
        top = top.child(
            Segmented::new("CPU graphs", ["Total", "Cores"], m.cores as usize)
                .key("cores")
                .on_change(|m: &mut App, i| m.cores = i == 1)
                .build()
                .w(136.),
        );
    }
    let ceiling = if current.rate {
        m.history.ceiling(&current.name)
    } else {
        100.
    };
    let height = (m.window.size().1 - 365.).max(112.);
    let plot = if cpu && m.cores && !m.sample.cores.is_empty() {
        let count = m.sample.cores.len();
        let cols = (count as f32).sqrt().ceil() as usize;
        let rows = count.div_ceil(cols);
        el::grid(cols as u16).gap(7.).children((0..count).map(|i| {
            m.history
                .graph(&format!("core-{i}"), 100., false)
                .h((height / rows as f32 - 7.).max(40.))
                .fill(parts::SIDE)
                .radius(5.)
                .tooltip(format!("Processor {i} · {:.1}%", m.sample.cores[i]))
        }))
    } else {
        m.history
            .graph(&current.name, ceiling, true)
            .w_full()
            .h(height)
    };
    let detail = col()
        .w(0.)
        .grow(1.)
        .h_full()
        .scroll(Axis::Vertical)
        .gap(16.)
        .child(top)
        .child(
            row()
                .child(
                    text("Last 60 seconds")
                        .font(TextRole::Footnote)
                        .color(token::SECONDARY)
                        .grow(1.),
                )
                .child(
                    text(if current.rate {
                        rate(Some(ceiling))
                    } else {
                        "100%".into()
                    })
                    .font(TextRole::Footnote)
                    .color(token::SECONDARY),
                ),
        )
        .child(plot)
        .child(
            el::grid(3)
                .gap(20.)
                .children(current.facts.iter().map(|(k, v)| metric(k, v.clone()))),
        );
    row()
        .h(0.)
        .grow(1.)
        .pad_y(10.)
        .gap(if compact { 18. } else { 30. })
        .child(side)
        .child(detail)
}
pub fn glaze(m: &App) -> El<App> {
    let v = Reading::from(&m.sample, &[]);
    let chart = |key: &str, value: String| {
        row()
            .w(0.)
            .grow(1.)
            .gap(16.)
            .align(Align::Center)
            .child(metric(key, value))
            .child(
                m.history
                    .graph(key, m.history.ceiling(key), false)
                    .h(38.)
                    .w(0.)
                    .grow(1.),
            )
    };
    let mut panel = col().gap(12.).child(
        row()
            .gap(32.)
            .child(chart("Glaze CPU", format!("{:.2}%", v.cpu)))
            .child(chart("Resident", size(v.resident)))
            .child(metric("Private", size(v.private))),
    );
    let label = if let Some(r) = &m.measurement {
        format!("Measuring · {} s", 10usize.saturating_sub(r.readings.len()))
    } else {
        ["Measure 10 s", "Compare 10 s", "New baseline"][m.reports.len()].to_string()
    };
    let mut actions = row()
        .align(Align::Center)
        .gap(8.)
        .child(
            Button::new(label)
                .key("measure")
                .disabled(m.paused || m.busy || m.measurement.is_some())
                .on_press(App::measure)
                .build(),
        )
        .child(
            Button::new("Review efficiency")
                .key("efficiency")
                .kind(ButtonKind::Gray)
                .on_press(|m: &mut App| m.efficiency(false))
                .build(),
        )
        .child(
            Button::new(if m.restore {
                "Restore indexing"
            } else {
                "Reduce indexing"
            })
            .key("index")
            .kind(ButtonKind::Gray)
            .on_press(App::index)
            .build(),
        );
    if m.history_id.is_some() {
        actions = actions.child(
            Button::new("Undo")
                .kind(ButtonKind::Plain)
                .key("undo")
                .on_press(|m: &mut App| m.efficiency(true))
                .build(),
        );
    }
    panel = panel.child(actions);
    for (i, r) in m.reports.iter().enumerate() {
        panel = panel.child(
            text(format!(
                "{}    PC {:.2}%    Glaze {:.2}%    {} resident    {} private    {} hosts {:.2}%",
                ["First", "Next"][i],
                r.pc,
                r.cpu,
                size(r.resident),
                size(r.private),
                r.hosts,
                r.service
            ))
            .font(TextRole::Callout)
            .wrap(2),
        );
    }
    if let [a, b] = m.reports.as_slice() {
        let sign = if b.private >= a.private { "+" } else { "−" };
        panel = panel.child(
            text(format!(
                "Change    Glaze {:+.2} pp    Private {sign}{}    Services {:+.2} pp",
                b.cpu - a.cpu,
                size(b.private.abs_diff(a.private)),
                b.service - a.service
            ))
            .font(TextRole::Callout),
        );
    }
    panel.pad_y(8.)
}
