use anyhow::{Result, ensure};
use glaze_agent::{Answer, Call, SoFar};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Calculate {
    expression: String,
}

pub fn answer(call: &Call, _: SoFar) -> Result<Answer> {
    ensure!(call.tool == "calculate", "Unknown Calculator tool.");
    let Calculate { expression } = call.read()?;
    let answer = crate::engine::calculate(&expression)?;
    Ok(serde_json::json!({"answer": answer}).into())
}
