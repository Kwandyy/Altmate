//! Усе, що спілкується з Windows напряму. Решта програми про Windows API не знає.

pub mod clients;
pub mod clipboard;
pub mod dialogs;
pub mod frame;
pub mod http;
pub mod input;
pub mod recorder;
pub mod shortcuts;
pub mod signals;
pub mod system;
pub mod tray;
pub mod web;

/// Рядок у вигляді, який розуміє Windows.
pub fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Рядок від Windows до першого нуля.
pub fn narrow(text: &[u16]) -> String {
    let end = text.iter().position(|c| *c == 0).unwrap_or(text.len());
    String::from_utf16_lossy(&text[..end])
}

/// Час Windows (сотні наносекунд від 1601 року) у звичайний.
pub fn moment(ticks: i64) -> std::time::SystemTime {
    const TO_1970: u64 = 116_444_736_000_000_000;
    std::time::UNIX_EPOCH + ticks_to_duration((ticks as u64).saturating_sub(TO_1970))
}

pub fn ticks_to_duration(ticks: u64) -> std::time::Duration {
    std::time::Duration::from_nanos(ticks.saturating_mul(100))
}
