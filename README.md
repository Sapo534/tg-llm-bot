# tg-llm-bot

A Telegram chat bot written in Rust. It answers text messages with a DeepSeek
model, remembers per-chat conversation context, and uses long polling, so it
needs no public domain or TLS certificate.

## Features

- DeepSeek chat completions via the OpenAI-compatible API
- Per-chat multi-turn context with a configurable size limit
- Long polling (`teloxide`), graceful shutdown on Ctrl+C
- Allowlist of Telegram user IDs; `/id` helps with first-time setup
- Long answers are split into Telegram-sized chunks
- Plain-text replies (no fragile Markdown escaping)
- Rustls-only TLS, no OpenSSL dependency
- Docker image and Compose file

## Requirements

- Rust 1.85+ for local builds (only needed if you do not use Docker)
- A Telegram bot token from [@BotFather](https://t.me/BotFather)
- A DeepSeek API key from <https://platform.deepseek.com/>

## Setup

```bash
git clone <this-repo> tg-llm-bot
cd tg-llm-bot
cp .env.example .env
# edit .env and fill in TELOXIDE_TOKEN and DEEPSEEK_API_KEY
```

Send `/id` to your bot, copy the printed Telegram user ID into
`ALLOWED_USER_IDS` in `.env`, then restart. Until the allowlist is configured
the bot refuses chat requests but still answers `/id` and `/start`.

## Configuration

All settings are environment variables (a `.env` file is loaded automatically
when present).

| Variable | Default | Description |
| --- | --- | --- |
| `TELOXIDE_TOKEN` | — (required) | Telegram bot token |
| `DEEPSEEK_API_KEY` | — (required) | DeepSeek API key |
| `DEEPSEEK_BASE_URL` | `https://api.deepseek.com` | OpenAI-compatible endpoint |
| `DEEPSEEK_MODEL` | `deepseek-flash` | Model name (e.g. `deepseek-flash`, `deepseek-v4-pro`) |
| `LLM_TEMPERATURE` | `1.0` | Sampling temperature, `0.0`–`2.0` |
| `LLM_MAX_TOKENS` | `2048` | Maximum generated tokens |
| `LLM_THINKING` | `disabled` | `enabled`/`disabled` reasoning mode |
| `SYSTEM_PROMPT` | built-in | Persona instructions |
| `MAX_HISTORY` | `20` | Messages kept per chat |
| `MAX_HISTORY_CHARS` | `12000` | Character budget per chat |
| `REQUEST_TIMEOUT_SECS` | `60` | LLM request timeout |
| `ALLOWED_USER_IDS` | empty | Comma-separated Telegram user IDs |
| `RUST_LOG` | `info,teloxide=warn` | Log filter |

## Run locally

```bash
cargo run --release
```

## Run with Docker

```bash
docker compose up --build -d
docker compose logs -f
```

## systemd

```ini
[Unit]
Description=tg-llm-bot
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
WorkingDirectory=/opt/tg-llm-bot
EnvironmentFile=/opt/tg-llm-bot/.env
ExecStart=/opt/tg-llm-bot/tg-llm-bot
Restart=on-failure
RestartSec=5
User=bot

[Install]
WantedBy=multi-user.target
```

## Commands

- `/start` — greeting
- `/help` — help
- `/id` — show your Telegram user ID and chat ID
- `/reset` — clear the conversation history

## Development checks

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

## Notes

- Conversation history is kept in memory only and is lost on restart. This
  keeps the bot stateless and simple; swap `DialogStore` for Redis/SQLite if
  persistence is needed.
- The history is trimmed by message count and character budget, not exact
  tokens, to avoid shipping a tokenizer.
- Replies are sent as plain text on purpose: Markdown/HTML parsing would fail
  whenever a model reply contains unbalanced formatting characters.

## License

Released under the [MIT License](LICENSE).
