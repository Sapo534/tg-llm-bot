mod config;
mod dialog;
mod handlers;
mod llm;

use std::sync::Arc;

use anyhow::Context;
use teloxide::prelude::*;
use tracing_subscriber::EnvFilter;

use crate::config::Config;
use crate::dialog::DialogStore;
use crate::llm::LlmClient;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    init_tracing();

    let cfg = Config::from_env().context("failed to load configuration")?;
    let llm = LlmClient::new(&cfg).context("failed to create LLM client")?;
    let bot = Bot::new(cfg.bot_token.clone());

    if cfg.allowed_user_ids.is_empty() {
        tracing::warn!(
            "ALLOWED_USER_IDS is empty: the bot will only answer /id and /start \
             until you configure your Telegram user ID"
        );
    }

    let me = bot
        .get_me()
        .await
        .context("failed to call Telegram getMe, check TELOXIDE_TOKEN")?;
    tracing::info!(username = %me.username(), "bot started");

    let dialogs = DialogStore::new();

    Dispatcher::builder(bot, handlers::schema())
        .dependencies(teloxide::dptree::deps![Arc::new(cfg), dialogs, llm])
        .enable_ctrlc_handler()
        .build()
        .dispatch()
        .await;

    Ok(())
}

fn init_tracing() {
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info,teloxide=warn"));
    tracing_subscriber::fmt().with_env_filter(filter).init();
}
