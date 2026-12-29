//! Стани акаунтів у списку.
//!
//! Зберігаються й порівнюються англійською, а перекладаються лише під час показу:
//! так вони не губляться, коли мову змінили посеред роботи.

use crate::mark;

pub const QUEUED: &str = mark!("queued");
pub const SKIPPED: &str = mark!("skipped");
pub const LAUNCHING: &str = mark!("launching");
pub const LOADING: &str = mark!("loading");
pub const LAUNCHED: &str = mark!("launched");
pub const LAUNCHED_WITHOUT_GAME: &str = mark!("launched without a game");
pub const IN_GAME: &str = mark!("in game");
pub const LEFT_TO_MENU: &str = mark!("left to the menu");
pub const WINDOW_CLOSED: &str = mark!("window closed");
pub const CLOSED_BY_PLAYER: &str = mark!("closed by you");
pub const CRASHED: &str = mark!("crashed, restarting");
pub const CRASHED_FOR_GOOD: &str = mark!("crashed, restarting did not help");
pub const ADDED: &str = mark!("added");
pub const SESSION_UPDATED: &str = mark!("session updated");
pub const SESSION_WORKS: &str = mark!("session works");
pub const SIGN_IN_AGAIN: &str = mark!("sign in again");
pub const SESSION_ENDED: &str = mark!("The session has ended, sign in to the account again.");

/// Чи треба знову увійти в акаунт.
pub fn needs_sign_in(state: &str) -> bool {
    [SIGN_IN_AGAIN, SESSION_ENDED].contains(&state)
}

/// Чи показувати стан як попередження.
pub fn is_bad(state: &str) -> bool {
    needs_sign_in(state) || [CRASHED, CRASHED_FOR_GOOD].contains(&state)
}
