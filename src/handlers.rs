use std::sync::Arc;
use std::time::Duration;

use teloxide::dispatching::UpdateHandler;
use teloxide::prelude::*;
use teloxide::types::{ChatAction, ChatId, Message};
use teloxide::RequestError;

use crate::config::Config;
use crate::dialog::{trim_history, DialogStore};
use crate::llm::{ChatMessage, LlmClient};

/// Telegram hard limit is 4096 UTF-16 units; stay a little below it.
const TELEGRAM_LIMIT: usize = 4000;

const WELCOME: &str = "Привет! Я чат-бот на базе DeepSeek. \
Напиши мне что-нибудь, и я отвечу.\n\n\
Команды:\n\
/help — справка\n\
/reset — очистить историю диалога\n\
/id — показать твой Telegram ID";

const HELP: &str = "Я отвечаю на текстовые сообщения с помощью модели DeepSeek \
и помню контекст беседы.\n\n\
Команды:\n\
/start — приветствие\n\
/help — эта справка\n\
/reset — очистить историю диалога\n\
/id — показать твой Telegram ID";

const USER_ERROR: &str = "Не получилось получить ответ от модели 😔 Попробуй ещё раз чуть позже.";

pub fn schema() -> UpdateHandler<RequestError> {
    Update::filter_message().endpoint(handle_message)
}

async fn handle_message(
    bot: Bot,
    msg: Message,
    cfg: Arc<Config>,
    dialogs: DialogStore,
    llm: LlmClient,
) -> ResponseResult<()> {
    let Some(user) = msg.from.as_ref() else {
        return Ok(());
    };
    let user_id = user.id.0;
    let chat_id = msg.chat.id;
    let allowed = cfg.is_allowed(user_id);

    let Some(text) = msg.text() else {
        if !allowed {
            return reply_denied(&bot, chat_id, user_id, &cfg).await;
        }
        bot.send_message(
            chat_id,
            "Пока я понимаю только текстовые сообщения. Напиши что-нибудь ✍️",
        )
        .await?;
        return Ok(());
    };

    if let Some((command, _args)) = parse_command(text) {
        return handle_command(&bot, chat_id, user_id, command, &cfg, &dialogs, allowed).await;
    }

    if !allowed {
        return reply_denied(&bot, chat_id, user_id, &cfg).await;
    }

    let text = text.trim();
    if text.is_empty() {
        return Ok(());
    }

    answer(&bot, chat_id, text, &cfg, &dialogs, &llm).await
}

async fn handle_command(
    bot: &Bot,
    chat_id: ChatId,
    user_id: u64,
    command: &str,
    cfg: &Config,
    dialogs: &DialogStore,
    allowed: bool,
) -> ResponseResult<()> {
    let command = command.to_ascii_lowercase();

    match command.as_str() {
        "start" => {
            let mut text = WELCOME.to_owned();
            if !allowed {
                text.push_str(&bootstrap_hint(cfg, user_id));
            }
            bot.send_message(chat_id, text).await?;
        }
        "help" => {
            bot.send_message(chat_id, HELP).await?;
        }
        "id" => {
            bot.send_message(
                chat_id,
                format!(
                    "Твой Telegram user ID: {user_id}\nID этого чата: {}",
                    chat_id.0
                ),
            )
            .await?;
        }
        "reset" => {
            if !allowed {
                return reply_denied(bot, chat_id, user_id, cfg).await;
            }
            dialogs.clear(chat_id).await;
            bot.send_message(chat_id, "История диалога очищена 🧹")
                .await?;
        }
        other => {
            bot.send_message(
                chat_id,
                format!("Неизвестная команда /{other}. Набери /help, чтобы увидеть список."),
            )
            .await?;
        }
    }

    Ok(())
}

async fn reply_denied(
    bot: &Bot,
    chat_id: ChatId,
    user_id: u64,
    cfg: &Config,
) -> ResponseResult<()> {
    let text = if cfg.allowed_user_ids.is_empty() {
        format!(
            "🔒 Доступ ещё не настроен.\n\nТвой Telegram user ID: {user_id}\n\n\
             Добавь его в ALLOWED_USER_IDS в .env и перезапусти бота."
        )
    } else {
        format!("🔒 Доступ запрещён. Твой Telegram user ID: {user_id}")
    };

    bot.send_message(chat_id, text).await?;
    Ok(())
}

fn bootstrap_hint(cfg: &Config, user_id: u64) -> String {
    if cfg.allowed_user_ids.is_empty() {
        format!(
            "\n\n🔒 Доступ ещё не настроен. Твой Telegram user ID: {user_id}.\n\
             Добавь его в ALLOWED_USER_IDS в .env и перезапусти бота."
        )
    } else {
        String::new()
    }
}

async fn answer(
    bot: &Bot,
    chat_id: ChatId,
    text: &str,
    cfg: &Config,
    dialogs: &DialogStore,
    llm: &LlmClient,
) -> ResponseResult<()> {
    let dialog = dialogs.entry(chat_id);
    let mut history = dialog.lock().await;

    history.push(ChatMessage::user(text));
    trim_history(&mut history, cfg.max_history, cfg.max_history_chars);

    let mut messages = Vec::with_capacity(history.len() + 1);
    messages.push(ChatMessage::system(&cfg.system_prompt));
    messages.extend(history.iter().cloned());

    let typing = tokio::spawn(typing_loop(bot.clone(), chat_id));
    let result = llm.complete(&messages).await;
    typing.abort();

    match result {
        Ok(reply) => {
            history.push(ChatMessage::assistant(&reply));
            trim_history(&mut history, cfg.max_history, cfg.max_history_chars);
            drop(history);

            send_long(bot, chat_id, &reply).await
        }
        Err(err) => {
            history.pop();
            trim_history(&mut history, cfg.max_history, cfg.max_history_chars);
            drop(history);

            tracing::error!(chat_id = chat_id.0, error = %err, "LLM request failed");
            bot.send_message(chat_id, USER_ERROR).await?;
            Ok(())
        }
    }
}

async fn typing_loop(bot: Bot, chat_id: ChatId) {
    loop {
        if bot
            .send_chat_action(chat_id, ChatAction::Typing)
            .await
            .is_err()
        {
            break;
        }
        tokio::time::sleep(Duration::from_secs(4)).await;
    }
}

async fn send_long(bot: &Bot, chat_id: ChatId, text: &str) -> ResponseResult<()> {
    for chunk in split_message(text, TELEGRAM_LIMIT) {
        bot.send_message(chat_id, chunk).await?;
    }
    Ok(())
}

/// Parses `/command`, `/command@BotName args` and returns the command name and
/// the remaining arguments.
fn parse_command(text: &str) -> Option<(&str, &str)> {
    let rest = text.trim().strip_prefix('/')?;
    let end = rest.find(|c: char| c.is_whitespace()).unwrap_or(rest.len());
    let head = &rest[..end];
    let command = head.split('@').next().unwrap_or(head);

    if command.is_empty() {
        return None;
    }

    Some((command, rest[end..].trim()))
}

/// Splits a long message into chunks that fit Telegram limits, preferring to
/// break at whitespace and never splitting a surrogate pair.
fn split_message(text: &str, limit: usize) -> Vec<String> {
    let limit = limit.max(2);
    let mut chars: Vec<char> = text.chars().collect();
    let mut chunks = Vec::new();

    while !chars.is_empty() {
        let mut wide = 0usize;
        let mut take = 0usize;
        for &ch in &chars {
            let w = ch.len_utf16();
            if wide + w > limit {
                break;
            }
            wide += w;
            take += 1;
        }
        take = take.max(1);

        if take >= chars.len() {
            chunks.push(chars.iter().collect());
            break;
        }

        let mut cut = take;
        if let Some(pos) = chars[..take].iter().rposition(|c| c.is_whitespace()) {
            if pos > 0 && pos >= take / 2 {
                cut = pos;
            }
        }

        let chunk: String = chars[..cut].iter().collect();
        let chunk = chunk.trim();
        if !chunk.is_empty() {
            chunks.push(chunk.to_owned());
        }

        let mut next = cut;
        while next < chars.len() && chars[next].is_whitespace() {
            next += 1;
        }
        chars.drain(..next);
    }

    if chunks.is_empty() {
        chunks.push(String::new());
    }

    chunks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_plain_command() {
        assert_eq!(parse_command("/start"), Some(("start", "")));
        assert_eq!(parse_command(" /help "), Some(("help", "")));
    }

    #[test]
    fn parses_command_with_mention_and_args() {
        assert_eq!(
            parse_command("/start@MyBot hello world"),
            Some(("start", "hello world"))
        );
    }

    #[test]
    fn ignores_non_commands() {
        assert_eq!(parse_command("hello /start"), None);
        assert_eq!(parse_command("/"), None);
    }

    #[test]
    fn keeps_short_message_whole() {
        let chunks = split_message("привет", 4000);
        assert_eq!(chunks, vec!["привет".to_owned()]);
    }

    #[test]
    fn splits_long_text_within_limit() {
        let text = "слово ".repeat(2000);
        let chunks = split_message(&text, 4000);

        assert!(chunks.len() > 1);
        for chunk in &chunks {
            assert!(chunk.encode_utf16().count() <= 4000);
            assert!(!chunk.is_empty());
        }
        let rejoined: String = chunks.join(" ");
        assert_eq!(rejoined.split_whitespace().count(), 2000);
    }

    #[test]
    fn respects_utf16_units_for_emoji() {
        let text = "😀".repeat(30);
        let chunks = split_message(&text, 10);
        for chunk in &chunks {
            assert!(chunk.encode_utf16().count() <= 10);
        }
        assert_eq!(chunks.concat().chars().count(), 30);
    }
}
