//! Скільки акаунтів витримає пам'ять комп'ютера.

use crate::tr;
use crate::text::gigabytes;

/// Скільки пам'яті бере один акаунт, поки програма не виміряла цього сама.
pub const USUAL_CLIENT_MB: i64 = 1300;
/// Скільки займають Windows і дрібні програми.
const WINDOWS_MB: i64 = 1500;

/// Пам'ять комп'ютера просто зараз.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Room {
    pub total_mb: i64,
    /// Зайнято всіма програмами разом із Roblox.
    pub used_mb: i64,
    /// Скільки займає кожен відкритий клієнт.
    pub clients: Vec<i64>,
    /// Скільки зазвичай бере один клієнт.
    pub each_mb: i64,
}

impl Room {
    /// Скільки лишиться, коли всі відкриті клієнти візьмуть своє. Windows могла тимчасово
    /// забрати в них пам'ять, але щойно вони прокинуться, вона знадобиться знову.
    pub fn free_mb(&self) -> i64 {
        let roblox: i64 = self.clients.iter().sum();
        let taken: i64 = self.clients.iter().map(|mb| (*mb).max(self.each())).sum();
        self.total_mb - (self.used_mb - roblox).max(0) - taken
    }

    pub fn each(&self) -> i64 {
        self.each_mb.max(1)
    }

    /// Трохи понад справжню пам'ять Windows витримує: стискає те, чим ніхто не користується.
    fn squeeze(&self) -> i64 {
        (self.total_mb * 15 / 100).min(1536)
    }

    /// Скільки ще влізе без гальмувань.
    pub fn easily(&self) -> usize {
        (self.free_mb() / self.each()).max(0) as usize
    }

    /// Скільки влізе найбільше, хоч комп'ютер і сповільниться.
    pub fn at_most(&self) -> usize {
        ((self.free_mb() + self.squeeze()) / self.each()).max(0) as usize
    }

    /// Те саме словами.
    pub fn text(&self) -> String {
        let ahead = tr!("About {} GB of memory is free, one account takes about {} GB:", gigabytes(self.free_mb()), gigabytes(self.each()));
        match (self.easily(), self.at_most()) {
            (_, 0) => tr!("{} there is no room for one more.", ahead),
            (0, most) => tr!("{} {} more will fit, but the computer will slow down.", ahead, most),
            (easily, most) if easily == most => tr!("{} {} more will fit.", ahead, easily),
            (easily, most) => tr!("{} {} more will fit without slowdowns, {} at most.", ahead, easily, most),
        }
    }
}

/// Скільки клієнтів узагалі має сенс відкривати на такому комп'ютері.
pub fn reasonable_clients(total_mb: i64) -> usize {
    let each = USUAL_CLIENT_MB;
    ((total_mb - WINDOWS_MB + each / 2) / each).max(1) as usize
}

/// Уточнює, скільки бере один клієнт. Одне вимірювання може бути випадковим, тому враховуємо його лише частково.
pub fn learn(each_mb: i64, measured_mb: i64) -> i64 {
    let measured = measured_mb.clamp(200, 8000);
    if each_mb <= 0 { measured } else { each_mb + (measured - each_mb) / 8 }
}
