//! Colors typed as `#ff8800`, `rgb(255, 136, 0)` or `hsl(32, 100%, 50%)`, shown and written in
//! the other ways.

use super::answer::Answer;

pub fn answer(query: &str) -> Option<Answer> {
    let rgb = parse(query)?;
    let [hex, rgb_text, hsl_text, oklch_text] = [hex(rgb), rgb_css(rgb), hsl_css(rgb), oklch_css(rgb)];
    Some(Answer {
        color: Some(rgb),
        others: vec![("RGB", rgb_text), ("HSL", hsl_text), ("OKLCH", oklch_text)],
        ..Answer::new(query, "Color", hex, "HEX")
    })
}

fn parse(text: &str) -> Option<[u8; 3]> {
    let text = text.trim().to_ascii_lowercase();
    if let Some(digits) = text.strip_prefix('#') {
        let short = matches!(digits.len(), 3 | 4);
        if !(short || matches!(digits.len(), 6 | 8)) || !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let part = |i: usize| {
            let at = if short { &digits[i..=i] } else { &digits[2 * i..2 * i + 2] };
            u8::from_str_radix(at, 16).ok().map(|v| if short { v * 17 } else { v })
        };
        return Some([part(0)?, part(1)?, part(2)?]);
    }
    let (name, rest) = text.split_once('(')?;
    let values: Vec<f32> = rest
        .strip_suffix(')')?
        .split([',', ' ', '/'])
        .filter(|v| !v.is_empty())
        .map(|v| v.trim_end_matches(['%', 'g', 'e', 'd']).parse().ok())
        .collect::<Option<_>>()?;
    let [a, b, c] = *values.get(..3)? else { return None };
    match name.trim() {
        "rgb" | "rgba" => [a, b, c].iter().all(|v| (0.0..=255.0).contains(v)).then(|| [a, b, c].map(|v| v.round() as u8)),
        "hsl" | "hsla" => ((0.0..=360.0).contains(&a) && (0.0..=100.0).contains(&b) && (0.0..=100.0).contains(&c)).then(|| {
            let (s, l) = (b / 100.0, c / 100.0);
            let k = |n: f32| (n + a / 30.0) % 12.0;
            let chroma = s * l.min(1.0 - l);
            [0.0, 8.0, 4.0].map(|n| ((l - chroma * (k(n) - 3.0).min(9.0 - k(n)).clamp(-1.0, 1.0)) * 255.0).round() as u8)
        }),
        _ => None,
    }
}

fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

fn rgb_css([r, g, b]: [u8; 3]) -> String {
    format!("rgb({r}, {g}, {b})")
}

fn hsl_css(rgb: [u8; 3]) -> String {
    let [r, g, b] = rgb.map(|v| f32::from(v) / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let (l, d) = ((max + min) / 2.0, max - min);
    let s = if d == 0.0 { 0.0 } else { d / (1.0 - (2.0 * l - 1.0).abs()) };
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    format!("hsl({:.0}, {:.0}%, {:.0}%)", h * 60.0, s * 100.0, l * 100.0)
}

/// Björn Ottosson's Oklab, from linear light.
fn oklch_css(rgb: [u8; 3]) -> String {
    let [r, g, b] = rgb.map(|v| {
        let v = f32::from(v) / 255.0;
        if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    });
    let l = (0.412_221_47 * r + 0.536_332_54 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    let light = 0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s;
    let a = 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s;
    let b = 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s;
    let chroma = a.hypot(b);
    let hue = if chroma < 0.000_5 { 0.0 } else { b.atan2(a).to_degrees().rem_euclid(360.0) };
    format!("oklch({:.1}% {chroma:.3} {hue:.1})", light * 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_are_read_and_written_every_way() {
        let orange = answer("#f80").unwrap();
        assert_eq!((orange.color, orange.value.as_str()), (Some([255, 136, 0]), "#FF8800"));
        assert_eq!(orange.others[0].1, "rgb(255, 136, 0)");
        assert_eq!(orange.others[1].1, "hsl(32, 100%, 50%)");
        assert_eq!(answer("rgb(255, 136, 0)").unwrap().value, "#FF8800");
        assert_eq!(answer("hsl(210, 100%, 50%)").unwrap().value, "#0080FF");
        assert_eq!(answer("#ffffff").unwrap().others[2].1, "oklch(100.0% 0.000 0.0)");
        assert!(["#ff", "#gggggg", "rgb(300, 0, 0)", "hello(1, 2, 3)", "fff"].iter().all(|q| answer(q).is_none()));
    }
}
