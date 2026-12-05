use std::env;
use std::time::Duration;

const DEFAULT_BASE_URL: &str = "https://api.deepseek.com";
const DEFAULT_MODEL: &str = "deepseek-flash";
const DEFAULT_SYSTEM_PROMPT: &str =
    "Ты дружелюбный и полезный ассистент. Отвечай кратко и по делу.";
const DEFAULT_MAX_HISTORY: usize = 20;
const DEFAULT_MAX_HISTORY_CHARS: usize = 12_000;
const DEFAULT_TIMEOUT_SECS: u64 = 60;
const DEFAULT_MAX_TOKENS: u32 = 2048;
const DEFAULT_TEMPERATURE: f32 = 1.0;

/// Runtime configuration loaded from environment variables (`.env` is optional).
#[derive(Debug, Clone)]
pub struct Config {
    pub bot_token: String,
    pub api_key: String,
    pub base_url: String,
    pub model: String,
    pub system_prompt: String,
    pub temperature: f32,
    pub max_tokens: u32,
    /// Whether DeepSeek "thinking" (reasoning) mode is enabled.
    pub thinking: bool,
    pub max_history: usize,
    pub max_history_chars: usize,
    pub request_timeout: Duration,
    /// Telegram user IDs allowed to use the bot. Empty means bootstrap mode:
    /// the bot only answers `/id` and `/start` so the owner can learn their ID.
    pub allowed_user_ids: Vec<u64>,
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("missing required environment variable `{0}`")]
    Missing(&'static str),
    #[error("invalid value for `{name}`: {value}")]
    Invalid { name: &'static str, value: String },
}

impl Config {
    /// Loads configuration. A missing `.env` file is not an error: variables may
    /// come from the real environment (Docker, systemd).
    pub fn from_env() -> Result<Self, ConfigError> {
        let _ = dotenvy::dotenv();

        let bot_token = required("TELOXIDE_TOKEN")?;
        let api_key = required("DEEPSEEK_API_KEY")?;

        let temperature = parse_or("LLM_TEMPERATURE", DEFAULT_TEMPERATURE)?;
        if !(0.0..=2.0).contains(&temperature) {
            return Err(ConfigError::Invalid {
                name: "LLM_TEMPERATURE",
                value: temperature.to_string(),
            });
        }

        let max_tokens = parse_or("LLM_MAX_TOKENS", DEFAULT_MAX_TOKENS)?;
        if max_tokens == 0 {
            return Err(ConfigError::Invalid {
                name: "LLM_MAX_TOKENS",
                value: max_tokens.to_string(),
            });
        }

        let max_history = parse_or("MAX_HISTORY", DEFAULT_MAX_HISTORY)?;
        if max_history == 0 {
            return Err(ConfigError::Invalid {
                name: "MAX_HISTORY",
                value: max_history.to_string(),
            });
        }

        let timeout_secs = parse_or("REQUEST_TIMEOUT_SECS", DEFAULT_TIMEOUT_SECS)?;

        let thinking = match optional("LLM_THINKING").as_deref() {
            None | Some("disabled") => false,
            Some("enabled") => true,
            Some(other) => {
                return Err(ConfigError::Invalid {
                    name: "LLM_THINKING",
                    value: other.to_string(),
                })
            }
        };

        Ok(Self {
            bot_token,
            api_key,
            base_url: optional("DEEPSEEK_BASE_URL").unwrap_or_else(|| DEFAULT_BASE_URL.into()),
            model: optional("DEEPSEEK_MODEL").unwrap_or_else(|| DEFAULT_MODEL.into()),
            system_prompt: optional("SYSTEM_PROMPT")
                .unwrap_or_else(|| DEFAULT_SYSTEM_PROMPT.into()),
            temperature,
            max_tokens,
            thinking,
            max_history,
            max_history_chars: parse_or("MAX_HISTORY_CHARS", DEFAULT_MAX_HISTORY_CHARS)?,
            request_timeout: Duration::from_secs(timeout_secs),
            allowed_user_ids: parse_id_list(optional("ALLOWED_USER_IDS").as_deref())?,
        })
    }

    /// Returns `true` when an allowlist is configured and contains `user_id`.
    pub fn is_allowed(&self, user_id: u64) -> bool {
        self.allowed_user_ids.contains(&user_id)
    }
}

fn required(name: &'static str) -> Result<String, ConfigError> {
    optional(name).ok_or(ConfigError::Missing(name))
}

fn optional(name: &str) -> Option<String> {
    env::var(name)
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

fn parse_or<T>(name: &'static str, default: T) -> Result<T, ConfigError>
where
    T: std::str::FromStr,
{
    match optional(name) {
        None => Ok(default),
        Some(value) => value
            .parse()
            .map_err(|_| ConfigError::Invalid { name, value }),
    }
}

fn parse_id_list(raw: Option<&str>) -> Result<Vec<u64>, ConfigError> {
    let Some(raw) = raw else {
        return Ok(Vec::new());
    };

    raw.split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(|part| {
            part.parse::<u64>().map_err(|_| ConfigError::Invalid {
                name: "ALLOWED_USER_IDS",
                value: part.to_owned(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_empty_allowlist() {
        assert_eq!(parse_id_list(None).unwrap(), Vec::<u64>::new());
        assert_eq!(parse_id_list(Some("  ")).unwrap(), Vec::<u64>::new());
    }

    #[test]
    fn parses_allowlist_with_spaces() {
        assert_eq!(
            parse_id_list(Some("111, 222 ,333")).unwrap(),
            vec![111, 222, 333]
        );
    }

    #[test]
    fn rejects_bad_id() {
        assert!(parse_id_list(Some("111,abc")).is_err());
    }
}
