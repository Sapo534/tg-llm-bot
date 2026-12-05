use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::config::Config;

/// A single message in the OpenAI-compatible chat format.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChatMessage {
    pub role: String,
    pub content: String,
}

impl ChatMessage {
    pub fn system(content: impl Into<String>) -> Self {
        Self {
            role: "system".into(),
            content: content.into(),
        }
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self {
            role: "user".into(),
            content: content.into(),
        }
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        Self {
            role: "assistant".into(),
            content: content.into(),
        }
    }
}

#[derive(Serialize)]
struct ChatRequest<'a> {
    model: &'a str,
    messages: &'a [ChatMessage],
    temperature: f32,
    max_tokens: u32,
    thinking: Thinking,
    stream: bool,
}

#[derive(Serialize)]
struct Thinking {
    #[serde(rename = "type")]
    kind: &'static str,
}

#[derive(Deserialize)]
struct ChatResponse {
    choices: Vec<Choice>,
}

#[derive(Deserialize)]
struct Choice {
    message: ResponseMessage,
}

#[derive(Deserialize)]
struct ResponseMessage {
    content: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum LlmError {
    #[error("could not build HTTP client: {0}")]
    HttpClient(#[source] reqwest::Error),
    #[error("HTTP request failed: {0}")]
    Request(#[source] reqwest::Error),
    #[error("API returned status {status}: {body}")]
    Api { status: u16, body: String },
    #[error("could not decode API response: {0}")]
    Decode(#[source] reqwest::Error),
    #[error("API returned no content")]
    EmptyResponse,
}

/// Thin client for the DeepSeek (OpenAI-compatible) chat completions API.
#[derive(Clone)]
pub struct LlmClient {
    http: reqwest::Client,
    api_key: String,
    url: String,
    model: String,
    temperature: f32,
    max_tokens: u32,
    thinking: bool,
}

impl LlmClient {
    pub fn new(cfg: &Config) -> Result<Self, LlmError> {
        let http = reqwest::Client::builder()
            .timeout(cfg.request_timeout)
            .connect_timeout(Duration::from_secs(10))
            .user_agent(concat!("tg-llm-bot/", env!("CARGO_PKG_VERSION")))
            .build()
            .map_err(LlmError::HttpClient)?;

        Ok(Self {
            http,
            api_key: cfg.api_key.clone(),
            url: format!("{}/chat/completions", cfg.base_url.trim_end_matches('/')),
            model: cfg.model.clone(),
            temperature: cfg.temperature,
            max_tokens: cfg.max_tokens,
            thinking: cfg.thinking,
        })
    }

    /// Sends the full conversation and returns the assistant's reply.
    ///
    /// Retries once on transient failures (network errors, 429, 5xx).
    pub async fn complete(&self, messages: &[ChatMessage]) -> Result<String, LlmError> {
        let mut last_error = None;

        for attempt in 0..2 {
            if attempt > 0 {
                tokio::time::sleep(Duration::from_millis(700)).await;
            }

            match self.try_complete(messages).await {
                Ok(reply) => return Ok(reply),
                Err(err) if is_retryable(&err) => {
                    tracing::warn!(attempt, error = %err, "transient LLM error, retrying");
                    last_error = Some(err);
                }
                Err(err) => return Err(err),
            }
        }

        Err(last_error.expect("retry loop always stores an error"))
    }

    async fn try_complete(&self, messages: &[ChatMessage]) -> Result<String, LlmError> {
        let body = ChatRequest {
            model: &self.model,
            messages,
            temperature: self.temperature,
            max_tokens: self.max_tokens,
            thinking: Thinking {
                kind: if self.thinking { "enabled" } else { "disabled" },
            },
            stream: false,
        };

        let response = self
            .http
            .post(&self.url)
            .bearer_auth(&self.api_key)
            .json(&body)
            .send()
            .await
            .map_err(LlmError::Request)?;

        let status = response.status();
        if !status.is_success() {
            let body = response.text().await.unwrap_or_default();
            return Err(LlmError::Api {
                status: status.as_u16(),
                body: truncate(&body, 500),
            });
        }

        let parsed: ChatResponse = response.json().await.map_err(LlmError::Decode)?;
        parsed
            .choices
            .into_iter()
            .next()
            .and_then(|choice| choice.message.content)
            .map(|content| content.trim().to_owned())
            .filter(|content| !content.is_empty())
            .ok_or(LlmError::EmptyResponse)
    }
}

fn is_retryable(err: &LlmError) -> bool {
    match err {
        LlmError::Request(_) => true,
        LlmError::Api { status, .. } => *status == 429 || *status >= 500,
        _ => false,
    }
}

fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_owned()
    } else {
        let mut out: String = text.chars().take(max_chars).collect();
        out.push('…');
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_successful_response() {
        let raw = r#"{
            "id": "chatcmpl-1",
            "choices": [{
                "index": 0,
                "finish_reason": "stop",
                "message": { "role": "assistant", "content": "  Привет!  " }
            }]
        }"#;

        let parsed: ChatResponse = serde_json::from_str(raw).unwrap();
        let content = parsed
            .choices
            .into_iter()
            .next()
            .and_then(|c| c.message.content)
            .unwrap();

        assert_eq!(content.trim(), "Привет!");
    }

    #[test]
    fn tolerates_missing_content() {
        let raw = r#"{"choices":[{"message":{"role":"assistant"}}]}"#;
        let parsed: ChatResponse = serde_json::from_str(raw).unwrap();
        assert!(parsed.choices[0].message.content.is_none());
    }

    #[test]
    fn truncates_long_error_body() {
        let long = "x".repeat(1000);
        let cut = truncate(&long, 10);
        assert_eq!(cut.chars().count(), 11);
        assert!(cut.ends_with('…'));
    }

    #[test]
    fn classifies_retryable_errors() {
        assert!(is_retryable(&LlmError::Api {
            status: 503,
            body: String::new()
        }));
        assert!(is_retryable(&LlmError::Api {
            status: 429,
            body: String::new()
        }));
        assert!(!is_retryable(&LlmError::Api {
            status: 400,
            body: String::new()
        }));
        assert!(!is_retryable(&LlmError::EmptyResponse));
    }
}
