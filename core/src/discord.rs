//! Повідомлення у власний канал Discord.

use serde_json::json;

use crate::text::Url;

pub fn is_valid(url: &str) -> bool {
    Url::parse(url).is_some_and(|u| {
        u.is_https() && ["discord.com", "discordapp.com"].iter().any(|h| u.host.eq_ignore_ascii_case(h)) && u.path.starts_with("/api/webhooks/")
    })
}

/// Порожній список згадок: нік гравця не має змоги покликати весь сервер.
pub fn body(text: &str) -> Vec<u8> {
    json!({ "content": text, "allowed_mentions": { "parse": [] } }).to_string().into_bytes()
}
