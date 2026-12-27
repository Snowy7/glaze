//! What the person's own agents can ask of Photos (`glaze_agent`, `--agent`): edits, always saved
//! as a new copy. The original is only ever read.
use crate::{
    edit::Changes,
    frame::{self, Behind, Frame, PAPERS},
};
use anyhow::{Context, Result, bail, ensure};
use glaze_agent::{Answer, Call, Picture, SoFar};
use glaze_app::{
    files,
    glaze_ui::Image,
    picture::{self, Format},
};
use serde::Deserialize;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub fn answer(call: &Call, so_far: SoFar) -> Result<Answer> {
    match call.tool.as_str() {
        "photo_edit" => edit(&call.read()?, so_far),
        other => bail!("Photos has no tool {other}."),
    }
}

#[derive(Deserialize, Default, Clone)]
#[serde(deny_unknown_fields, default)]
struct Edit {
    paths: Vec<PathBuf>,
    turn: u32,
    mirror: bool,
    straighten: f32,
    crop: Option<[f32; 4]>,
    auto: bool,
    exposure: f32,
    contrast: f32,
    color: f32,
    warmth: f32,
    background: Option<String>,
    longest: Option<u32>,
    format: Option<Ending>,
}

#[derive(Deserialize, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum Ending {
    Jpg,
    Png,
    Webp,
}

fn edit(input: &Edit, so_far: SoFar) -> Result<Answer> {
    ensure!(!input.paths.is_empty(), "Which pictures?");
    for path in &input.paths {
        ensure!(path.is_absolute() && path.is_file() && picture::is_picture(path), "{} is not a picture here.", path.display());
    }
    let mut written = Vec::new();
    let mut shown = None;
    for path in &input.paths {
        let done = one(input, path);
        // Say what is there already, so that nothing is made twice.
        let (copy, image) = done.with_context(|| match written.as_slice() {
            [] => path.display().to_string(),
            some => format!("{} (saved before it: {})", path.display(), json!(some)),
        })?;
        written.push(copy);
        if shown.is_none() {
            shown = Some(Picture::jpeg(&picture::encode_copy(&smaller(image, 1024), Format::Jpeg, 0.8, None)?));
        }
        so_far(json!({"saved": written}));
    }
    Ok(Answer { value: json!({"saved": written}), pictures: shown.into_iter().collect(), then: Vec::new() })
}

fn one(input: &Edit, path: &Path) -> Result<(PathBuf, Image)> {
    let original = picture::open(path)?.image;
    let changes = input.changes((original.width, original.height))?;
    let desktop = match &changes.frame {
        Some(Frame { behind: Behind::Desktop, .. }) => {
            Some(Arc::new(frame::desktop().context("The desktop has no picture; choose another background.")?))
        }
        _ => None,
    };
    let mut image = changes.finish(&original, desktop)?;
    if let Some(longest) = input.longest {
        image = smaller(image, longest);
    }
    let format = match input.format {
        Some(Ending::Jpg) => Format::Jpeg,
        Some(Ending::Png) => Format::Png,
        Some(Ending::Webp) => {
            ensure!(picture::webp_encoder(), "Windows cannot write WebP here. The WebP extension from the Microsoft Store adds it.");
            Format::Webp
        }
        None => Format::of(path),
    };
    let ending = match format {
        Format::Jpeg => "jpg",
        Format::Png => "png",
        Format::Webp => "webp",
    };
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let copy = files::free_name(path.parent().context("no folder")?, &format!("{stem} edited"), ending)?;
    // The camera's details stay with a copy of the same kind, as in Photos.
    let details = (format == Format::Jpeg && Format::of(path) == Format::Jpeg).then_some(path);
    picture::write(&picture::encode_copy(&image, format, 0.92, details)?, &copy)?;
    Ok((copy, image))
}

fn smaller(image: Image, longest: u32) -> Image {
    let side = image.width.max(image.height);
    if side <= longest {
        return image;
    }
    let scaled = |n: u32| (u64::from(n) * u64::from(longest) / u64::from(side)).max(1) as u32;
    picture::cover(&image, scaled(image.width), scaled(image.height))
}

impl Edit {
    fn changes(&self, size: (u32, u32)) -> Result<Changes> {
        let mut changes = Changes::new(size);
        ensure!(self.turn % 90 == 0, "turn is 90, 180 or 270.");
        for _ in 0..self.turn / 90 % 4 {
            changes.turn(true);
        }
        if self.mirror {
            changes.flip();
        }
        ensure!(self.straighten.abs() <= 45., "straighten is from -45 to 45.");
        changes.angle = self.straighten;
        let light = &mut changes.light;
        light.auto = if self.auto { 1. } else { 0. };
        for (name, value, to) in [
            ("exposure", self.exposure, &mut light.exposure),
            ("contrast", self.contrast, &mut light.contrast),
            ("color", self.color, &mut light.saturation),
            ("warmth", self.warmth, &mut light.warmth),
        ] {
            ensure!((-1. ..=1.).contains(&value), "{name} is from -1 to 1.");
            *to = value;
        }
        if let Some([left, top, right, bottom]) = self.crop {
            ensure!(
                0. <= left && left < right && right <= 1. && 0. <= top && top < bottom && bottom <= 1.,
                "crop is left, top, right and bottom, each from 0 to 1."
            );
            let (w, h) = changes.size;
            changes.crop = glaze_app::glaze_ui::Rect::new(left * w, top * h, (right - left) * w, (bottom - top) * h);
        }
        if let Some(name) = &self.background {
            let behind = match name.as_str() {
                "blurred" => Behind::Itself,
                "desktop" => Behind::Desktop,
                name => Behind::Paper(
                    PAPERS.iter().position(|paper| paper.name.eq_ignore_ascii_case(name)).with_context(|| format!("There is no background {name}."))?,
                ),
            };
            changes.frame = Some(Frame { behind, ..Frame::default() });
        }
        ensure!(changes != Changes::new(size) || self.longest.is_some() || self.format.is_some(), "Say what to change.");
        Ok(changes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_edit_is_a_new_copy() -> Result<()> {
        let folder = std::env::temp_dir().join(format!("glaze-agent-photo-{}", std::process::id()));
        std::fs::create_dir_all(&folder)?;
        let path = folder.join("a.png");
        // Dark on the left, light on the right.
        let pixels = (0..40 * 20).flat_map(|i| if i % 40 < 20 { [40, 40, 40, 255] } else { [200, 200, 200, 255] }).collect();
        picture::save(&Image { width: 40, height: 20, pixels }, &path)?;
        let before = std::fs::read(&path)?;

        let input = Edit { paths: vec![path.clone()], turn: 90, crop: Some([0., 0., 1., 0.5]), ..Default::default() };
        let answer = edit(&input, &|_| {})?;
        assert_eq!(answer.value["saved"], json!([folder.join("a edited.png")]));
        assert_eq!(answer.pictures.len(), 1);
        let made = picture::open(&folder.join("a edited.png"))?.image;
        assert_eq!((made.width, made.height), (20, 20), "turned first, then cut to its upper half");
        assert_eq!(made.pixel(10, 10)[0], 40, "which was the left");

        let small = Edit { paths: vec![path.clone()], longest: Some(10), format: Some(Ending::Jpg), ..Default::default() };
        edit(&small, &|_| {})?;
        let made = picture::open(&folder.join("a edited.jpg"))?.image;
        assert_eq!((made.width, made.height), (10, 5));

        assert!(edit(&Edit { paths: vec![path.clone()], ..Default::default() }, &|_| {}).is_err(), "nothing to do");
        assert!(edit(&Edit { paths: vec![path.clone()], crop: Some([0.5, 0., 0.2, 1.]), ..Default::default() }, &|_| {}).is_err());
        assert_eq!(std::fs::read(&path)?, before);
        std::fs::remove_dir_all(folder)?;
        Ok(())
    }
}
