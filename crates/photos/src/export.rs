//! Encode one picture at a time. The preview is the real encoder's byte count.
use crate::app::{Message, Photos};
use anyhow::{Context, Result, ensure};
use glaze_app::{
    files,
    glaze_ui::{
        Image, ShadowLevel, TextRole,
        el::{self, Align, Justify, col, row, text, token},
    },
    kit::{Button, ButtonKind, Checkbox, Segmented, Slider},
    picture::{self, Format},
};
use std::{io::Write, path::PathBuf, sync::Arc, time::Duration};

#[derive(Clone)]
pub struct Export {
    paths: Arc<Vec<PathBuf>>,
    edited: Option<Arc<Image>>,
    pub generation: u64,
    pub pending: bool,
    pub saving: bool,
    pub estimate: String,
    pub webp: bool,
    pub format: Format,
    quality: f32,
    percent: bool,
    amount: String,
    keep: bool,
}

impl Export {
    pub fn new(paths: Vec<PathBuf>, edited: Option<Image>, generation: u64) -> Self {
        let format = paths.first().map_or(Format::Png, |p| Format::of(p));
        Self {
            paths: Arc::new(paths),
            edited: edited.map(Arc::new),
            generation,
            pending: true,
            saving: false,
            estimate: "Calculating size…".into(),
            webp: false,
            format,
            quality: 0.9,
            percent: true,
            amount: "100".into(),
            keep: false,
        }
    }

    fn encode(&self, path: Option<&std::path::Path>) -> Result<(Vec<u8>, u64)> {
        let original;
        let image = if let Some(image) = &self.edited {
            image.as_ref()
        } else {
            original = picture::open(path.context("Choose a picture")?)?.image;
            &original
        };
        let bytes = path.and_then(|p| p.metadata().ok()).map_or(0, |m| m.len());
        let amount = self.amount.parse::<u32>().context("Enter a whole number")?;
        ensure!(
            amount > 0 && (!self.percent || amount <= 100),
            "Enter a percentage from 1 to 100 or a positive length."
        );
        let k = if self.percent {
            amount as f64 / 100.
        } else {
            (amount as f64 / image.width.max(image.height) as f64).min(1.)
        };
        let scaled;
        let image = if k < 1. {
            let side = |n: u32| (n as f64 * k).round().max(1.) as u32;
            scaled = picture::cover(image, side(image.width), side(image.height));
            &scaled
        } else {
            image
        };
        Ok((
            picture::encode_copy(image, self.format, self.quality, path.filter(|_| self.keep))?,
            bytes,
        ))
    }

    pub fn preview(&self) -> Result<String> {
        let (encoded, bytes) = self.encode(self.paths.first().map(|p| p.as_path()))?;
        let sample = if self.paths.len() > 1 { "First picture   " } else { "" };
        let before = if bytes > 0 {
            format!("{} → ", files::size(bytes))
        } else {
            String::new()
        };
        Ok(format!("{sample}{before}{}", files::size(encoded.len() as u64)))
    }

    pub fn save(&self) -> Result<Vec<PathBuf>> {
        let ending = match self.format {
            Format::Png => "png",
            Format::Jpeg => "jpg",
            Format::Webp => "webp",
        };
        let mut written = vec![];
        for i in 0..self.paths.len().max(1) {
            let from = self.paths.get(i);
            let path = if let Some(from) = from
                && Format::of(from) == self.format
            {
                crate::app::copy_name(Some(from))?
            } else if let Some(from) = from {
                let stem = from.file_stem().unwrap_or_default().to_string_lossy();
                files::free_name(
                    from.parent().context("Choose a folder")?,
                    &format!("{stem} edited"),
                    ending,
                )?
            } else {
                let folder = files::known(&windows::Win32::UI::Shell::FOLDERID_Screenshots)
                    .or_else(|| files::known(&windows::Win32::UI::Shell::FOLDERID_Pictures))
                    .context("Choose a pictures folder")?;
                files::free_name(&folder, "Screenshot", ending)?
            };
            let (encoded, _) = self
                .encode(from.map(|p| p.as_path()))
                .with_context(|| format!("{} saved. Could not encode picture {}.", i, i + 1))?;
            let mut file = std::fs::File::create_new(&path)?;
            if let Err(e) = file.write_all(&encoded).and_then(|_| file.sync_all()) {
                drop(file);
                let _ = std::fs::remove_file(&path);
                return Err(e.into());
            }
            written.push(path);
        }
        Ok(written)
    }

    pub fn view(&self) -> el::Overlay<Photos> {
        let generation = self.generation;
        let mut names = vec!["PNG", "JPEG"];
        if self.webp {
            names.push("WebP");
        }
        let mut body = col()
            .w(388.)
            .radius(16.)
            .pad(22.)
            .gap(12.)
            .shadow_level(ShadowLevel::Dialog)
            .fill(el::Paint::Theme(|t| t.color.elevated.with_alpha(1.)))
            .child(
                text(if self.paths.len() > 1 {
                    format!("Save {} copies", self.paths.len())
                } else {
                    "Save a copy".into()
                })
                .font(TextRole::Title3),
            )
            .child(
                Segmented::new("Format", names, self.format as usize)
                    .key("format")
                    .on_change(|m: &mut Photos, i| {
                        m.change_export(|e| e.format = [Format::Png, Format::Jpeg, Format::Webp][i])
                    })
                    .build(),
            );
        if self.format != Format::Png {
            body = body
                .child(text(format!("Quality   {:.0}%", self.quality * 100.)).font(TextRole::Callout))
                .child(
                    Slider::new(format!("Quality   {:.0}%", self.quality * 100.), self.quality)
                        .key("quality")
                        .on_change(|m: &mut Photos, q| m.change_export(|e| e.quality = q.max(0.01)))
                        .build(),
                );
        }
        body = body.child(
            row()
                .align(Align::Center)
                .gap(12.)
                .child(
                    Segmented::new("Size", ["Percent", "Longest side"], usize::from(!self.percent))
                        .key("units")
                        .on_change(|m: &mut Photos, i| {
                            m.change_export(|e| {
                                e.percent = i == 0;
                                e.amount = if e.percent { "100" } else { "1920" }.into();
                            })
                        })
                        .build()
                        .grow(1.),
                )
                .child(
                    el::text_input("amount")
                        .label("Size")
                        .value(self.amount.clone())
                        .select_all_on_focus()
                        .max_len(5)
                        .on_input(|m: &mut Photos, v| m.change_export(|e| e.amount = v.into()))
                        .w(68.)
                        .h(32.)
                        .pad_x(8.)
                        .fill(token::FILL)
                        .radius(7.),
                ),
        );
        if self.format == Format::Jpeg
            && !self.paths.is_empty()
            && self.paths.iter().all(|p| Format::of(p) == Format::Jpeg)
        {
            body = body.child(
                Checkbox::new("Keep camera and location details", self.keep)
                    .on_toggle(|m: &mut Photos| m.change_export(|e| e.keep = !e.keep))
                    .build(),
            );
        } else {
            body = body.child(
                text("Camera and location details removed")
                    .font(TextRole::Callout)
                    .color(token::SECONDARY),
            );
        }
        body = body.child(text(self.estimate.clone()).wrap(2).color(token::SECONDARY));
        if self.pending {
            body = body.child(
                el::el()
                    .absolute(0., 0.)
                    .key(format!("estimate/{generation}"))
                    .on_timeout(Duration::from_millis(160), |m: &mut Photos| {
                        if let Some(e) = &mut m.export {
                            e.pending = false;
                            m.estimates.keep(0);
                            m.estimates.push(e.clone());
                        }
                    }),
            );
        }
        body = body.child(
            row()
                .gap(8.)
                .justify(Justify::End)
                .child(
                    Button::new("Cancel")
                        .kind(ButtonKind::Gray)
                        .disabled(self.saving)
                        .on_press(Photos::cancel_export)
                        .build(),
                )
                .child(
                    Button::new(if self.saving { "Saving…" } else { "Save" })
                        .key("confirm-export")
                        .disabled(self.saving)
                        .on_press(|m: &mut Photos| {
                            if let Some(e) = &mut m.export {
                                e.saving = true;
                                let job = e.clone();
                                m.handle.spawn("export", move |h| h.send(Message::Exported(job.save())));
                            }
                        })
                        .build(),
                ),
        );
        el::dialog(body).on_dismiss(Photos::cancel_export)
    }
}

#[test]
fn batch_uses_the_preview_encoder_and_never_replaces_an_original() -> Result<()> {
    let dir = std::env::temp_dir().join(format!("glaze-export-{}", std::process::id()));
    std::fs::create_dir(&dir)?;
    let image = Image {
        width: 36,
        height: 18,
        pixels: [49, 92, 193, 255].repeat(36 * 18),
    };
    let inputs = vec![dir.join("Dawn.png"), dir.join("Dusk.png")];
    let source = picture::encode(&image, Format::Png)?;
    for p in &inputs {
        std::fs::write(p, &source)?;
    }
    let mut job = Export::new(inputs.clone(), None, 1);
    job.format = Format::Jpeg;
    job.percent = false;
    job.amount = "18".into();
    let estimate = job.preview()?;
    let paths = job.save()?;
    assert_eq!(paths.len(), 2);
    assert!(estimate.ends_with(&files::size(paths[0].metadata()?.len())));
    for p in paths {
        let pic = picture::open(&p)?.image;
        assert_eq!((pic.width, pic.height), (18, 9));
        std::fs::remove_file(p)?;
    }
    for p in inputs {
        assert_eq!(std::fs::read(&p)?, source);
        std::fs::remove_file(p)?;
    }
    std::fs::remove_dir(dir)?;
    Ok(())
}

#[test]
fn keep_metadata_is_opt_in_and_preserves_camera_model() -> Result<()> {
    let dir = std::env::temp_dir().join(format!("glaze-metadata-{}", std::process::id()));
    std::fs::create_dir(&dir)?;
    let image = Image {
        width: 48,
        height: 32,
        pixels: [20, 10, 128, 255].repeat(48 * 32),
    };
    let mut bytes = picture::encode(&image, Format::Jpeg)?;
    // JPEG APP1 with one little-endian TIFF ASCII entry, tag 272 (model).
    let exif = b"Exif\0\0II*\0\x08\0\0\0\x01\0\x10\x01\x02\0\x06\0\0\0\x1a\0\0\0\0\0\0\0Comet\0";
    let mut app = vec![255, 225];
    app.extend_from_slice(&((exif.len() + 2) as u16).to_be_bytes());
    app.extend_from_slice(exif);
    bytes.splice(2..2, app);
    let path = dir.join("Source.jpg");
    std::fs::write(&path, bytes)?;
    let mut job = Export::new(vec![path.clone()], None, 0);
    for keep in [false, true] {
        job.keep = keep;
        let saved = job.save()?.remove(0);
        let info = picture::open(&saved)?.details;
        anyhow::ensure!(
            info.camera.as_deref() == keep.then_some("Comet"),
            "Metadata retention {keep} produced {:?}",
            info.camera
        );
        std::fs::remove_file(saved)?;
    }
    std::fs::remove_file(path)?;
    std::fs::remove_dir(dir)?;
    Ok(())
}
