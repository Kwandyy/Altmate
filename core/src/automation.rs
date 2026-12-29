use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};

use crate::models::AppSettings;

pub type Time = DateTime<Utc>;

/// Чи час натиснути клавішу у вікнах Roblox. Щоб не заважати, спершу чекає паузу в роботі людини,
/// але не довше хвилини: інакше Roblox відключить акаунти.
pub fn afk_is_due(since_last: Duration, interval: Duration, user_idle: Duration) -> bool {
    const USER_PAUSE: Duration = Duration::from_secs(3);
    const PATIENCE: Duration = Duration::from_secs(60);
    since_last >= interval && (user_idle >= USER_PAUSE || since_last >= interval + PATIENCE)
}

/// Кому вмикати режим економії Windows, тобто зелений листочок у диспетчері завдань.
/// `active`: вікно, у якому зараз грають. Поки гра завантажується, режим лише заважає: на зайнятому
/// процесорі ощадному вікну майже не дістається часу, і воно хвилинами лишається білим.
pub fn economy_is_on(s: &AppSettings, active: bool, loading: bool) -> bool {
    !loading && if s.economy { !(s.max_alts && active) } else { s.max_alts && s.slow_background && !active }
}

/// Здогадка, чиє це нове вікно, коли Windows не показує, з якою адресою запущено Roblox.
#[derive(Clone, Copy, Debug)]
pub struct AwaitedWindow {
    pub user_id: i64,
    /// Коли акаунт запустили востаннє.
    pub launched: Time,
    /// Коли в нього востаннє з'явилося вікно.
    pub appeared: Option<Time>,
}

impl AwaitedWindow {
    /// `accounts`: акаунти, у яких зараз немає вікна.
    /// Повертає власника вікна або нічого, якщо однозначно сказати не можна.
    pub fn guess(accounts: impl IntoIterator<Item = Self>, now: Time) -> Option<i64> {
        let mut waiting: Vec<Self> = accounts.into_iter().filter(|a| now - a.launched < TimeDelta::minutes(2)).collect();
        // Хто щойно запущений і вікна ще не мав, той має перевагу над тим, чиє вікно вже було й закрилося.
        let fresh = |a: &Self| a.appeared.is_none_or(|t| t < a.launched);
        if waiting.iter().any(fresh) {
            waiting.retain(fresh);
        }
        match waiting[..] {
            [one] => Some(one.user_id),
            _ => None,
        }
    }
}

/// Коли вважати, що акаунт вилетів, і скільки разів пробувати знову.
#[derive(Clone, Copy, Debug)]
pub struct RelaunchRules {
    pub grace: Duration,
    pub max_attempts: i32,
}

impl Default for RelaunchRules {
    fn default() -> Self {
        Self { grace: Duration::from_secs(90), max_attempts: 3 }
    }
}

/// Вирішує, коли акаунт справді вилетів і його треба запустити знову.
#[derive(Clone, Debug)]
pub struct RelaunchPolicy {
    launched: Time,
    misses: i32,
    attempts: i32,
}

impl RelaunchPolicy {
    const MISSES_NEEDED: i32 = 2;

    pub fn new(launched: Time) -> Self {
        Self { launched, misses: 0, attempts: 0 }
    }

    pub fn attempts(&self) -> i32 {
        self.attempts
    }

    pub fn gave_up(&self, rules: &RelaunchRules) -> bool {
        self.attempts >= rules.max_attempts
    }

    /// Повертає true, якщо час запускати знову.
    pub fn observe(&mut self, in_game: bool, now: Time, rules: &RelaunchRules) -> bool {
        if in_game {
            (self.misses, self.attempts) = (0, 0);
            return false;
        }
        // Гра ще завантажується, або Roblox на мить показав неправильний стан.
        if (now - self.launched).to_std().unwrap_or_default() < rules.grace {
            return false;
        }
        self.misses += 1;
        if self.misses < Self::MISSES_NEEDED || self.gave_up(rules) {
            return false;
        }
        self.misses = 0;
        self.launched = now;
        self.attempts += 1;
        true
    }

    pub fn relaunched(&mut self, now: Time) {
        self.launched = now;
    }
}
