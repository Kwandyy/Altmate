use crate::{states, tr};
use std::cell::Cell;
use std::future::Future;
use std::time::Duration;

use chrono::Utc;

use crate::api::{ApiError, Result, ServerInfo};
use crate::cancel::Cancel;
use crate::models::{Account, ServerChoice};
use crate::target::{launch_uri, LaunchTarget, ServerRef};

/// Запити, потрібні черзі запуску.
#[allow(async_fn_in_trait)]
pub trait SquadApi {
    async fn ticket(&self, account: &Account) -> Result<String>;
    async fn current_server(&self, account: &Account, place: i64) -> Result<Option<ServerRef>>;
    async fn resolve_share(&self, account: &Account, code: &str) -> Result<LaunchTarget>;
}

#[allow(async_fn_in_trait)]
pub trait ClientStarter {
    /// Закриває попередній клієнт цього акаунта: двічі в грі один акаунт бути не може.
    async fn close_existing(&self, account: &Account);
    /// Передає адресу запуску встановленому клієнту Roblox.
    async fn start(&self, account: &Account, target: &LaunchTarget, uri: &str) -> Result<()>;
    /// Гравець сам закрив цей акаунт, тож відкривати його не треба, доки його не запустять знову.
    fn is_closed_by_player(&self, account: &Account) -> bool;
    /// Клієнт ще не зайшов у гру. Наступного тоді не запускаємо: разом вони лише заважали б один одному.
    fn is_loading(&self, account: &Account) -> bool;
    /// Гравець попросив не чекати на цей акаунт.
    fn is_skipped(&self, account: &Account) -> bool;
    /// Чекає, доки для ще одного клієнта буде пам'ять. Повертає false, якщо гравець вирішив цей акаунт пропустити.
    async fn wait_for_room(&self, account: &Account) -> bool;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaunchStage {
    Waiting,
    Launching,
    Launched,
    Failed,
    Skipped,
}

#[derive(Clone, Copy, Debug)]
pub struct LaunchOptions {
    pub delay: Duration,
    pub same_server: bool,
    /// Не запускати, доки не вистачає пам'яті.
    pub wait_for_room: bool,
}

/// Повертає сервер, де вистачить місця всім.
pub fn pick_server(servers: &[ServerInfo], choice: ServerChoice, people: usize) -> Option<&ServerInfo> {
    let free: Vec<_> = servers.iter().filter(|s| i64::from(s.max_players) - i64::from(s.playing) >= people as i64).collect();
    if choice == ServerChoice::Random { fastrand::choice(free) } else { free.into_iter().min_by_key(|s| s.playing) }
}

/// Запускає акаунти по черзі й збирає їх на одному сервері.
pub struct SquadLauncher<'a, A, S, D> {
    pub api: &'a A,
    pub starter: &'a S,
    /// Як чекати: у програмі таймером, у тестах миттєво.
    pub delay: D,
}

pub const POLL_EVERY: Duration = Duration::from_secs(4);
/// Слабкий комп'ютер може заходити в гру кілька хвилин.
const MAX_POLLS: u32 = 45;
const LOADING_EVERY: Duration = Duration::from_secs(2);
/// Після стількох перевірок старий сервер вважаємо справжнім: акаунт повернувся на нього ж.
const TRUST_OLD_SERVER_AFTER: u32 = 8;

impl<A: SquadApi, S: ClientStarter, D: Fn(Duration) -> F, F: Future<Output = ()>> SquadLauncher<'_, A, S, D> {
    /// Повертає кількість запущених акаунтів. Вона ж лишається в `launched`, якщо запуск зупинили.
    pub async fn run(
        &self,
        accounts: &[Account],
        mut target: LaunchTarget,
        options: LaunchOptions,
        launched: &Cell<usize>,
        report: impl Fn(&Account, LaunchStage, &str),
        cancel: &Cancel,
    ) -> Result<()> {
        let closed = |a: &Account| self.starter.is_closed_by_player(a);
        for a in accounts.iter().filter(|a| !closed(a)) {
            report(a, LaunchStage::Waiting, states::QUEUED);
        }

        for (i, account) in accounts.iter().enumerate() {
            cancel.check()?;
            if closed(account) {
                continue; // закрили, поки чекав у черзі
            }
            if options.wait_for_room && !cancel.wrap(self.starter.wait_for_room(account)).await? {
                report(account, LaunchStage::Skipped, states::SKIPPED);
                continue;
            }
            if closed(account) {
                continue; // закрили, поки чекав на пам'ять
            }
            let others_wait = || accounts[i + 1..].iter().any(|a| !closed(a));
            let gather = match target {
                LaunchTarget::Place(place) if options.same_server && i + 1 < accounts.len() => Some(place),
                _ => None,
            };
            report(account, LaunchStage::Launching, states::LAUNCHING);
            let before = match self.launch(account, &mut target, gather, cancel).await {
                Ok(Started::Yes(before)) => before,
                Ok(Started::ClosedMeanwhile) => continue,
                Err(ApiError::Cancelled) => return Err(ApiError::Cancelled),
                Err(e) => {
                    report(account, LaunchStage::Failed, &e.to_string());
                    continue; // помилка одного акаунта не зупиняє інші
                }
            };
            launched.set(launched.get() + 1);
            report(account, LaunchStage::Launched, states::LOADING);

            if let Some(place) = gather {
                // Закрили або пропустили цей акаунт: сервер вибере наступний. Закрили решту: сервер уже нікому не потрібен.
                let needed = || !closed(account) && !self.starter.is_skipped(account) && others_wait();
                match self.find_server(account, place, before, needed, cancel).await? {
                    Some(server) => target = LaunchTarget::Server(server),
                    None if needed() => {
                        return Err(tr!("Could not find out which server {} is on, so the rest were not launched. Use a private server link or turn off “All on one server”.", account.display_name())
                        .into())
                    }
                    None => {}
                }
            }
            while others_wait() && !closed(account) && !self.starter.is_skipped(account) && self.starter.is_loading(account) {
                cancel.wrap((self.delay)(LOADING_EVERY)).await?;
            }
            if !closed(account) {
                report(account, LaunchStage::Launched, tr!("launched"));
            }
            if others_wait() {
                cancel.wrap((self.delay)(options.delay)).await?;
            }
        }
        Ok(())
    }

    async fn launch(&self, account: &Account, target: &mut LaunchTarget, gather: Option<i64>, cancel: &Cancel) -> Result<Started> {
        if let LaunchTarget::ShareLink(code) = &*target {
            *target = cancel.wrap(self.api.resolve_share(account, code)).await??;
        }
        let before = match gather {
            Some(place) => cancel.wrap(self.api.current_server(account, place)).await??,
            None => None,
        };
        let ticket = cancel.wrap(self.api.ticket(account)).await??;
        self.starter.close_existing(account).await;
        if self.starter.is_closed_by_player(account) {
            return Ok(Started::ClosedMeanwhile); // закрили, поки готувався запуск
        }
        self.starter.start(account, target, &launch_uri::build(target, &ticket, &account.tracker_id, Utc::now().timestamp_millis())).await?;
        Ok(Started::Yes(before))
    }

    async fn find_server(&self, account: &Account, place: i64, before: Option<ServerRef>, needed: impl Fn() -> bool, cancel: &Cancel) -> Result<Option<ServerRef>> {
        let mut poll = 0;
        // Поки акаунт завантажується, чекати є чого: гравець міг попросити дати йому більше часу.
        while needed() && (poll < MAX_POLLS || self.starter.is_loading(account)) {
            poll += 1;
            cancel.wrap((self.delay)(POLL_EVERY)).await?;
            match cancel.wrap(self.api.current_server(account, place)).await? {
                Ok(Some(now)) if Some(&now) != before.as_ref() || poll >= TRUST_OLD_SERVER_AFTER => return Ok(Some(now)),
                Err(e @ (ApiError::SessionExpired | ApiError::Cancelled)) => return Err(e),
                _ => {} // тимчасовий збій: спробуємо ще раз
            }
        }
        Ok(None)
    }
}

enum Started {
    /// Разом із сервером, на якому акаунт був до запуску.
    Yes(Option<ServerRef>),
    ClosedMeanwhile,
}
