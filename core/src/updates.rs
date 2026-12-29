//! Чи є новіша версія програми. Нічого не завантажує: лише каже, де її взяти.

use serde_json::Value;

use crate::text::Url;

/// Назва сховища «власник/назва» з посилання на GitHub або з самої назви.
pub fn repository(text: &str) -> Option<String> {
    let text = text.trim();
    let path = match Url::parse(text) {
        Some(url) if url.is_https() && ["github.com", "www.github.com"].contains(&url.host.to_ascii_lowercase().as_str()) => url.path,
        Some(_) => return None,
        None => text.strip_prefix("github.com/").unwrap_or(text),
    };
    let mut parts = path.split('/').filter(|p| !p.is_empty());
    let (owner, name) = (parts.next()?, parts.next()?);
    let name = name.strip_suffix(".git").unwrap_or(name);
    let plain = |s: &str| !s.is_empty() && s.len() <= 100 && !s.starts_with('.') && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    (plain(owner) && plain(name)).then(|| format!("{owner}/{name}"))
}

pub fn question(repository: &str) -> String {
    format!("https://api.github.com/repos/{repository}/releases/latest")
}

/// Сторінка, з якої людина сама завантажить програму.
pub fn page(repository: &str) -> String {
    format!("https://github.com/{repository}/releases/latest")
}

fn numbers(version: &str) -> Option<Vec<u32>> {
    let start = version.find(|c: char| c.is_ascii_digit())?;
    let end = version[start..].find(|c: char| !c.is_ascii_digit() && c != '.').map_or(version.len(), |e| start + e);
    let mut parts: Vec<u32> = version[start..end].split('.').filter(|p| !p.is_empty()).map(str::parse).collect::<Result<_, _>>().ok()?;
    parts.resize(parts.len().max(3), 0);
    Some(parts)
}

/// Номер новішої версії з відповіді GitHub. Нічого, якщо ця найновіша.
pub fn newer(answer: &[u8], current: &str) -> Option<String> {
    let answer: Value = serde_json::from_slice(answer).ok()?;
    let parts = numbers(answer.get("tag_name")?.as_str()?)?;
    (parts > numbers(current)?).then(|| parts.iter().map(u32::to_string).collect::<Vec<_>>().join("."))
}
