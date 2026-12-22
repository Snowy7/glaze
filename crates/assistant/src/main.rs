//! `glaze-assistant`: answers one question from a Glaze app and exits (see `glaze_assist`).
//!
//! It is the only program that reads the person's key and the only one that sends anything, and
//! it does so only while the assistant is on (or while Settings checks it). It reads a line of
//! JSON and the pictures from stdin, and writes one JSON reply to stdout.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod claude;
mod http;
mod local;

use std::io::{BufRead, Read};

use anyhow::{Context, Result, bail, ensure};
use glaze_assist::{Ask, Reply, Request};
use glaze_config::AssistantProvider;

/// Together, before they are encoded.
const MAX_IMAGES: usize = 20 << 20;

fn main() {
    let reply = answer().unwrap_or_else(|e| Reply::Error(format!("{e:#}")));
    println!("{}", serde_json::to_string(&reply).unwrap_or_default());
}

fn answer() -> Result<Reply> {
    let mut input = std::io::stdin().lock();
    let mut head = String::new();
    input.read_line(&mut head)?;
    let config = glaze_config::Config::load().context("Glaze's settings could not be read.")?.assistant;
    match serde_json::from_str(&head).context("The question could not be read.")? {
        Request::Ask { mut ask, images } => {
            ensure!(images.iter().sum::<usize>() <= MAX_IMAGES, "The pictures are too large to send.");
            for size in images {
                let mut image = vec![0; size];
                input.read_exact(&mut image)?;
                ask.images.push(image);
            }
            Ok(Reply::Text(match config.provider {
                AssistantProvider::Off => bail!("The assistant is off. Turn it on in Settings."),
                AssistantProvider::Claude => claude::ask(&ask, config.model.as_deref())?,
                AssistantProvider::Local => local::ask(&ask, config.model.as_deref())?,
            }))
        }
        Request::Check(provider) => {
            let ask = Ask::new("Answer with the word yes.", "Can you read this?");
            match provider {
                AssistantProvider::Off => {}
                AssistantProvider::Claude => drop(claude::ask(&ask, None)?),
                AssistantProvider::Local => ensure!(!local::models()?.is_empty(), "Ollama is running, but it has no model yet. Get one with: ollama pull gemma3"),
            }
            Ok(Reply::Text(String::new()))
        }
        Request::LocalModels => Ok(Reply::Models(local::models()?)),
    }
}
