//! A model on this PC, through Ollama's local server. Nothing leaves the computer.

use anyhow::{Context, Result, ensure};
use glaze_assist::Ask;
use serde_json::{Value, json};

use crate::http::{Exchange, base64};

const SERVER: &str = "http://127.0.0.1:11434";

fn call(method: &str, path: &str, body: &Value) -> Result<Value> {
    let body = if body.is_null() { Vec::new() } else { serde_json::to_vec(body)? };
    let headers = [("Content-Type".to_owned(), "application/json".to_owned())];
    let answer = Exchange { method, url: &format!("{SERVER}{path}"), headers: &headers, body: &body }
        .run()
        .context("Ollama isn't running on this PC. Install it from ollama.com, then try again.")?;
    let value: Value = serde_json::from_slice(&answer.body).unwrap_or_default();
    ensure!(answer.status == 200, "The local model answered with an error: {}", value["error"].as_str().unwrap_or("unknown"));
    Ok(value)
}

pub fn models() -> Result<Vec<String>> {
    let tags = call("GET", "/api/tags", &Value::Null)?;
    Ok(tags["models"].as_array().into_iter().flatten().filter_map(|m| m["name"].as_str().map(str::to_owned)).collect())
}

pub fn ask(ask: &Ask, model: Option<&str>) -> Result<String> {
    let model = match model {
        Some(model) => model.to_owned(),
        None => models()?.into_iter().next().context("Ollama has no model yet. Get one with: ollama pull gemma3")?,
    };
    let mut user = json!({ "role": "user", "content": ask.prompt });
    if !ask.images.is_empty() {
        user["images"] = ask.images.iter().map(|image| base64(image)).collect();
    }
    let mut body = json!({
        "model": model,
        "stream": false,
        "messages": [{ "role": "system", "content": ask.system }, user],
    });
    if let Some(schema) = &ask.schema {
        body["format"] = schema.clone();
    }
    let answer = call("POST", "/api/chat", &body)?;
    answer["message"]["content"].as_str().map(str::to_owned).context("The local model gave no answer.")
}
