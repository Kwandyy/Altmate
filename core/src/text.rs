//! Дрібні помічники для адрес і тексту.

use crate::{lang, tr};
use std::time::Duration;

/// Кодує все, крім літер, цифр і `-_.~`, як цього чекає Roblox.
pub fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn is_roblox(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    host == "roblox.com" || host.ends_with(".roblox.com")
}

/// Розібрана адреса `https://host/path?query`.
pub struct Url<'a> {
    pub scheme: &'a str,
    pub host: &'a str,
    pub path: &'a str,
}

impl<'a> Url<'a> {
    pub fn parse(text: &'a str) -> Option<Url<'a>> {
        let (scheme, rest) = text.split_once("://")?;
        let end = rest.find(['/', '\\', '?', '#']).unwrap_or(rest.len());
        let (authority, tail) = rest.split_at(end);
        // Усе перед «@» є іменем користувача, а не адресою.
        let host = authority.rsplit('@').next()?;
        let host = host.split(':').next()?;
        if host.is_empty() || host.contains(char::is_whitespace) {
            return None;
        }
        let path = &tail[..tail.find(['?', '#']).unwrap_or(tail.len())];
        Some(Url { scheme, host, path })
    }

    pub fn is_https(&self) -> bool {
        self.scheme.eq_ignore_ascii_case("https")
    }
}

/// Перші цифри рядка, але не більше за `max`.
pub fn digits(text: &str, max: usize) -> Option<i64> {
    let len = text.bytes().take(max).take_while(u8::is_ascii_digit).count();
    text[..len].parse().ok()
}

/// Ціле число, як його пишуть теперішньою мовою: 1,234,567 або 1 234 567.
pub fn number(n: i64) -> String {
    let thousands = match lang::code() {
        "en" => ',',
        "pt" => '.',
        _ => '\u{a0}',
    };
    let digits = n.unsigned_abs().to_string();
    let mut out = String::from(if n < 0 { "-" } else { "" });
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(thousands); // пробіл нерозривний: число не має переноситися на два рядки
        }
        out.push(digit);
    }
    out
}

/// Число з одним знаком після коми: 12.5 або 12,5.
pub fn tenth(n: f64) -> String {
    let n = (n * 10.0).round() / 10.0 + 0.0; // «+ 0.0» прибирає мінус перед нулем
    let text = format!("{n:.1}");
    if lang::code() == "en" { text } else { text.replace('.', ",") }
}

/// Як записують дату теперішньою мовою: Dec 28, 2026, 28/12/2026 або 28.12.2026.
pub fn date_format() -> &'static str {
    match lang::code() {
        "en" => "%b %-d, %Y",
        "es" | "pt" => "%d/%m/%Y",
        _ => "%d.%m.%Y",
    }
}

/// Скільки часу минуло: 2:05 або 1:02:05.
pub fn clock(time: Duration, hours: bool) -> String {
    let s = time.as_secs();
    if hours { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// Проміжок часу словами: «40 с», «1 хв 40 с», «4 хв».
pub fn span(time: Duration) -> String {
    match (time.as_secs() / 60, time.as_secs() % 60) {
        (0, s) => tr!("{} s", s),
        (m, 0) => tr!("{} min", m),
        (m, s) => tr!("{} min {} s", m, s),
    }
}

/// Пам'ять у гігабайтах: 1,3.
pub fn gigabytes(mb: i64) -> String {
    tenth(mb.max(0) as f64 / 1024.0)
}

/// Коли це було, простими словами.
pub fn ago(time: Duration) -> String {
    match time.as_secs() / 60 {
        0 => tr!("just now").into(),
        m @ 1..=59 => tr!("{} min ago", m),
        m @ 60..=1439 => tr!("{} h ago", m / 60),
        m => tr!("{} days ago", m / 1440),
    }
}

/// Число, яке надрукувала людина: з крапкою чи комою, з пробілами.
pub fn read_number(text: &str) -> Option<f32> {
    let clean: String = text.chars().filter(|c| !c.is_whitespace()).map(|c| if c == ',' { '.' } else { c }).collect();
    clean.parse().ok().filter(|n: &f32| n.is_finite())
}
