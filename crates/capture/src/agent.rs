use anyhow::{Result, ensure};
use glaze_agent::{Answer, Call, SoFar};
use glaze_app::{ocr, picture};
use serde::Deserialize;
use serde_json::json;
use std::path::PathBuf;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Read {
    path: PathBuf,
}

pub fn answer(call: &Call, _: SoFar) -> Result<Answer> {
    ensure!(call.tool == "capture_read", "Unknown Capture tool.");
    let Read { path } = call.read()?;
    ensure!(path.is_absolute() && path.is_file(), "Give the full path to a picture.");
    let image = picture::open(&path)?.image;
    let codes = crate::codes::read(&image);
    let mut result = json!({"codes": codes});
    match ocr::recognize(&image) {
        Ok(words) => result["text"] = ocr::text(&words).into(),
        Err(error) => result["text_error"] = error.to_string().into(),
    }
    Ok(result.into())
}
