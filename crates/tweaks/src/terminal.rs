//! Windows Terminal in the theme's colors, through the folder it has for what other programs add
//! ("fragments"). Its own settings file is only read, for the profiles in it: a color scheme
//! someone chose there themselves still counts. Taking the file away brings back what was.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use glaze_config::Color;
use serde_json::{Value, json};
use windows::Win32::Storage::Packaging::Appx::GetPackagesByPackageFamily;
use windows::core::{HSTRING, PWSTR};

const NAME: &str = "Glaze";
/// Terminal from the Store, and its preview.
const FAMILIES: [&str; 2] = ["Microsoft.WindowsTerminal_8wekyb3d8bbwe", "Microsoft.WindowsTerminalPreview_8wekyb3d8bbwe"];
/// Windows PowerShell, the command prompt and PowerShell 7, which need not be in the settings.
const PROFILES: [&str; 3] =
    ["{61c54bbd-c2c6-5271-96e7-009a87ff44bf}", "{0caa0dad-35be-5f56-a8ff-afceeeaa6101}", "{574e775e-4f2a-5b96-ac1e-a2962a402336}"];

#[derive(Debug, Clone, PartialEq)]
pub struct Colors {
    pub background: Color,
    pub text: Color,
    pub accent: Color,
    /// More of the theme's, where it has them.
    pub more: Vec<Color>,
}

/// Shows it in these colors, or in its own again. Whether anything changed.
pub fn set(colors: Option<&Colors>) -> Result<bool> {
    let local = PathBuf::from(std::env::var_os("LOCALAPPDATA").context("LOCALAPPDATA is not set")?);
    set_in(&local, colors, reads_again_safely)
}

/// Whether an open Terminal can be told to read its settings. Before 1.23 it crashed when that
/// met a window of it that was just opening or closing (each had a thread of its own; its pull
/// request 18215): those show new colors when they start again.
fn reads_again_safely(family: &str) -> bool {
    let (mut count, mut length) = (0, 0);
    let family = HSTRING::from(family);
    // SAFETY: with no buffers, it only says how large they have to be.
    let _ = unsafe { GetPackagesByPackageFamily(&family, &mut count, None, &mut length, None) };
    let mut names = vec![PWSTR::null(); count as usize];
    let mut text = vec![0u16; length as usize];
    // SAFETY: both buffers have the sizes it asked for; the names point into `text`.
    let found = unsafe { GetPackagesByPackageFamily(&family, &mut count, Some(names.as_mut_ptr()), &mut length, Some(PWSTR(text.as_mut_ptr()))) };
    let text = String::from_utf16_lossy(&text);
    let mut names = text.split('\0').filter(|name| !name.is_empty()).peekable();
    found.is_ok() && names.peek().is_some() && names.all(|name| version(name) >= Some((1, 23)))
}

/// Of a package's full name: `Microsoft.WindowsTerminal_1.25.3551.0_x64__8wekyb3d8bbwe`.
fn version(package: &str) -> Option<(u32, u32)> {
    let mut parts = package.split('_').nth(1)?.split('.').map(str::parse);
    Some((parts.next()?.ok()?, parts.next()?.ok()?))
}

fn set_in(local: &Path, colors: Option<&Colors>, reads_again_safely: impl Fn(&str) -> bool) -> Result<bool> {
    let folder = local.join(r"Microsoft\Windows Terminal\Fragments").join(NAME);
    let file = folder.join("glaze.json");
    let packaged = FAMILIES.map(|family| (family, local.join("Packages").join(family).join(r"LocalState\settings.json")));
    // One that was unpacked by hand has its settings here.
    let unpacked = local.join(r"Microsoft\Windows Terminal\settings.json");
    match colors {
        Some(colors) => {
            let mut profiles: Vec<String> = PROFILES.map(str::to_owned).into();
            for id in packaged.iter().map(|(_, path)| path).chain([&unpacked]).filter_map(|path| std::fs::read_to_string(path).ok()).flat_map(|text| ids(&text)) {
                if !profiles.contains(&id) {
                    profiles.push(id);
                }
            }
            let profiles: Vec<_> = profiles.iter().map(|id| json!({"updates": id, "colorScheme": NAME})).collect();
            let text = serde_json::to_string_pretty(&json!({"schemes": [scheme(colors)], "profiles": profiles}))?;
            if std::fs::read_to_string(&file).is_ok_and(|now| now == text) {
                return Ok(false);
            }
            std::fs::create_dir_all(&folder)?;
            std::fs::write(&file, text)?;
        }
        None if folder.exists() => std::fs::remove_dir_all(&folder)?,
        None => return Ok(false),
    }
    // An open Terminal reads everything again when the time of its settings changes, not when
    // that of a fragment does.
    for (_, path) in packaged.iter().filter(|(family, path)| path.is_file() && reads_again_safely(family)) {
        let touched = std::fs::File::options().append(true).open(path).and_then(|file| file.set_modified(std::time::SystemTime::now()));
        if let Err(error) = touched {
            log::debug!("Terminal shows the new colors when it starts again: {error}");
        }
    }
    Ok(true)
}

/// The profiles in Terminal's settings. They may hold comments, so this only looks for the ids.
fn ids(settings: &str) -> Vec<String> {
    let after = settings.split("\"guid\"").skip(1);
    let found = after.filter_map(|rest| rest.trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?.split('"').next());
    found.filter(|id| id.len() == 38 && id.starts_with('{') && id.ends_with('}')).map(str::to_lowercase).collect()
}

/// Red, green, yellow, blue, purple and cyan are the theme's own colors where it has one near
/// enough, else one as strong and as bright as those. All can be read on the background.
fn scheme(colors: &Colors) -> Value {
    let Colors { background, text, accent, more } = colors;
    let dark = background.luminance() < 0.179;
    let text = readable(*text, *background, 7.0);
    let own: Vec<_> = more.iter().chain([accent]).map(|color| oklch(*color)).filter(|[_, chroma, _]| *chroma > 0.06).collect();
    let middle = |index: usize, else_: f32| {
        let mut values: Vec<_> = own.iter().map(|color| color[index]).collect();
        values.sort_by(f32::total_cmp);
        values.get(values.len() / 2).copied().unwrap_or(else_)
    };
    let (light, chroma) = (middle(0, if dark { 0.75 } else { 0.5 }), middle(1, 0.12).clamp(0.08, 0.17));
    let hues = [("red", "Red", 22.0), ("green", "Green", 142.0), ("yellow", "Yellow", 88.0), ("blue", "Blue", 256.0), ("purple", "Purple", 312.0), ("cyan", "Cyan", 200.0)];
    let mut table = json!({
        "name": NAME,
        "background": background.hex(),
        "foreground": text.hex(),
        "cursorColor": accent.hex(),
        "selectionBackground": accent.over(*background, 0.35).hex(),
        "black": text.over(*background, 0.16).hex(),
        "white": text.over(*background, 0.82).hex(),
        // What was typed before is suggested in this one.
        "brightBlack": readable(text.over(*background, 0.5), *background, 3.0).hex(),
        "brightWhite": Color(if dark { [255; 3] } else { [0; 3] }).over(text, 0.4).hex(),
    });
    for (name, bright, hue) in hues {
        let apart = |other: f32| ((other - hue + 540.0).rem_euclid(360.0) - 180.0).abs();
        let near = own.iter().min_by(|a, b| apart(a[2]).total_cmp(&apart(b[2]))).filter(|color| apart(color[2]) < 28.0);
        let [l, c, h] = near.copied().unwrap_or([light, chroma, hue]);
        let color = |l, c| readable(rgb([l, c, h]), *background, 4.0).hex();
        table[name] = json!(color(l, c));
        table[format!("bright{bright}")] = json!(color(if dark { l + 0.06 } else { l - 0.06 }, c));
    }
    table
}

fn ratio(a: Color, b: Color) -> f32 {
    let (a, b) = (a.luminance(), b.luminance());
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The same hue, as much lighter or darker as reading it there takes.
fn readable(color: Color, on: Color, least: f32) -> Color {
    let [mut l, c, h] = oklch(color);
    let step = if on.luminance() < 0.179 { 0.02 } else { -0.02 };
    let mut color = color;
    while ratio(color, on) < least && (0.0..=1.0).contains(&l) {
        l += step;
        color = rgb([l, c, h]);
    }
    color
}

/// Lightness, strength and hue in degrees, as seen (OKLCH, Björn Ottosson).
fn oklch(color: Color) -> [f32; 3] {
    let [r, g, b] = color.0.map(|v| {
        let v = f32::from(v) / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    });
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    let a = 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s;
    let b = 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s;
    [0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s, a.hypot(b), b.atan2(a).to_degrees().rem_euclid(360.0)]
}

fn rgb([l, c, h]: [f32; 3]) -> Color {
    let (b, a) = h.to_radians().sin_cos();
    let (a, b) = (a * c, b * c);
    let long = (l + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
    let middle = (l - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
    let short = (l - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
    let linear = [
        4.076_741_7 * long - 3.307_711_6 * middle + 0.230_969_94 * short,
        -1.268_438 * long + 2.609_757_4 * middle - 0.341_319_38 * short,
        -0.004_196_086_3 * long - 0.703_418_6 * middle + 1.707_614_7 * short,
    ];
    Color(linear.map(|v| {
        let v = v.clamp(0.0, 1.0);
        let v = if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
        (v * 255.0).round() as u8
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use glaze_config::themes::{THEMES, color};

    #[test]
    fn every_theme_makes_colors_that_can_be_read_and_told_apart() {
        for theme in &THEMES {
            let colors = Colors {
                background: color(theme.surface),
                text: color(theme.text),
                accent: color(theme.accent),
                more: theme.more.map(color).into(),
            };
            let scheme = scheme(&colors);
            let get = |name: &str| Color::parse(scheme[name].as_str().unwrap()).unwrap();
            let names = ["red", "green", "yellow", "blue", "purple", "cyan"];
            for (i, name) in names.into_iter().enumerate() {
                assert!(ratio(get(name), colors.background) >= 3.9, "{} {name}", theme.name);
                for other in &names[i + 1..] {
                    assert_ne!(get(name), get(other), "{} {name} {other}", theme.name);
                }
            }
            assert!(ratio(get("brightBlack"), colors.background) >= 2.9, "{}", theme.name);
            assert_eq!(scheme.as_object().unwrap().len(), 21);
        }
        let mocha = THEMES.iter().find(|theme| theme.id == "catppuccin-mocha").unwrap();
        let colors = Colors { background: color(mocha.surface), text: color(mocha.text), accent: color(mocha.accent), more: mocha.more.map(color).into() };
        let scheme = scheme(&colors);
        assert_eq!([&scheme["red"], &scheme["green"], &scheme["blue"], &scheme["purple"]], ["#f38ba8", "#a6e3a1", "#89b4fa", "#cba6f7"]);
    }

    #[test]
    fn a_package_says_its_version() {
        assert_eq!(version("Microsoft.WindowsTerminal_1.18.10301.0_x64__8wekyb3d8bbwe"), Some((1, 18)));
        assert!(version("Microsoft.WindowsTerminalPreview_1.26.1.0_arm64__8wekyb3d8bbwe") >= Some((1, 23)));
        assert!(version("Terminal") < Some((1, 23)));
        assert!(!reads_again_safely("Glaze.NoSuchPackage_8wekyb3d8bbwe"));
    }

    #[test]
    fn it_is_shown_through_a_file_of_its_own_and_taken_away_again() -> Result<()> {
        let local = std::env::temp_dir().join(format!("glaze-terminal-{}", std::process::id()));
        let settings = local.join(r"Packages\Microsoft.WindowsTerminal_8wekyb3d8bbwe\LocalState\settings.json");
        std::fs::create_dir_all(settings.parent().unwrap())?;
        let own = "{ // mine\n \"profiles\": { \"list\": [ { \"guid\": \"{51855CB2-8CCE-5362-8F54-464B92B32386}\", \"name\": \"Ubuntu\", }, ] }, }";
        std::fs::write(&settings, own)?;
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        std::fs::File::options().append(true).open(&settings)?.set_modified(old)?;

        let theme = &THEMES[0];
        let colors = Colors { background: color(theme.surface), text: color(theme.text), accent: color(theme.accent), more: Vec::new() };
        assert!(set_in(&local, Some(&colors), |_| false)?);
        assert!(!set_in(&local, Some(&colors), |_| true)?, "it is there already");
        assert_eq!(std::fs::metadata(&settings)?.modified()?, old, "an old Terminal is left alone while it is open");
        assert!(set_in(&local, None, |_| false)?);
        assert!(set_in(&local, Some(&colors), |_| true)?);
        let file = local.join(r"Microsoft\Windows Terminal\Fragments\Glaze\glaze.json");
        let written: Value = serde_json::from_str(&std::fs::read_to_string(&file)?)?;
        let updates: Vec<_> = written["profiles"].as_array().unwrap().iter().map(|p| p["updates"].as_str().unwrap()).collect();
        assert_eq!(updates.len(), 4);
        assert_eq!(updates[3], "{51855cb2-8cce-5362-8f54-464b92b32386}");
        assert_eq!(std::fs::read_to_string(&settings)?, own);
        assert!(std::fs::metadata(&settings)?.modified()? > old, "an open Terminal takes it at once");

        assert!(set_in(&local, None, |_| true)?);
        assert!(!file.exists() && !set_in(&local, None, |_| true)?);
        std::fs::remove_dir_all(&local)?;
        Ok(())
    }
}
