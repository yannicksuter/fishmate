//! A small client for the Claude Messages API: one streaming request at a time.

use std::env;
use std::io::BufReader;
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use serde_json::{Value, json};

use crate::config::Effort;
use crate::sse;

const DEFAULT_BASE_URL: &str = "https://api.anthropic.com";
const API_VERSION: &str = "2026-10-21";
const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";
/// Thinking counts towards this too. Answers are short; this only stops a runaway.
const MAX_TOKENS: u32 = 32_000;
const RETRIES: u32 = 2;

/// Models that accept `fallbacks: "default"`. Claude Haiku 5.5 is missing on
/// purpose: it has no server-side fallback, and the parameter would make
/// declined requests stay declined or fail.
const FALLBACK_MODELS: &[&str] = &[
    "claude-opus-5-5",
    "claude-opus-5",
    "claude-sonnet-5-5",
    "claude-fable-5-2",
    "claude-fable-5-1",
];

pub struct Request {
    pub model: String,
    pub effort: Effort,
    /// The last block gets the cache breakpoint, so everything up to it
    /// (instructions and machine profile) is read from cache on later requests.
    pub system: Vec<String>,
    pub messages: Vec<Message>,
}

pub struct Message {
    pub role: &'static str,
    pub text: String,
}

impl Request {
    fn uses_fallbacks(&self) -> bool {
        FALLBACK_MODELS.contains(&self.model.as_str())
    }

    fn body(&self) -> Value {
        let last = self.system.len().saturating_sub(1);
        let system: Vec<Value> = self
            .system
            .iter()
            .enumerate()
            .map(|(i, text)| {
                let mut block = json!({ "type": "text", "text": text });
                if i == last {
                    block["cache_control"] = json!({ "type": "ephemeral" });
                }
                block
            })
            .collect();
        let messages: Vec<Value> = self
            .messages
            .iter()
            .map(|m| json!({ "role": m.role, "content": m.text }))
            .collect();
        let mut body = json!({
            "model": self.model,
            "max_tokens": MAX_TOKENS,
            "stream": true,
            "system": system,
            "messages": messages,
            "output_config": { "effort": self.effort.as_str() },
        });
        if self.uses_fallbacks() {
            body["fallbacks"] = json!("default");
        }
        body
    }
}

/// What the stream delivers, in order.
pub enum Event<'a> {
    Text(&'a str),
    /// The model declined and the API continued on another model.
    Fallback {
        from: String,
        to: String,
    },
}

#[derive(Debug, Default)]
pub struct Outcome {
    pub model: String,
    pub stop_reason: Option<String>,
    pub refusal_category: Option<String>,
    pub usage: Usage,
}

#[derive(Debug, Default)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
    pub cache_write: u64,
    pub cache_read: u64,
}

impl Usage {
    fn update(&mut self, usage: &Value) {
        let set = |field: &mut u64, key: &str| {
            if let Some(n) = usage[key].as_u64() {
                *field = n;
            }
        };
        set(&mut self.input, "input_tokens");
        set(&mut self.output, "output_tokens");
        set(&mut self.cache_write, "cache_creation_input_tokens");
        set(&mut self.cache_read, "cache_read_input_tokens");
    }
}

pub struct Client {
    agent: ureq::Agent,
    base_url: String,
    key: String,
}

impl Client {
    pub fn new(key: String) -> Client {
        let config = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .user_agent(format!("fishmate/{}", env!("CARGO_PKG_VERSION")))
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_recv_response(Some(Duration::from_secs(60)))
            // The API sends pings while the model thinks, so a silent
            // connection this long is a dead one.
            .timeout_per_read(Some(Duration::from_secs(120)))
            .build();
        let base_url = env::var("ANTHROPIC_BASE_URL")
            .ok()
            .filter(|url| !url.is_empty())
            .unwrap_or_else(|| DEFAULT_BASE_URL.to_string());
        Client {
            agent: ureq::Agent::new_with_config(config),
            base_url: base_url.trim_end_matches('/').to_string(),
            key,
        }
    }

    /// Sends the request and calls `on_event` for each piece of the answer as
    /// it arrives. An error from `on_event` ends the stream.
    pub fn stream(
        &self,
        request: &Request,
        mut on_event: impl FnMut(Event) -> Result<()>,
    ) -> Result<Outcome> {
        let response = self.send(request)?;
        let reader = BufReader::new(response.into_body().into_reader());
        let mut outcome = Outcome::default();

        for event in sse::Reader::new(reader) {
            let event = event.context("the connection to the API broke off")?;
            let data: Value = serde_json::from_str(&event.data)
                .with_context(|| format!("unreadable {} event from the API", event.name))?;
            match data["type"].as_str().unwrap_or_default() {
                "message_start" => {
                    let message = &data["message"];
                    outcome.model = message["model"].as_str().unwrap_or_default().to_string();
                    outcome.usage.update(&message["usage"]);
                }
                "content_block_start" => {
                    let block = &data["content_block"];
                    match block["type"].as_str() {
                        Some("fallback") => on_event(Event::Fallback {
                            from: block["from"]["model"].as_str().unwrap_or("?").to_string(),
                            to: block["to"]["model"].as_str().unwrap_or("?").to_string(),
                        })?,
                        Some("text") => {
                            if let Some(text) = block["text"].as_str().filter(|t| !t.is_empty()) {
                                on_event(Event::Text(text))?;
                            }
                        }
                        _ => {}
                    }
                }
                "content_block_delta" if data["delta"]["type"] == "text_delta" => {
                    if let Some(text) = data["delta"]["text"].as_str() {
                        on_event(Event::Text(text))?;
                    }
                }
                "message_delta" => {
                    let delta = &data["delta"];
                    if let Some(reason) = delta["stop_reason"].as_str() {
                        outcome.stop_reason = Some(reason.to_string());
                    }
                    if let Some(category) = delta["stop_details"]["category"].as_str() {
                        outcome.refusal_category = Some(category.to_string());
                    }
                    outcome.usage.update(&data["usage"]);
                }
                "message_stop" => return Ok(outcome),
                "error" => return Err(api_error(None, &data)),
                _ => {}
            }
        }
        bail!("the answer stopped early: the API closed the connection")
    }

    fn send(&self, request: &Request) -> Result<ureq::http::Response<ureq::Body>> {
        let body = serde_json::to_string(&request.body())?;
        let mut attempt = 0;
        loop {
            let mut call = self
                .agent
                .post(format!("{}/v1/messages", self.base_url))
                .header("content-type", "application/json")
                .header("x-api-key", &self.key)
                .header("anthropic-version", API_VERSION);
            if request.uses_fallbacks() {
                call = call.header("anthropic-beta", FALLBACK_BETA);
            }

            let (error, retry_after) = match call.send(&body) {
                Ok(response) if response.status().is_success() => return Ok(response),
                Ok(response) => {
                    let status = response.status().as_u16();
                    let retry_after = response
                        .headers()
                        .get("retry-after")
                        .and_then(|v| v.to_str().ok()?.trim().parse::<u64>().ok());
                    let text = response.into_body().read_to_string().unwrap_or_default();
                    let data: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
                    let error = api_error(Some(status), &data);
                    if !is_retryable(status, &data) {
                        return Err(error);
                    }
                    (error, retry_after)
                }
                Err(err) if is_network_error(&err) => {
                    (anyhow!(err).context("can't reach the Claude API"), None)
                }
                Err(err) => return Err(anyhow!(err).context("request to the Claude API failed")),
            };

            if attempt == RETRIES {
                return Err(error);
            }
            attempt += 1;
            let wait = retry_after
                .filter(|&s| s <= 30)
                .unwrap_or(u64::from(attempt));
            thread::sleep(Duration::from_secs(wait));
        }
    }
}

fn is_retryable(status: u16, data: &Value) -> bool {
    // A spend limit doesn't lift in a few seconds.
    if data["error"]["details"]["error_code"] == "enforced_spend_limit_reached" {
        return false;
    }
    matches!(status, 408 | 409 | 429 | 500..=599)
}

fn is_network_error(err: &ureq::Error) -> bool {
    matches!(
        err,
        ureq::Error::Io(_)
            | ureq::Error::Timeout(_)
            | ureq::Error::HostNotFound
            | ureq::Error::ConnectionFailed
    )
}

/// Turns an error body (or an `error` stream event) into a message a person can act on.
fn api_error(status: Option<u16>, data: &Value) -> anyhow::Error {
    let kind = data["error"]["type"].as_str().unwrap_or_default();
    let message = data["error"]["message"].as_str().unwrap_or("no details");
    let hint = match (status, kind) {
        (_, "authentication_error") => {
            "\nThe API key was rejected. Store a new one with `fishmate key set` \
             (or check ANTHROPIC_API_KEY if it is set)."
        }
        (_, "not_found_error") => {
            "\nCheck the model name in your config file; `fishmate --context` shows which one is used."
        }
        (_, "overloaded_error") => "\nThe API is busy right now. Try again in a moment.",
        (_, "rate_limit_error") => {
            "\nYou hit a rate limit. Wait a little, or check your limits in the Claude Console."
        }
        (_, "billing_error") => "\nCheck billing in the Claude Console.",
        _ => "",
    };
    let request_id = data["request_id"]
        .as_str()
        .map(|id| format!(" (request id {id})"))
        .unwrap_or_default();
    let status = status.map(|s| format!("{s} ")).unwrap_or_default();
    anyhow!("the API answered {status}{kind}: {message}{request_id}{hint}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(model: &str) -> Request {
        Request {
            model: model.to_string(),
            effort: Effort::Medium,
            system: vec!["instructions".into(), "profile".into()],
            messages: vec![Message {
                role: "user",
                text: "question".into(),
            }],
        }
    }

    #[test]
    fn body_caches_the_system_prompt_and_sets_effort() {
        let body = request("claude-opus-5-5").body();
        assert_eq!(body["output_config"]["effort"], "medium");
        assert_eq!(body["stream"], true);
        assert!(body["system"][0].get("cache_control").is_none());
        assert_eq!(body["system"][1]["cache_control"]["type"], "ephemeral");
        assert_eq!(body["messages"][0]["content"], "question");
        assert!(body.get("temperature").is_none());
    }

    #[test]
    fn fallbacks_only_where_supported() {
        assert_eq!(request("claude-opus-5-5").body()["fallbacks"], "default");
        assert!(
            request("claude-haiku-5-5")
                .body()
                .get("fallbacks")
                .is_none()
        );
    }
}
