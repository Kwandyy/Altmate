//! Запуск, перезапуск і закриття акаунтів.

use rbx_core::{states, tr, trn};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

use chrono::Utc;
use rbx_core::api::Result;
use rbx_core::squad::{pick_server, ClientStarter, LaunchOptions, LaunchStage, SquadApi, SquadLauncher};
use rbx_core::target::launch_uri;
use rbx_core::{Account, ApiError, Cancel, LaunchTarget, SavedGame, ServerChoice};
use slint::{Timer, TimerMode};

use crate::accounts::ids;
use crate::app::{with, App};
use crate::progress::Queue;
use crate::{guard, log};
use crate::tasks::{sleep, work};
use crate::win::clients;

/// Куди заходити. Порядок такий самий, як на сторінці «Запуск» і у файлі налаштувань.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Game,
    Server,
    Private,
    Follow,
}

impl Mode {
    pub fn from_index(i: i32) -> Self {
        match i {
            1 => Self::Server,
            2 => Self::Private,
            3 => Self::Follow,
            _ => Self::Game,
        }
    }
}

/// Запуск, який триває. Позначка зникає сама, навіть якщо він завершився помилкою.
pub struct Running {
    app: Rc<App>,
    pub cancel: Cancel,
    /// Щосекунди оновлює рядок «3 з 6, завантажується 40 с».
    _clock: Timer,
}

impl Running {
    pub fn new(app: &Rc<App>, accounts: usize) -> Self {
        let (cancel, clock) = (Cancel::new(), Timer::default());
        app.queue.replace(Some(Queue::new(accounts)));
        clock.start(TimerMode::Repeated, Duration::from_secs(1), || guard(|| with(|app| app.show_progress())));
        app.running.replace(Some(cancel.clone()));
        app.launches.set(app.launches.get() + 1);
        app.show_buttons();
        Self { app: app.clone(), cancel, _clock: clock }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.app.running.take();
        self.app.queue.take();
        self.app.supervisor.end_queue();
        self.app.show_buttons();
        self.app.show_progress();
    }
}

impl App {
    pub fn is_running(&self) -> bool {
        self.running.borrow().is_some()
    }

    pub fn launch_delay(&self) -> Duration {
        Duration::from_secs(self.model.settings.borrow().launch_delay_seconds.max(0) as u64)
    }

    pub fn mode(&self) -> Mode {
        Mode::from_index(self.model.settings.borrow().launch_mode)
    }

    /// Кнопка «Запустити». Поки запуск триває, вона його зупиняє.
    pub fn launch(self: &Rc<Self>, accounts: Vec<Account>) {
        if let Some(running) = self.running.borrow().as_ref() {
            running.cancel();
            return;
        }
        self.run(|app| async move { app.launch_chosen(accounts).await });
    }

    async fn launch_chosen(self: &Rc<Self>, accounts: Vec<Account>) -> Result<()> {
        if accounts.is_empty() {
            return Err(tr!("Tick the accounts you want to launch.").into());
        }
        let own = |a: &Account| self.own_target(a);
        // Коли в кожного є своя гра, загальна не потрібна.
        let needed = accounts.iter().any(|a| own(a).is_none());
        let common = match self.target().await {
            Ok(target) => Some(target),
            Err(e) if needed => return Err(e),
            Err(_) => None,
        };
        let plan = accounts.into_iter().map(|a| (own(&a).or_else(|| common.clone()), a)).collect();
        self.launch_all(plan).await
    }

    /// Гра, закріплена за акаунтом. До гравця всі заходять разом, тож тоді вона не діє.
    fn own_target(&self, account: &Account) -> Option<LaunchTarget> {
        let allowed = self.mode() != Mode::Follow && self.model.settings.borrow().use_own_game;
        pinned(account).filter(|_| allowed)
    }

    /// Куди заходити за сторінкою «Запуск».
    async fn target(&self) -> Result<LaunchTarget> {
        let (mode, place, job, private, follow) = {
            let s = self.model.settings.borrow();
            (Mode::from_index(s.launch_mode), s.last_place.clone(), s.last_job.clone(), s.last_private.clone(), s.last_follow.clone())
        };
        let common = || LaunchTarget::parse(&place, if mode == Mode::Server { &job } else { "" });
        match mode {
            Mode::Follow if follow.is_empty() => Err(tr!("Enter the username of the player to join.").into()),
            Mode::Follow => Ok(LaunchTarget::FollowUser(self.find_player(&follow).await?)),
            Mode::Private => match LaunchTarget::parse(&private, "") {
                None | Some(LaunchTarget::Place(_)) => Err(tr!("Paste a private server link.").into()),
                Some(link) => Ok(link),
            },
            Mode::Server if job.is_empty() => Err(tr!("Pick a server or paste its Job ID.").into()),
            Mode::Server | Mode::Game => {
                common().ok_or_else(|| tr!("I can't tell where to go. Paste a game link or a Place ID on the “Launch” page.").into())
            }
        }
    }

    /// Запускає акаунти, кожен у свою гру. Акаунти з тією самою грою заходять разом.
    pub async fn launch_all(self: &Rc<Self>, plan: Vec<(Option<LaunchTarget>, Account)>) -> Result<()> {
        if self.is_running() {
            return Ok(());
        }
        let accounts: Vec<Account> = plan.iter().map(|(_, a)| a.clone()).collect();
        let running = Running::new(self, accounts.len());
        let result = match self.launch_plan(plan, &running.cancel).await {
            Err(ApiError::Cancelled) => {
                log::write(tr!("Launching stopped."));
                Ok(())
            }
            other => other,
        };
        drop(running);
        self.ask_presence_in(Duration::from_secs(15)); // стан оновлюємо, щойно гра завантажиться
        for account in accounts.iter().filter(|a| self.state(a.user_id) == states::QUEUED) {
            self.set_state(account, "");
        }
        self.save_accounts();
        result
    }

    async fn launch_plan(self: &Rc<Self>, plan: Vec<(Option<LaunchTarget>, Account)>, cancel: &Cancel) -> Result<()> {
        let mut groups: Vec<(LaunchTarget, Vec<Account>)> = vec![];
        for (target, account) in plan {
            let target = target.ok_or(tr!("No place to join. Pick a game on the “Launch” page."))?;
            match groups.iter_mut().find(|(t, _)| *t == target) {
                Some((_, together)) => together.push(account),
                None => groups.push((target, vec![account])),
            }
        }
        let accounts: Vec<Account> = groups.iter().flat_map(|(_, a)| a.clone()).collect();
        let (max, same_server, use_launcher, arrange) = {
            let s = self.model.settings.borrow();
            (s.max_clients.max(0) as usize, s.same_server, s.use_launcher, s.arrange_after_launch)
        };

        // Після гри Roblox лишає в треї фоновий клієнт, який перехопив би наступний запуск.
        let open = clients::all();
        if !open.is_empty() && open.iter().all(|c| c.window == 0) {
            clients::close(|_| true).await;
        }
        let mine: HashSet<i64> = accounts.iter().map(|a| a.user_id).collect();
        let foreign = |pid| self.supervisor.owner(pid).is_none_or(|a| !mine.contains(&a.user_id));
        let others = clients::all().iter().filter(|c| c.window != 0 && foreign(c.pid)).count();
        let total = others + accounts.len();
        if max > 0 && total > max {
            let feather = self.model.settings.borrow().feather.is_some_and(|f| f.set.max_clients as usize == max);
            let text = if feather {
                trn!(
                    "That makes {} Roblox window, and Feather mode allows {}.\nTo change it: the “Settings” page, “Maximum windows at a time”.",
                    "That makes {} Roblox windows, and Feather mode allows {}.\nTo change it: the “Settings” page, “Maximum windows at a time”.",
                    total,
                    max
                )
            } else {
                trn!(
                    "That makes {} Roblox window, and the settings allow {}.\nTo change it: the “Settings” page, “Maximum windows at a time”.",
                    "That makes {} Roblox windows, and the settings allow {}.\nTo change it: the “Settings” page, “Maximum windows at a time”.",
                    total,
                    max
                )
            };
            return Err(text.into());
        }
        if total > 1 && !self.prepare_multi().await {
            return Ok(());
        }
        cancel.check()?;
        if accounts.len() > 1 && !use_launcher {
            if let Some(strap) = clients::launcher().filter(|name| clients::is_running(name)) {
                log::write(tr!("{} is open: it may close extra Roblox windows. Better close it.", strap));
            }
        }

        let room = self.supervisor.room(&clients::usage());
        if accounts.iter().filter(|a| !self.supervisor.is_open(a.user_id)).count() > room.easily() {
            log::write(room.text());
        }
        accounts.iter().for_each(|a| self.supervisor.forget(a));
        for account in &accounts {
            self.set_state(account, states::QUEUED);
        }
        let started = Cell::new(0);
        let mut first = true;
        for (target, together) in &groups {
            if !std::mem::take(&mut first) {
                self.wait_loaded(&accounts, cancel).await?;
                cancel.wrap(sleep(self.launch_delay())).await?;
            }
            let target = self.pick_server(target, together.len(), cancel).await?;
            let options = LaunchOptions { delay: self.launch_delay(), same_server, wait_for_room: true };
            self.launch_squad(together, target, options, &started, cancel).await?;
        }
        let done = tr!("Launched {} of {}.", started.get(), accounts.len());
        log::write(&done);
        self.tell_in_tray(done);
        if started.get() > 0 {
            if arrange {
                self.expected.set(Some((others + started.get(), Instant::now() + Duration::from_secs(60))));
            }
            for (target, _) in groups {
                self.remember_game(target);
            }
        }
        Ok(())
    }

    /// Запускає по черзі тих, хто заходить в одне місце.
    pub async fn launch_squad(&self, accounts: &[Account], target: LaunchTarget, options: LaunchOptions, started: &Cell<usize>, cancel: &Cancel) -> Result<()> {
        let net = self.net.with_cancel(cancel);
        let launcher = SquadLauncher { api: &net, starter: &self.supervisor, delay: sleep };
        let report = |account: &Account, stage: LaunchStage, text: &str| {
            if stage == LaunchStage::Launched {
                let now = Some(rbx_core::now());
                self.model.accounts.borrow_mut().iter_mut().filter(|a| a.user_id == account.user_id).for_each(|a| a.last_used = now);
            }
            self.set_state(account, text);
            self.queue_moved(account.user_id, stage);
        };
        launcher.run(accounts, target, options, started, report, cancel).await
    }

    /// Чекає, доки запущені акаунти зайдуть у гру.
    pub async fn wait_loaded(&self, accounts: &[Account], cancel: &Cancel) -> Result<()> {
        while accounts.iter().any(|a| !self.supervisor.is_skipped(a) && self.supervisor.is_loading(a)) {
            cancel.wrap(sleep(Duration::from_secs(2))).await?;
        }
        Ok(())
    }

    async fn pick_server(&self, target: &LaunchTarget, people: usize, cancel: &Cancel) -> Result<LaunchTarget> {
        let choice = self.model.settings.borrow().server;
        let LaunchTarget::Place(place) = *target else { return Ok(target.clone()) };
        if choice == ServerChoice::Roblox {
            return Ok(target.clone());
        }
        let (servers, _) = self.net.with_cancel(cancel).ask(move |api| api.servers(place, "")).await?;
        // Якщо місця для всіх немає, вибір лишається за Roblox.
        Ok(pick_server(&servers, choice, people).map_or(target.clone(), |s| LaunchTarget::server(place, s.job.clone())))
    }

    /// Дозволяє кілька клієнтів. Повертає false, якщо не вийшло або людина відмовилася.
    pub async fn prepare_multi(&self) -> bool {
        if !self.model.settings.borrow().multi_client {
            self.tell(tr!("To launch several accounts, turn on “Allow several clients” in the settings.")).await;
            return false;
        }
        let hold = || {
            let held = self.multi.borrow_mut().try_hold();
            self.show_header();
            held
        };
        if hold() {
            return true;
        }
        if !clients::all().is_empty() {
            let question = tr!("Roblox is already running (maybe in the tray by the clock) and will not let other windows open.\nClose it and continue?");
            if !self.confirm(question).await {
                return false;
            }
            clients::close(|_| true).await;
            if hold() {
                return true;
            }
        }
        self.tell(tr!("Could not allow several clients. Close Roblox and other account managers and try again.")).await;
        false
    }

    /// Додає гру до останніх. Назву питаємо у фоні: запуск на неї не чекає.
    fn remember_game(self: &Rc<Self>, target: LaunchTarget) {
        let Some(place_id) = target.place_id() else { return };
        self.run(|app| async move {
            let name = app.net.with_cancel(&app.closing).ask(move |api| api.game_name(place_id)).await;
            let name = name.ok().flatten().unwrap_or_default();
            app.model.settings.borrow_mut().add_recent(SavedGame { place_id, name });
            app.save_settings();
            Ok(())
        });
    }

    /// Roblox під вибраним акаунтом, але без гри: видно меню самого Roblox.
    pub async fn open_home(self: &Rc<Self>) -> Result<()> {
        let Some(account) = self.selected_one().filter(|_| !self.is_running()) else { return Ok(()) };
        if !clients::all().is_empty() && !self.prepare_multi().await {
            return Ok(());
        }
        let ticket = self.net.with_cancel(&self.closing).ticket(&account).await?;
        self.supervisor.close_existing(&account).await;
        self.supervisor.remove(&account); // без гри перезапускати нічого
        let uri = launch_uri::build_home(&ticket, &account.tracker_id, Utc::now().timestamp_millis());
        let use_launcher = self.model.settings.borrow().use_launcher;
        work(move || clients::open(&uri, use_launcher)).await?;
        self.set_state(&account, states::LAUNCHED_WITHOUT_GAME);
        Ok(())
    }

    /// Закриває вікна акаунтів і одразу повертає їх у ту саму гру.
    pub async fn restart(self: &Rc<Self>, accounts: Vec<Account>) -> Result<()> {
        if accounts.is_empty() {
            return Ok(());
        }
        if self.is_running() {
            return Err(tr!("Another launch is in progress. Wait until it ends and try again.").into());
        }
        let closed: HashSet<i64> = accounts.iter().filter(|a| self.supervisor.is_closed(a)).map(|a| a.user_id).collect();
        let net = self.net.with_cancel(&self.closing);
        let mut plan = vec![];
        for account in accounts {
            let last = self.place_now(account.user_id).map_or(0, |p| p.place_id);
            let target = match self.supervisor.restart_target(&net, &account, last, &self.closing).await?.or_else(|| pinned(&account)) {
                Some(target) => target,
                None => self.target().await?,
            };
            plan.push((Some(target), account));
        }
        // Поки дізнавалися, куди повертати, акаунт могли закрити.
        plan.retain(|(_, a)| closed.contains(&a.user_id) || !self.supervisor.is_closed(a));
        if plan.is_empty() {
            return Ok(());
        }
        log::write(tr!("Restarting: {}.", self.names(&Vec::from_iter(plan.iter().map(|(_, a)| a.clone())))));
        self.launch_all(plan).await
    }

    // ---------- Закриття ----------

    /// Чи є що закривати: акаунт відкритий, завантажується, стоїть у черзі або чекає повернення після вильоту.
    pub fn can_close(&self, account: &Account) -> bool {
        self.supervisor.is_watched(account) || (self.is_running() && [states::QUEUED, states::LAUNCHING].contains(&self.state(account.user_id).as_str()))
    }

    /// Закриває акаунти на прохання гравця. Це не виліт, тож самі вони не повернуться.
    pub async fn close_accounts(self: &Rc<Self>, accounts: Vec<Account>) {
        let chosen: Vec<Account> = accounts.into_iter().filter(|a| self.can_close(a)).collect();
        for account in &chosen {
            self.set_state(account, states::CLOSED_BY_PLAYER);
        }
        self.supervisor.close_for_player(&chosen).await;
        self.tick();
    }

    /// Закриває вибрані в таблиці вікна, навіть якщо їхній власник невідомий.
    pub async fn close_clients(self: &Rc<Self>, pids: Vec<u32>) -> Result<()> {
        if pids.is_empty() {
            return Err(tr!("Pick a window in the table.").into());
        }
        let owners = self.model.accounts.borrow().iter().filter(|a| pids.contains(&self.supervisor.pid_of(a.user_id))).cloned().collect();
        self.close_accounts(owners).await;
        clients::close(|c| pids.contains(&c.pid)).await;
        self.tick();
        Ok(())
    }

    pub async fn close_all(self: &Rc<Self>) -> Result<()> {
        let accounts = self.model.accounts.borrow().clone();
        if clients::all().is_empty() && !accounts.iter().any(|a| self.can_close(a)) {
            log::write(tr!("Roblox is not running."));
            return Ok(());
        }
        if self.confirm(tr!("Close all Roblox windows?")).await {
            self.close_everything().await?;
        }
        Ok(())
    }

    pub async fn close_everything(self: &Rc<Self>) -> Result<()> {
        // Спершу позначаємо закритими, а вже тоді зупиняємо запуск: інакше черга встигла б відкрити ще когось.
        let accounts = self.model.accounts.borrow().clone();
        let chosen: Vec<Account> = accounts.into_iter().filter(|a| self.can_close(a)).collect();
        for account in &chosen {
            self.set_state(account, states::CLOSED_BY_PLAYER);
        }
        if let Some(running) = self.running.borrow().as_ref() {
            running.cancel();
        }
        let (launches, open) = (self.launches.get(), HashSet::<u32>::from_iter(clients::all().iter().map(|c| c.pid)));
        self.supervisor.close_for_player(&chosen).await;
        // Лишилися вікна, власник яких невідомий. Якщо людина вже запускає когось знову, нові вікна не чіпаємо.
        clients::close(|c| launches == self.launches.get() || open.contains(&c.pid)).await;
        if self.model.settings.borrow().multi_client {
            self.multi.borrow_mut().try_hold();
        }
        log::write(tr!("All Roblox windows are closed."));
        self.tick();
        Ok(())
    }

    /// Акаунти, вікна яких вибрано в таблиці.
    pub fn owners(&self, pids: &[u32]) -> Vec<i64> {
        ids(&Vec::from_iter(pids.iter().filter_map(|pid| self.supervisor.owner(*pid))))
    }

    /// Скільки пам'яті займає Roblox разом.
    pub fn roblox_memory(&self) -> i64 {
        self.usage.borrow().iter().map(|u| u.memory_mb).sum()
    }
}

fn pinned(account: &Account) -> Option<LaunchTarget> {
    if account.pinned_place.is_empty() { None } else { LaunchTarget::parse(&account.pinned_place, &account.pinned_job) }
}

/// Сервери, збережені в наборі, у вигляді цілей запуску.
pub fn to_servers(points: &std::collections::BTreeMap<i64, rbx_core::LaunchPoint>) -> HashMap<i64, LaunchTarget> {
    points.iter().map(|(id, p)| (*id, LaunchTarget::server(p.place_id, p.job_id.clone()))).collect()
}
