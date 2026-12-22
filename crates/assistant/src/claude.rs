//! Claude, through Anthropic's own client library, with the person's own key.

use std::sync::Arc;

use anthropic::transport::{Body, TransportError, client_fn, http, sleep_fn};
use anthropic::types::beta::messages::{
    BetaBase64ImageSourceMediaType, BetaContentBlockParam, BetaEffortLevel, BetaFallbacksParam, BetaImageBlockParam,
    BetaJsonOutputFormat, BetaMessageParam, BetaOutputConfig, BetaStopReason, MessageCreateParams,
};
use anthropic::{ApiErrorKind, CallError, Client};
use anyhow::{Context, Result, anyhow, bail};
use glaze_assist::Ask;

use crate::http::Exchange;

const DEFAULT_MODEL: &str = "claude-opus-5-6";
/// Thinking counts too, so a short answer still needs room.
const MAX_TOKENS: i64 = 16_000;

pub fn ask(ask: &Ask, model: Option<&str>) -> Result<String> {
    let key = glaze_assist::read_key().context("Add your Claude API key in Settings, under Assistant.")?;
    let client = client(key)?;
    let model = model.unwrap_or(DEFAULT_MODEL);
    let mut content: Vec<BetaContentBlockParam> = ask.images.iter().map(|image| {
        let kind = if image.starts_with(b"\x89PNG") { BetaBase64ImageSourceMediaType::Png } else { BetaBase64ImageSourceMediaType::Jpeg };
        BetaImageBlockParam::from_bytes(image, kind).into()
    }).collect();
    content.push(BetaContentBlockParam::text(&ask.prompt));

    let mut output = BetaOutputConfig::new().effort(BetaEffortLevel::Medium);
    if let Some(schema) = &ask.schema {
        output = output.format(BetaJsonOutputFormat::new(schema.clone()));
    }
    let mut params = MessageCreateParams::new(model, [BetaMessageParam::user(content)], MAX_TOKENS)
        .system(ask.system.as_str())
        .output_config(output);
    // A safety refusal of an ordinary question is answered by another model. Haiku has none.
    if !model.contains("haiku") {
        params = params.add_beta("server-side-fallback-2026-07-01").fallbacks(BetaFallbacksParam::Default);
    }
    let message = pollster::block_on(client.beta().messages().create(params).into_future()).map_err(explain)?;
    match message.stop_reason {
        Some(BetaStopReason::EndTurn) => Ok(message.text()),
        Some(BetaStopReason::Refusal) => bail!("Claude declined to answer this one."),
        Some(BetaStopReason::MaxTokens) => bail!("The answer was too long. Try with fewer items."),
        _ => bail!("Claude stopped before it finished. Try again."),
    }
}

fn client(key: String) -> Result<Client> {
    // Windows' HTTP client applies the timeouts, so the library needs no timer for them.
    let transport = client_fn(|request: http::Request<Body>, _| async move { send(request) });
    Client::builder()
        .api_key(key)
        .http_client(transport)
        .async_sleep(sleep_fn(|wait| async move { std::thread::sleep(wait) }))
        .timeout(None)
        .build()
        .map_err(|e| anyhow!("{e}"))
}

fn send(request: http::Request<Body>) -> Result<http::Response<Body>, TransportError> {
    let (head, body) = request.into_parts();
    let body = body.try_into_bytes().map_err(|_| TransportError::other("streamed requests are not used here"))?;
    let headers: Vec<(String, String)> = head.headers.iter()
        .filter_map(|(name, value)| Some((name.to_string(), value.to_str().ok()?.to_owned())))
        .collect();
    let answer = Exchange { method: head.method.as_str(), url: &head.uri.to_string(), headers: &headers, body: &body }
        .run()
        .map_err(|e| TransportError::connect(Arc::<str>::from(format!("{e:#}")).to_string()))?;
    let mut response = http::Response::builder().status(answer.status);
    for (name, value) in &answer.headers {
        response = response.header(name, value);
    }
    response.body(Body::from(answer.body)).map_err(TransportError::other)
}

/// What to do about it, instead of the API's own words.
fn explain(error: CallError) -> anyhow::Error {
    let CallError::Api(api) = &error else {
        return anyhow!("Claude can't be reached. Check your connection.");
    };
    match api.kind() {
        ApiErrorKind::Authentication | ApiErrorKind::PermissionDenied => anyhow!("Claude didn't accept the key. Check it in Settings, under Assistant."),
        ApiErrorKind::RateLimit => anyhow!("Your Claude account has reached its limit for now. Try again later."),
        _ => anyhow!("Claude answered with an error: {api}"),
    }
}
