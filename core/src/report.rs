//! Звіт про несправність, який можна показати іншій людині: без сесій, ніків і приватних посилань.

use serde_json::{json, Value};

use crate::models::AppSettings;

/// Налаштування без того, що належить лише гравцеві.
pub fn settings(s: &AppSettings) -> Value {
    let mut all = serde_json::to_value(s).unwrap_or_default();
    let Some(fields) = all.as_object_mut() else { return all };
    // Невідомі поля лишила інша версія: що в них, ця програма не знає.
    s.other.keys().for_each(|key| {
        fields.remove(key);
    });
    for (key, text) in [("AlertUrl", &s.alert_url), ("LastPrivate", &s.last_private), ("LastFollow", &s.last_follow), ("LastJob", &s.last_job)] {
        fields.insert(key.into(), Value::from(if text.is_empty() { "" } else { "(filled in)" }));
    }
    for (key, count) in [("Presets", s.presets.len()), ("Macros", s.macros.len()), ("Recent", s.recent.len()), ("Favorites", s.favorites.len())] {
        fields.insert(key.into(), json!(count));
    }
    fields.insert("StartupPreset".into(), json!(!s.startup_preset.is_empty()));
    fields.insert("MainAccount".into(), json!(s.main_account != 0));
    all
}

/// Замінює слова цілком: «Іван» не чіпає «Іванівна». Довші слова мають іти першими.
pub fn hide(text: &str, words: &[(String, String)]) -> String {
    let mut words: Vec<_> = words.iter().filter(|(word, _)| word.chars().count() > 2).collect();
    words.sort_by_key(|(word, _)| std::cmp::Reverse(word.len()));
    let part_of_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut out = text.to_owned();
    for (word, instead) in words {
        let (mut next, mut done) = (String::with_capacity(out.len()), 0);
        for (at, found) in out.match_indices(word.as_str()) {
            let end = at + found.len();
            if out[..at].chars().next_back().is_some_and(part_of_word) || out[end..].chars().next().is_some_and(part_of_word) {
                continue;
            }
            next.push_str(&out[done..at]);
            next.push_str(instead);
            done = end;
        }
        next.push_str(&out[done..]);
        out = next;
    }
    out
}

/// Останній запобіжник: рядок, схожий на сесію, квиток входу чи приватне посилання, до звіту не потрапляє.
pub fn without_secrets(text: &str) -> String {
    let secret = |line: &&str| !["ROBLOSECURITY", "_|WARNING", "gameinfo:", "api/webhooks/", "privateServerLinkCode", "accessCode", "linkCode"].iter().any(|s| line.contains(s));
    text.lines().filter(secret).collect::<Vec<_>>().join("\r\n")
}
