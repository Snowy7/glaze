use crate::{app::App, view::small};
use glaze_app::{
    glaze_ui::{
        Op, Point, Rect, Role, TextRole,
        el::{
            self, Align, Axis, Clipboard, El, Handled, KeyCode, PointerPhase, col, row, text, token,
        },
    },
    kit::Slider,
};
use glaze_calc::Curve;
use std::collections::BTreeSet;
const X: usize = 23;
type Pair = (f64, f64);
pub struct Graph {
    pub equations: Vec<String>,
    values: [f64; 26],
    center: Pair,
    scale: f64,
    cursor: Option<Pair>,
}
impl Default for Graph {
    fn default() -> Self {
        Self {
            equations: vec!["y = x^2 - 3".into(), "a*sin(b*x)".into()],
            values: [1.; 26],
            center: (0., 0.),
            scale: 32.,
            cursor: None,
        }
    }
}
impl Graph {
    pub fn reset_view(&mut self) {
        self.center = (0., 0.);
        self.scale = 32.;
        self.cursor = None;
    }
    fn zoom(&mut self, factor: f64) {
        self.scale = (self.scale * factor).clamp(1., 2000.);
        self.cursor = None
    }
    fn pan(&mut self, x: f64, y: f64) {
        self.center.0 -= x / self.scale;
        self.center.1 += y / self.scale;
        self.cursor = None
    }
}

#[derive(Clone, Copy)]
struct Mark(&'static str, f64, f64);
impl Mark {
    fn label(self) -> String {
        format!("{}  ({}, {})", self.0, num(self.1), num(self.2))
    }
}
fn num(n: f64) -> String {
    if n.abs() < 0.000005 {
        return "0".into();
    }
    format!("{n:.5}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .into()
}

pub fn inspect(expression: &str) -> anyhow::Result<glaze_agent::Answer> {
    use anyhow::{Context, ensure};
    let format = crate::engine::Format::default();
    ensure!(expression.lines().count() <= 4, "Use up to four equations.");
    let curves = expression
        .lines()
        .map(|s| {
            let (_, expr) = s
                .split_once('=')
                .context("Use y = followed by an expression.")?;
            Curve::parse(&format.normalize(expr)).context("Check the equation.")
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    let points = marks(&curves, [1.; 26], (0., 0.), (20., 20.))
        .into_iter()
        .map(Mark::label)
        .collect::<Vec<_>>();
    Ok(serde_json::json!({"points":points,"range":[-10,10],"parameters":1}).into())
}

fn marks(curves: &[Curve], values: [f64; 26], center: Pair, span: Pair) -> Vec<Mark> {
    let mut found = vec![];
    let dx = span.0 / 384.;
    for (i, curve) in curves.iter().enumerate() {
        let at = |x| {
            let mut v = values;
            v[X] = x;
            curve.at(&v).unwrap_or(f64::NAN)
        };
        for j in 0..=i {
            let difference = |x| {
                if i == j {
                    at(x)
                } else {
                    let mut v = values;
                    v[X] = x;
                    at(x) - curves[j].at(&v).unwrap_or(f64::NAN)
                }
            };
            let mut prev = f64::NAN;
            let mut before = f64::NAN;
            for k in -192..=192 {
                if found.len() >= 64 {
                    return found;
                }
                let x = center.0 + k as f64 * dx;
                let y = difference(x);
                let mut record = |kind, x| {
                    let y = at(x);
                    if (y - center.1).abs() < span.1 / 2.
                        && !found
                            .iter()
                            .any(|m: &Mark| m.0 == kind && (m.1 - x).abs() < dx / 100.)
                    {
                        found.push(Mark(kind, x, y))
                    }
                };
                if y.is_finite() && prev.is_finite() && ((y == 0. && prev != 0.) || y * prev < 0.) {
                    let (mut l, mut r) = (x - dx, x);
                    for _ in 0..38 {
                        let mid = (l + r) / 2.;
                        if difference(mid) * prev > 0. {
                            l = mid
                        } else {
                            r = mid
                        }
                    }
                    if difference(r).abs() < 1e-6 {
                        record(if i == j { "Zero" } else { "Crossing" }, r)
                    }
                }
                if (prev - before) * (y - prev) < 0.
                    || (y == prev && before != prev && before.is_finite())
                {
                    let high = prev > before;
                    let (mut l, mut r) = (x - 2. * dx, x);
                    for _ in 0..42 {
                        let a = (2. * l + r) / 3.;
                        let b = (l + 2. * r) / 3.;
                        if (difference(a) < difference(b)) == high {
                            l = a
                        } else {
                            r = b
                        }
                    }
                    let p = (l + r) / 2.;
                    if i == j {
                        record(if high { "Maximum" } else { "Minimum" }, p)
                    }
                    if difference(p).abs() < 1e-9 {
                        record(if i == j { "Zero" } else { "Crossing" }, p)
                    }
                }
                before = prev;
                prev = y;
            }
        }
    }
    found
}

pub fn view(m: &App) -> El<App> {
    let g = &m.graph;
    let (w, h) = m.window.size();
    let width = w - 24.;
    let height = (h * 0.55).min(h - 268.);
    let (cx, cy) = g.center;
    let scale = g.scale;
    let span = (width as f64 / scale, height as f64 / scale);
    let mut letters = BTreeSet::new();
    let mut curves = vec![];
    let mut colors = vec![];
    let mut fields = col().gap(3.).h(0.).grow(1.).scroll(Axis::Vertical);
    for (i, s) in g.equations.iter().enumerate() {
        let expr = m.format.normalize(s);
        let expr = expr.split_once('=').map_or(expr.as_str(), |(_, rhs)| rhs);
        if let Some(c) = Curve::parse(expr) {
            letters.extend(c.letters().filter(|k| *k != X));
            colors.push(i);
            curves.push(c)
        }
        fields = fields.child(
            row()
                .gap(6.)
                .align(Align::Center)
                .child(
                    el::paint(move |f, r, _| {
                        let c = f.theme.color;
                        f.fill(
                            r,
                            r.width() / 2.,
                            [c.accent, c.success, c.label, c.warning][i],
                        )
                    })
                    .size(9.),
                )
                .child(
                    el::text_input(format!("curve/{i}"))
                        .label(format!("Equation {}", i + 1))
                        .value(s.clone())
                        .placeholder("y = x")
                        .max_len(128)
                        .h(32.)
                        .pad_x(6.)
                        .w(0.)
                        .grow(1.)
                        .on_input(move |m: &mut App, s| {
                            m.graph.equations[i] = s.into();
                            m.graph.cursor = None
                        })
                        .on_submit(|m, _| add(m)),
                )
                .child(
                    small("−", move |m| {
                        m.graph.equations.remove(i);
                    })
                    .key(format!("remove/{i}"))
                    .label("Remove equation")
                    .disabled(g.equations.len() == 1),
                ),
        );
    }
    let values = g.values;
    for i in letters {
        let name = char::from(b'a' + i as u8).to_string();
        fields = fields.child(
            row()
                .align(Align::Center)
                .gap(6.)
                .h(32.)
                .child(text(format!("{name} = {}", num(values[i]))).w(80.))
                .child(
                    Slider::new(name.clone(), (values[i] as f32 + 10.) / 20.)
                        .step(0.005)
                        .key(name)
                        .on_change(move |m: &mut App, v| {
                            m.graph.values[i] = ((v as f64 * 200.).round() - 100.) / 10.
                        })
                        .build()
                        .w(0.)
                        .grow(1.),
                ),
        )
    }
    let points = marks(&curves, values, g.center, span);
    let mut strip = row().h(32.).gap(5.).scroll(Axis::Horizontal);
    let mut highlight = None;
    if let Some((px, py)) = g.cursor {
        let mut v = values;
        v[X] = cx + px / scale;
        if let Some(y) = curves.iter().filter_map(|c| c.at(&v)).min_by(|a, b| {
            ((a - cy) * scale + py)
                .abs()
                .total_cmp(&((b - cy) * scale + py).abs())
        }) && (y - cy).abs() < span.1 / 2.
        {
            highlight = Some(Mark("Point", v[X], y));
        }
    }
    for p in highlight.iter().chain(points.iter()) {
        let label = p.label();
        let value = label.clone();
        strip = strip.child(
            small(&label, move |m| {
                if !m.window.is_headless() {
                    el::SystemClipboard.set(&value)
                }
            })
            .tooltip("Copy coordinates")
            .fill(token::WELL),
        )
    }
    if points.is_empty() && highlight.is_none() {
        strip = strip.child(text("Point at a curve to read it").color(token::SECONDARY))
    }
    let plot = el::paint(move |f, r, _| {
        let color = f.theme.color;
        let (ox, oy) = (r.left + r.width() / 2., r.top + r.height() / 2.);
        let k = r.width() as f64 / span.0;
        let pos =
            |x: f64, y: f64| Point::new(ox + ((x - cx) * k) as f32, oy - ((y - cy) * k) as f32);
        let step = 2f64.powf((48. / scale).log2().ceil());
        for vertical in [true, false] {
            let (c, range) = if vertical { (cx, span.0) } else { (cy, span.1) };
            for i in
                ((c - range / 2.) / step).ceil() as i64..=((c + range / 2.) / step).floor() as i64
            {
                let n = i as f64 * step;
                let p = pos(n, n);
                let (a, b) = if vertical {
                    (Point::new(p.x, r.top), Point::new(p.x, r.bottom))
                } else {
                    (Point::new(r.left, p.y), Point::new(r.right, p.y))
                };
                f.push(Op::Line {
                    from: a,
                    to: b,
                    width: 1.,
                    color: if i == 0 {
                        color.secondary
                    } else {
                        color.separator
                    },
                });
                let (x, y) = if vertical {
                    (p.x + 4., r.bottom - f.px(20.))
                } else {
                    (r.left + 3., p.y + 2.)
                };
                if x + f.px(36.) < r.right && y + f.px(16.) < r.bottom {
                    f.label(
                        x,
                        y,
                        &num(n),
                        TextRole::Footnote,
                        color.secondary,
                        f.px(36.),
                    );
                }
            }
        }
        for (i, curve) in curves.iter().enumerate() {
            let mut prev = None;
            let count = width.ceil().min(1400.) as usize;
            for j in 0..=count {
                let mut v = values;
                v[X] = cx + (j as f64 / count as f64 - 0.5) * span.0;
                let p = curve
                    .at(&v)
                    .map(|y| pos(v[X], y))
                    .filter(|p| p.y >= r.top && p.y <= r.bottom);
                if let (Some(a), Some(b)) = (prev, p) {
                    f.push(Op::Line {
                        from: a,
                        to: b,
                        width: f.px(2.),
                        color: [color.accent, color.success, color.label, color.warning][colors[i]],
                    })
                }
                prev = p;
            }
        }
        for p in points.iter().chain(highlight.iter()) {
            let at = pos(p.1, p.2);
            let d = f.px(if p.0 == "Point" { 6. } else { 4. });
            f.fill(
                Rect::new(at.x - d, at.y - d, 2. * d, 2. * d),
                d,
                color.label,
            )
        }
    })
    .h(height)
    .w_full()
    .fill(token::WELL)
    .role(Role::Image)
    .label("Graph. Drag to move or scroll to zoom.")
    .key("plot")
    .focusable()
    .on_pointer(|m: &mut App, e, _| {
        match e.phase {
            PointerPhase::Move => m.graph.pan(e.delta.x as f64, e.delta.y as f64),
            PointerPhase::Hover => {
                m.graph.cursor = Some((
                    (e.local.x - e.size.0 / 2.) as f64,
                    (e.local.y - e.size.1 / 2.) as f64,
                ))
            }
            _ => return false,
        }
        true
    })
    .on_wheel(|m, e, _| {
        m.graph.zoom(1.2f64.powf(e.delta as f64));
        true
    })
    .on_key(|m, k, _| {
        match k {
            KeyCode::LEFT => m.graph.pan(24., 0.),
            KeyCode::RIGHT => m.graph.pan(-24., 0.),
            KeyCode::UP => m.graph.pan(0., 24.),
            KeyCode::DOWN => m.graph.pan(0., -24.),
            _ => return Handled::No,
        }
        Handled::Yes
    });
    col()
        .h(0.)
        .grow(1.)
        .gap(6.)
        .child(plot)
        .child(strip)
        .child(fields)
}
pub fn add(m: &mut App) {
    let n = m.graph.equations.len();
    if n < 4 {
        m.graph.equations.push(String::new());
        m.window.focus(format!("curve/{n}"))
    }
}
pub fn controls(m: &App) -> El<App> {
    row()
        .child(small("−", |m| m.graph.zoom(0.8)).label("Zoom out"))
        .child(small("+", |m| m.graph.zoom(1.25)).label("Zoom in"))
        .child(small("Reset", |m| m.graph.reset_view()))
        .child(
            small("Add", add)
                .label("Add equation")
                .disabled(m.graph.equations.len() >= 4),
        )
}

#[test]
fn landmarks() {
    let curves = ["x^2-3", "x", "1/(x-1)"].map(|s| Curve::parse(s).unwrap());
    let m = marks(&curves, [1.; 26], (0., 0.), (12., 12.));
    assert!(m.iter().any(|p| p.label() == "Minimum  (0, -3)"));
    assert!(m.iter().any(|p| p.label() == "Zero  (1.73205, 0)"));
    assert!(
        m.iter()
            .any(|p| p.label() == "Crossing  (2.30278, 2.30278)")
    );
    assert!(!m.iter().any(|p| p.label() == "Zero  (1, 0)"));
}
