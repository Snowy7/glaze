//! Wallpaper Engine's effects by name, each as Glaze draws it: the body of a function of `uv`
//! that calls the step before it. Bodies name that step `PREV`, their mask `MASK` and their flow
//! map `FLOW`; [`crate::scene`] puts the real names in.

use serde_json::Value;

use crate::scene::{num, vec2, vec3};
use crate::texture::Pixels;
use crate::values::{Values, list, number};

pub struct Effect {
    pub body: String,
    /// The picture that says where it works, or which way.
    pub mask: Option<Mask>,
    /// It leaves an opaque layer opaque.
    pub opaque: bool,
}

pub struct Mask {
    pub pixels: Pixels,
    pub channels: usize,
}

/// An effect's numbers by their plain names, its choices, and the size of its layer.
pub struct Settings {
    pub settings: Value,
    pub combos: Value,
    pub size: [f32; 2],
}

impl Settings {
    fn number(&self, key: &str, or: f32) -> f32 {
        self.settings.get(key).and_then(number).unwrap_or(or)
    }
    fn list<const N: usize>(&self, key: &str, or: [f32; N]) -> [f32; N] {
        self.settings.get(key).and_then(list).unwrap_or(or)
    }
    fn combo(&self, key: &str, or: i64) -> i64 {
        Values::default().get(&self.combos, key).and_then(number).map_or(or, |n| n as i64)
    }
}

/// `effects/waterwaves/effect.json` is "waterwaves".
pub fn name(file: &str) -> String {
    let mut parts = file.rsplit('/');
    parts.next();
    parts.next().unwrap_or("").to_lowercase()
}

/// How an effect that can't be shown is named to people.
pub fn spoken(file: &str) -> String {
    let name = name(file).replace(['_', '-'], " ");
    if file.contains("/workshop/") || name.is_empty() { "custom".to_owned() } else { name }
}

/// Settings go by several spellings: `ui_editor_properties_scroll_speed`, `scrollspeed`.
pub fn plain_key(key: &str) -> String {
    key.trim_start_matches("ui_editor_properties_").replace('_', "").to_lowercase()
}

/// The effect called `name`, `None` when Glaze has nothing like it. `read` gets the texture at a
/// place of the effect with as many channels as are needed.
pub fn make(name: &str, s: &Settings, read: &mut dyn FnMut(usize, usize) -> Result<Option<Mask>, String>) -> Result<Option<Effect>, String> {
    let mut mask = None;
    let mut opaque = true;
    let speed = num(s.number("speed", 1.0));
    // The way something goes, from an angle where 0 points up.
    let way = |key: &str| {
        let (sin, cos) = s.number(key, 0.0).sin_cos();
        [sin, -cos]
    };
    let amount = |or: f32| {
        let strength = s.number("strength", or);
        num(strength * strength.abs())
    };
    let aspect = (s.size[0] / s.size[1]).abs();
    let mut masked = |mask: &mut Option<Mask>, at: usize| -> Result<&'static str, String> {
        *mask = read(at, 1)?;
        Ok(if mask.is_some() { " * MASK" } else { "" })
    };
    let body = match name {
        "waterwaves" => {
            let on = masked(&mut mask, 1)?;
            let [x, y] = way("direction");
            format!(
                "let wave = sin(dot(uv, {}) * {} + paper.time * {});\n    let bent = sign(wave) * pow(abs(wave), {});\n    return PREV(uv + {} * bent * {}{on});",
                vec2([x, y]),
                num(s.number("scale", 200.0)),
                num(s.number("speed", 5.0)),
                num(s.number("exponent", 1.0).clamp(0.1, 8.0)),
                vec2([y, -x]),
                amount(0.1),
            )
        }
        "waterripple" => {
            let on = masked(&mut mask, 1)?;
            let scale = s.number("scale", 1.0) * 2.5;
            let [x, y] = way("scrolldirection").map(|part| part * s.number("scrollspeed", 0.0));
            format!(
                "let bend = ripples(uv * {} + {} * paper.time, paper.time * {});\n    return PREV(uv + bend * {}{on});",
                vec2([scale * aspect * s.number("ratio", 1.0), scale]),
                vec2([x, y]),
                num(s.number("animationspeed", 0.15) * 10.0),
                num(s.number("strength", s.number("ripplestrength", 0.1)).powi(2) * 0.3),
            )
        }
        // Two copies run along the flow and take turns, so the jump back is never seen.
        "waterflow" => {
            mask = read(1, 2)?;
            if mask.is_none() {
                return Ok(None);
            }
            format!(
                "let flow = (FLOW - 0.498) * {};\n    let a = fract(paper.time * {});\n    let b = fract(a + 0.5);\n    return mix(PREV(uv - flow * (a - 0.5)), PREV(uv - flow * (b - 0.5)), abs(2.0 * a - 1.0));",
                num(s.number("strength", 1.0) * 0.1),
                num(s.number("speed", 1.0) * 0.5),
            )
        }
        "shake" => {
            mask = read(1, 2)?;
            let [low, high] = s.list("bounds", [0.0, 1.0]);
            let go = if mask.is_some() { "(FLOW - 0.498) * 2.0".to_owned() } else { vec2(way("direction")) };
            format!(
                "let pull = mix({}, {}, 0.5 + 0.5 * sin(paper.time * {} + {}));\n    return PREV(uv + {go} * pull * {});",
                num(low),
                num(high),
                num(s.number("speed", 1.0) * 2.0),
                num(s.number("phase", 0.0)),
                amount(0.1),
            )
        }
        "foliagesway" | "sway" => {
            let on = masked(&mut mask, 1)?;
            let [x, y] = way("scrolldirection");
            let scale = s.number("scale", 1.0).abs().clamp(0.01, 100.0);
            format!(
                "let own = noise(uv * {}) * 6.28 * {};\n    let gust = sin(paper.time * {} + own) + 0.5 * sin(paper.time * {} + own * 1.7 + 1.0);\n    return PREV(uv + {} * gust * {}{on});",
                vec2([scale * 8.0 * aspect, scale * 8.0]),
                num(s.number("phase", 1.0)),
                num(s.number("speed", s.number("speeduv", 1.0))),
                num(s.number("speed", s.number("speeduv", 1.0)) * 1.6),
                vec2(if x == 0.0 { [1.0, 0.25 * s.number("ratio", 1.0)] } else { [x, y] }),
                amount(0.1),
            )
        }
        "pulse" => {
            let on = masked(&mut mask, 1)?;
            let [low, high] = s.list("bounds", [0.0, 1.0]);
            let shape = format!(
                "let beat = pow(0.5 + 0.5 * sin(paper.time * {} + {}), {});\n    let lit = mix({}, {}, beat);\n    let on = clamp({}{on}, 0.0, 1.0);\n    var c = PREV(uv);",
                num(s.number("speed", 3.0)),
                num(s.number("phase", 0.0)),
                num(s.number("power", 1.0).clamp(0.05, 16.0)),
                num(low),
                num(high),
                num(s.number("amount", 1.0)),
            );
            let color = if s.combo("PULSECOLOR", 1) != 0 {
                let (dark, light) = (s.list("tintlow", [1.0; 3]), s.list("tinthigh", [1.0; 3]));
                format!("\n    c = vec4f(c.rgb * mix(vec3f(1.0), mix({}, {}, beat) * lit, on), c.a);", vec3(dark), vec3(light))
            } else {
                String::new()
            };
            let alpha = if s.combo("PULSEALPHA", 0) != 0 {
                opaque = false;
                "\n    c.a = c.a * mix(1.0, lit, on);"
            } else {
                ""
            };
            format!("{shape}{color}{alpha}\n    return c;")
        }
        "scroll" => {
            let [x, y] = ["speedx", "speedy"].map(|key| s.number(key, 0.0));
            let [x, y] = s.list("speed", [x, y]);
            format!("return PREV(fract(uv + {} * paper.time));", vec2([x, y]))
        }
        "opacity" => {
            let on = masked(&mut mask, 1)?;
            opaque = false;
            format!("let c = PREV(uv);\n    return vec4f(c.rgb, c.a * {}{on});", num(s.number("alpha", 1.0).clamp(0.0, 1.0)))
        }
        "tint" => {
            let on = masked(&mut mask, 1)?;
            format!(
                "let c = PREV(uv);\n    return vec4f(mix(c.rgb, blend({}, c.rgb, {}), {}{on}), c.a);",
                s.combo("BLENDMODE", 2),
                vec3(s.list("color", [1.0; 3])),
                num(s.number("alpha", 1.0).clamp(0.0, 1.0)),
            )
        }
        "iris" => {
            let on = masked(&mut mask, 1)?;
            let [x, y] = s.list("scale", [1.0; 2]);
            format!("return PREV(uv + glance(paper.time * {speed}) * {}{on});", vec2([x * 0.02, y * 0.02]))
        }
        "spin" => {
            let on = masked(&mut mask, 1)?;
            let round = vec2([aspect * s.number("ratio", 1.0).clamp(0.01, 100.0), 1.0]);
            let turn = format!("let center = {};\n    let v = turned((uv - center) * {round}, paper.time * {speed}) / {round} + center;", vec2(s.list("center", [0.5; 2])));
            if on.is_empty() {
                opaque = false;
                format!("{turn}\n    let c = PREV(v);\n    return vec4f(c.rgb, c.a * within(v));")
            } else {
                format!("{turn}\n    return mix(PREV(uv), PREV(v), MASK);")
            }
        }
        "transform" => {
            opaque = false;
            let [x, y] = s.list("scale", [1.0; 2]).map(|k| if k.abs() < 0.001 { 1.0 } else { k });
            format!(
                "let v = turned((uv - 0.5 - {}) * {round}, {}) / ({round} * {}) + 0.5;\n    let c = PREV(v);\n    return vec4f(c.rgb, c.a * within(v));",
                vec2(s.list("offset", [0.0; 2])),
                num(-s.number("angle", s.number("rotation", 0.0))),
                vec2([x, y]),
                round = vec2([aspect, 1.0]),
            )
        }
        "depthparallax" => {
            mask = read(1, 1)?;
            if mask.is_none() {
                return Ok(None);
            }
            let [x, y] = s.list("scale", [1.0; 2]);
            let feel = s.number("sensitivity", 1.0) * 0.06;
            format!("return PREV(uv + pointer() * (MASK - {}) * {});", num(s.number("center", 0.3)), vec2([x * feel, y * feel]))
        }
        _ => return Ok(None),
    };
    Ok(Some(Effect { body, mask, opaque }))
}
