use std::collections::HashMap;
use std::sync::Arc;

use teloxide::types::ChatId;
use tokio::sync::Mutex;

use crate::llm::ChatMessage;

type ChatHistory = Arc<Mutex<Vec<ChatMessage>>>;
type HistoryMap = Arc<std::sync::Mutex<HashMap<ChatId, ChatHistory>>>;

/// Per-chat conversation history.
///
/// The outer `std::sync::Mutex` only guards the map and is never held across
/// an `.await`. Each chat has its own async mutex so that requests from
/// different chats do not block each other, while a single chat stays ordered.
#[derive(Clone, Default)]
pub struct DialogStore {
    inner: HistoryMap,
}

impl DialogStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the history handle for a chat, creating it on first use.
    pub fn entry(&self, chat_id: ChatId) -> Arc<Mutex<Vec<ChatMessage>>> {
        let mut map = self
            .inner
            .lock()
            .expect("dialog store mutex must not be poisoned");
        map.entry(chat_id).or_default().clone()
    }

    /// Forgets the conversation for a chat.
    pub async fn clear(&self, chat_id: ChatId) {
        self.entry(chat_id).lock().await.clear();
    }
}

/// Keeps only the most recent messages within the configured limits.
///
/// The history is always left starting with a `user` message so that the
/// model never receives an orphaned assistant turn.
pub fn trim_history(history: &mut Vec<ChatMessage>, max_messages: usize, max_chars: usize) {
    if history.len() > max_messages {
        let excess = history.len() - max_messages;
        history.drain(..excess);
    }

    drop_leading_non_user(history);

    // Drop the oldest full turns until we fit the character budget, but never
    // discard the most recent turn: it is the context for the current request.
    while history.len() > 2
        && history
            .iter()
            .map(|m| m.content.chars().count())
            .sum::<usize>()
            > max_chars
    {
        history.remove(0);
        drop_leading_non_user(history);
    }

    // A lone assistant message is useless as context.
    if history.len() == 1 && history[0].role != "user" {
        history.clear();
    }
}

fn drop_leading_non_user(history: &mut Vec<ChatMessage>) {
    while history.first().is_some_and(|m| m.role != "user") {
        history.remove(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(role: &str, content: &str) -> ChatMessage {
        ChatMessage {
            role: role.to_owned(),
            content: content.to_owned(),
        }
    }

    #[test]
    fn keeps_recent_messages_only() {
        let mut history = vec![
            msg("user", "one"),
            msg("assistant", "two"),
            msg("user", "three"),
            msg("assistant", "four"),
            msg("user", "five"),
        ];

        trim_history(&mut history, 3, 1000);

        assert_eq!(history.len(), 3);
        assert_eq!(history[0].content, "three");
        assert_eq!(history[2].content, "five");
    }

    #[test]
    fn trims_by_characters_and_keeps_user_first() {
        let mut history = vec![
            msg("user", "aaaaaaaaaa"),
            msg("assistant", "bbbbbbbbbb"),
            msg("user", "cccccccccc"),
            msg("assistant", "dddddddddd"),
        ];

        trim_history(&mut history, 20, 15);

        assert_eq!(history.len(), 2);
        assert_eq!(history[0].role, "user");
        assert_eq!(history[0].content, "cccccccccc");
    }

    #[test]
    fn drops_leading_assistant() {
        let mut history = vec![msg("assistant", "orphan"), msg("user", "hi")];
        trim_history(&mut history, 10, 1000);
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].content, "hi");
    }

    #[test]
    fn clears_lone_assistant() {
        let mut history = vec![msg("assistant", "orphan")];
        trim_history(&mut history, 10, 1000);
        assert!(history.is_empty());
    }
}
