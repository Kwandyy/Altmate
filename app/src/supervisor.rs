//! Знає, яке вікно Roblox належить якому акаунту, і доглядає за запущеними акаунтами.

use rbx_core::{states, tr};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use rbx_core::api::{ApiError, Result};
use rbx_core::automation::{afk_is_due, economy_is_on, AwaitedWindow, RelaunchPolicy, RelaunchRules, Time};
use rbx_core::client_log::ClientLogFile;
use rbx_core::graphics::GraphicsOptions;
use rbx_core::layout::{Size, SizeKeeper, SizeStep};
use rbx_core::memory::{learn, Room, USUAL_CLIENT_MB};
use rbx_core::squad::{ClientStarter, SquadApi};
use rbx_core::text::gigabytes;
use rbx_core::{client_finder, roblox_settings, Account, AppSettings, Cancel, LaunchTarget, WindowPlace};

use crate::log;
use crate::net::Net;
use crate::tasks::{sleep, spawn, work};
use crate::win::clients::{self, Client, Usage, Window};
use crate::win::{input, system};

/// Дані програми: ними користуються і вікно, і нагляд за Roblox.
#[derive(Default)]
pub struct Model {
    pub settings: RefCell<AppSettings>,
    pub accounts: RefCell<Vec<Account>>,
    /// Налаштування змінилися поза сторінками, їх треба зберегти.
    pub unsaved: Cell<bool>,
}

impl Model {
    pub fn find(&self, id: i64) -> Option<Account> {
        self.accounts.borrow().iter().find(|a| a.user_id == id).cloned()
    }

    /// Ім'я для вікна й журналу: без ніка, якщо їх просили ховати.
    pub fn shown(&self, account: &Account) -> String {
        if !self.settings.borrow().hide_usernames {
            return account.display_name().to_owned();
        }
        let at = self.accounts.borrow().iter().position(|a| a.user_id == account.user_id);
        at.map_or(tr!("Account").into(), |i| tr!("Account {}", i + 1))
    }
}

/// Терміни, за якими програма робить висновки.
pub struct Limits {
    /// Гра, що завантажується, має працювати на повну.
    pub loading: Duration,
    /// Скільки клієнт може не відповідати, перш ніж вважати його завислим.
    pub hung: Duration,
    /// Скільки після запуску акаунт може не з'являтися у грі.
    pub grace: Duration,
    /// Скільки найбільше чекати, доки акаунт зайде в гру. Слабкому комп'ютеру треба кілька хвилин.
    pub patience: Duration,
    /// Скільки після входу гра ще довантажується.
    pub settle: Duration,
    /// Скільки чекати, якщо журнал Roblox нічого не каже.
    pub blind: Duration,
    /// Коли повірити сайту, що акаунт у грі, хоч журнал клієнта цього не каже: сайт поспішає.
    pub trust_site: Duration,
    /// Скільки клієнт має пропрацювати, щоб за ним судити, скільки пам'яті бере акаунт.
    pub typical: Duration,
    /// За який час графік показує одну точку.
    pub point: Duration,
}

pub fn limits() -> Limits {
    let s = Duration::from_secs;
    Limits { loading: s(60), hung: s(60), grace: s(90), patience: s(240), settle: s(30), blind: s(60), trust_site: s(150), typical: s(180), point: s(30) }
}

/// Запущений акаунт.
struct Watched {
    /// Куди повертати після вильоту. Нічого, якщо вікно лишилося з минулого запуску програми.
    target: Option<LaunchTarget>,
    /// Клієнти, що працювали до запуску.
    before: HashSet<u32>,
    /// Коли запустили. Нічого, якщо нового вікна не чекаємо.
    launched: Option<Time>,
    /// Скільки ще чекати, доки зайде в гру, понад звичайне: людина попросила.
    extra: Duration,
    /// Людина попросила не чекати й запускати наступних.
    skipped: bool,
    policy: RelaunchPolicy,
    /// 0, якщо вікна немає.
    pid: u32,
    gave_up_reported: bool,
    /// Гравець сам вийшов у меню Roblox.
    in_menu: bool,
    /// Гравець сам закрив акаунт: не повертаємо, доки він не запустить його знову.
    closed: bool,
    log: Option<ClientLogFile>,
    log_pid: u32,
    appeared: Option<Time>,
    /// Коли клієнт зайшов у гру.
    connected: Option<Time>,
    /// Сайт Roblox уже показує акаунт у грі. Потрібно, якщо журнал клієнта про це мовчить.
    present: bool,
    /// Розмір, який має тримати вікно.
    size: Option<SizeKeeper>,
}

impl Watched {
    fn new(target: Option<LaunchTarget>, before: HashSet<u32>) -> Self {
        let now = Utc::now();
        Self {
            target,
            before,
            launched: Some(now),
            extra: Duration::ZERO,
            skipped: false,
            policy: RelaunchPolicy::new(now),
            pid: 0,
            gave_up_reported: false,
            in_menu: false,
            closed: false,
            log: None,
            log_pid: 0,
            appeared: None,
            connected: None,
            present: false,
            size: None,
        }
    }

    /// Гру запущено, але акаунт ще не в ній.
    fn is_connecting(&self) -> bool {
        let limits = limits();
        let Some(launched) = self.launched.filter(|t| !self.closed && since(*t) < limits.patience + self.extra) else { return false };
        let appeared = self.appeared.filter(|t| *t >= launched);
        match appeared {
            _ if self.connected.is_some() || self.present => false,
            None => self.pid == 0,             // вікна ще немає
            Some(_) if self.pid == 0 => false, // було й закрилося
            Some(_) if self.log.is_some() => true,
            Some(t) => since(t) < limits.blind + self.extra, // журналу не видно, тож вирішує час
        }
    }

    /// Разом із першими секундами в грі, коли вона ще довантажується.
    fn is_loading(&self) -> bool {
        self.is_connecting() || self.pid != 0 && self.connected.is_some_and(|t| since(t) < limits().settle)
    }
}

type OnLost = Box<dyn Fn(&Account)>;

/// Відповідь людини, поки черга стоїть, бо бракує пам'яті.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Launch,
    Skip,
}

pub struct Supervisor {
    model: Rc<Model>,
    watched: RefCell<HashMap<i64, Watched>>,
    /// Вікно акаунта зникло саме, без команди програми.
    lost: RefCell<Option<OnLost>>,
    /// Клієнти, які саме закриваються.
    closing: RefCell<HashSet<u32>>,
    last_afk: Cell<Instant>,
    // Режим економії та фонові вікна.
    economy: RefCell<HashSet<u32>>,
    background: RefCell<HashMap<u32, bool>>,
    denied: Cell<bool>,
    last_background_trim: Cell<Option<Instant>>,
    // Догляд.
    hung_since: RefCell<HashMap<u32, Instant>>,
    last_trim: Cell<Instant>,
    // Пам'ять.
    /// Скільки бере один клієнт. У налаштування потрапляє, лише коли помітно змінилося.
    each_mb: Cell<i64>,
    last_lesson: Cell<Instant>,
    /// Черга стоїть, бо для наступного акаунта бракує пам'яті.
    paused: RefCell<Option<(i64, Room)>>,
    choice: Cell<Option<Choice>>,
}

/// З такою зайнятою пам'яттю, у відсотках, Windows уже пише її на диск, і все сповільнюється.
const TIGHT_MEMORY: i32 = 90;


/// Закріплене вікно має власний розмір.
fn pinned(account: &Account) -> bool {
    account.pin_window && account.window.is_some()
}

fn since(time: Time) -> Duration {
    (Utc::now() - time).to_std().unwrap_or_default()
}

fn local_roblox() -> PathBuf {
    Path::new(&std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("Roblox")
}

impl Supervisor {
    pub fn new(model: Rc<Model>) -> Self {
        Self {
            model,
            watched: RefCell::default(),
            lost: RefCell::default(),
            closing: RefCell::default(),
            last_afk: Cell::new(Instant::now()),
            economy: RefCell::default(),
            background: RefCell::default(),
            denied: Cell::new(false),
            last_background_trim: Cell::new(None),
            hung_since: RefCell::default(),
            last_trim: Cell::new(Instant::now()),
            each_mb: Cell::new(0),
            last_lesson: Cell::new(Instant::now()),
            paused: RefCell::default(),
            choice: Cell::new(None),
        }
    }

    pub fn on_lost(&self, action: impl Fn(&Account) + 'static) {
        self.lost.replace(Some(Box::new(action)));
    }

    fn rules(&self) -> RelaunchRules {
        RelaunchRules { grace: limits().grace, max_attempts: self.model.settings.borrow().give_up_after }
    }

    // ---------- Хто запущений ----------

    /// Ручний запуск: забути попередні невдачі й те, що акаунт закривали.
    pub fn forget(&self, account: &Account) {
        let mut watched = self.watched.borrow_mut();
        // Запис закритого акаунта прибираємо: якщо запуск скасують, автоперезапуск не має його відкрити.
        if watched.get(&account.user_id).is_some_and(|w| w.closed) {
            watched.remove(&account.user_id);
        } else if let Some(w) = watched.get_mut(&account.user_id) {
            w.policy = RelaunchPolicy::new(Utc::now());
        }
    }

    pub fn remove(&self, account: &Account) {
        self.watched.borrow_mut().remove(&account.user_id);
    }

    /// Чи є що закривати: вікно відкрите, ще завантажується або акаунт чекає повернення після вильоту.
    pub fn is_watched(&self, account: &Account) -> bool {
        self.watched.borrow().get(&account.user_id).is_some_and(|w| !w.closed)
    }

    pub fn is_closed(&self, account: &Account) -> bool {
        self.watched.borrow().get(&account.user_id).is_some_and(|w| w.closed)
    }

    /// 0, якщо вікна немає.
    pub fn pid_of(&self, id: i64) -> u32 {
        self.watched.borrow().get(&id).map_or(0, |w| w.pid)
    }

    pub fn is_open(&self, id: i64) -> bool {
        self.pid_of(id) != 0
    }

    pub fn owner(&self, pid: u32) -> Option<Account> {
        let watched = self.watched.borrow();
        self.model.accounts.borrow().iter().find(|a| pid != 0 && watched.get(&a.user_id).is_some_and(|w| w.pid == pid)).cloned()
    }

    /// Вікна Roblox у порядку акаунтів у списку.
    pub fn windows(&self) -> Vec<(Client, Option<Account>)> {
        let order: HashMap<i64, usize> = self.model.accounts.borrow().iter().enumerate().map(|(i, a)| (a.user_id, i)).collect();
        let mut windows: Vec<_> = clients::all().into_iter().filter(|c| c.window != 0).map(|c| (c, self.owner(c.pid))).collect();
        windows.sort_by_key(|(c, a)| (a.as_ref().map_or(usize::MAX, |a| order[&a.user_id]), c.pid));
        windows
    }

    /// Прив'язує вікна до акаунтів. Викликається кілька разів на хвилину.
    pub fn assign(&self) {
        let all = clients::all();
        self.notice_lost(&all);
        let accounts = self.model.accounts.borrow().clone();
        for client in all.iter().filter(|c| c.window != 0) {
            if self.watched.borrow().values().any(|w| w.pid == client.pid) {
                continue;
            }
            // Надійна ознака: номер акаунта в командному рядку клієнта.
            let line = clients::command_line(client.pid);
            let known = accounts.iter().find(|a| !a.tracker_id.is_empty() && line.contains(&a.tracker_id));
            // Запасна: нове вікно, коли свого вікна чекає рівно один акаунт. Інакше не вгадуємо.
            let Some(account) = known.or_else(|| self.guess(client.pid).and_then(|id| accounts.iter().find(|a| a.user_id == id))) else { continue };
            if !self.is_closed(account) {
                self.adopt(*client, account);
            }
        }
    }

    fn notice_lost(&self, all: &[Client]) {
        let mut gone = vec![];
        for (id, w) in self.watched.borrow_mut().iter_mut() {
            if w.pid != 0 && !all.iter().any(|c| c.pid == w.pid) {
                w.pid = 0;
                gone.push(*id);
            }
        }
        for account in gone.into_iter().filter_map(|id| self.model.find(id)) {
            if let Some(report) = &*self.lost.borrow() {
                report(&account);
            }
        }
    }

    fn guess(&self, pid: u32) -> Option<i64> {
        let watched = self.watched.borrow();
        let awaited = watched.iter().filter(|(_, w)| w.pid == 0 && !w.before.contains(&pid)).map(|(id, w)| AwaitedWindow {
            user_id: *id,
            launched: w.launched.unwrap_or(DateTime::UNIX_EPOCH),
            appeared: w.appeared,
        });
        AwaitedWindow::guess(awaited, Utc::now())
    }

    /// Вікно знайшло свого власника.
    fn adopt(&self, client: Client, account: &Account) {
        {
            let mut watched = self.watched.borrow_mut();
            // Вікно лишилося з минулого запуску програми: знаємо чиє, але не знаємо, куди перезапускати.
            let w = watched.entry(account.user_id).or_insert_with(|| Watched::new(None, HashSet::new()));
            if w.pid != 0 {
                return;
            }
            (w.pid, w.appeared, w.size) = (client.pid, Some(Utc::now()), None);
            (w.connected, w.present) = (None, false);
        }
        let settings = self.model.settings.borrow();
        let title = if settings.hide_usernames { "Roblox".into() } else { format!("Roblox: {}", account.display_name()) };
        clients::set_title(client.window, &title);
        if settings.layout.has_size() && !pinned(account) {
            // Вікно, яке лишилося з минулого запуску програми, не чіпаємо: його міг розтягнути сам гравець.
            if clients::just_opened(client.pid) {
                let place = settings.remember_windows.then(|| account.sized_window.or(account.window)).flatten();
                drop(settings);
                self.set_size(client.window, Some(account), place);
            }
        } else if let Some(place) = account.window.filter(|_| settings.remember_windows || account.pin_window) {
            drop(settings);
            self.put(client.window, place, Some(account));
        }
    }

    // ---------- Пам'ять ----------

    /// Скільки акаунтів ще витримає комп'ютер.
    pub fn room(&self, usage: &[Usage]) -> Room {
        let m = system::memory();
        let each_mb = match (self.each_mb.get(), self.model.settings.borrow().client_mb) {
            (0, 0) => USUAL_CLIENT_MB,
            (0, saved) => saved.into(),
            (learned, _) => learned,
        };
        Room { total_mb: m.total_mb, used_mb: m.used_mb, clients: usage.iter().map(|u| u.memory_mb).collect(), each_mb }
    }

    /// Дізнається, скільки пам'яті насправді бере один акаунт у цій грі.
    pub fn learn_memory(&self, usage: &[Usage]) {
        // Коли пам'яті обмаль, Windows відбирає її в усіх, і вимір нічого не каже.
        if self.last_lesson.get().elapsed() < limits().typical / 3 || system::memory().percent >= 85 {
            return;
        }
        // Звільнена пам'ять швидко повертається, тож дивимося й на найбільше, що клієнт займав. Під час завантаження він бере трохи більше.
        let usual = |u: &Usage| u.memory_mb.max(u.peak_mb * 85 / 100);
        let ready: Vec<i64> = usage.iter().filter(|u| u.has_window() && u.age() > limits().typical).map(usual).collect();
        if ready.is_empty() {
            return;
        }
        self.last_lesson.set(Instant::now());
        let measured = ready.iter().sum::<i64>() / ready.len() as i64;
        let mut s = self.model.settings.borrow_mut();
        let known = if self.each_mb.get() > 0 { self.each_mb.get() } else { s.client_mb.into() };
        let each = learn(known, measured);
        self.each_mb.set(each);
        if (each - i64::from(s.client_mb)).abs() * 20 > each {
            s.client_mb = each as i32;
            self.model.unsaved.set(true);
        }
    }

    /// Чому черга стоїть і хто в ній наступний. Нічого, якщо вона рухається.
    pub fn paused(&self) -> Option<(i64, Room)> {
        self.paused.borrow().clone()
    }

    /// Людина вирішила не чекати, доки звільниться пам'ять.
    pub fn choose(&self, choice: Choice) {
        self.choice.set(Some(choice));
    }

    /// Черга закінчилася або її зупинили.
    pub fn end_queue(&self) {
        self.paused.take();
        self.choice.take();
    }

    // ---------- Очікування на завантаження ----------

    /// Скільки акаунт уже завантажується і скільки на нього чекатимуть. Нічого, якщо не чекають.
    pub fn loading_time(&self, id: i64) -> Option<(Duration, Duration)> {
        let watched = self.watched.borrow();
        let w = watched.get(&id).filter(|w| w.is_connecting() && !w.skipped)?;
        Some((since(w.launched?), limits().patience + w.extra))
    }

    /// Не чекати на цей акаунт: він довантажиться сам, а черга піде далі.
    pub fn skip(&self, id: i64) {
        if let Some(w) = self.watched.borrow_mut().get_mut(&id) {
            w.skipped = true;
        }
    }

    /// Чекати на цей акаунт довше, ніж зазвичай.
    pub fn wait_longer(&self, id: i64) {
        if let Some(w) = self.watched.borrow_mut().get_mut(&id) {
            w.extra += limits().patience;
        }
    }

    // ---------- Закриття на прохання гравця ----------

    /// Закриває акаунти на прохання гравця. Це не виліт: ні черга запуску, ні автоперезапуск їх не повернуть.
    pub async fn close_for_player(&self, accounts: &[Account]) {
        let mut open = vec![];
        for a in accounts {
            let mut watched = self.watched.borrow_mut();
            // Акаунт у черзі ще не має свого запису.
            let w = watched.entry(a.user_id).or_insert_with(|| Watched { launched: None, ..Watched::new(None, HashSet::new()) });
            if w.pid != 0 {
                open.push(w.pid);
                w.launched = None; // нового вікна вже не чекаємо
            }
            (w.closed, w.pid) = (true, 0);
        }
        open.extend(self.late_windows(accounts));
        self.close_pids(open).await;
    }

    /// Закриває вікна, які завантажилися вже після того, як гравець закрив акаунт.
    pub async fn close_late(&self) {
        let accounts = self.model.accounts.borrow().clone();
        self.close_pids(self.late_windows(&accounts)).await;
    }

    fn late_windows(&self, accounts: &[Account]) -> Vec<u32> {
        let closed: Vec<_> = accounts.iter().filter(|a| !a.tracker_id.is_empty() && self.is_closed(a)).collect();
        if closed.is_empty() {
            return vec![];
        }
        let owned: HashSet<u32> = self.watched.borrow().values().map(|w| w.pid).collect();
        // Лише надійна ознака: чуже вікно закрити не можна.
        let late = |pid: &u32| {
            let line = clients::command_line(*pid);
            closed.iter().any(|a| line.contains(&a.tracker_id))
        };
        clients::all().iter().map(|c| c.pid).filter(|pid| !owned.contains(pid)).filter(late).collect()
    }

    async fn close_pids(&self, pids: Vec<u32>) {
        let chosen: HashSet<u32> = pids.into_iter().filter(|p| self.closing.borrow_mut().insert(*p)).collect();
        if chosen.is_empty() {
            return;
        }
        clients::close(|c| chosen.contains(&c.pid)).await;
        self.closing.borrow_mut().retain(|p| !chosen.contains(p));
    }

    // ---------- Розмір і місце вікон ----------

    /// Відтепер вікно акаунта має тримати цей розмір.
    fn keep(&self, account: Option<&Account>, size: Size) {
        let mut watched = self.watched.borrow_mut();
        if let Some(w) = account.and_then(|a| watched.get_mut(&a.user_id)) {
            w.size = Some(SizeKeeper::new(size));
        }
    }

    fn put(&self, window: Window, place: WindowPlace, account: Option<&Account>) {
        if let Some(game) = clients::place(window, place) {
            self.keep(account, game);
        }
    }

    fn set_size(&self, window: Window, account: Option<&Account>, at: Option<WindowPlace>) {
        let size = self.model.settings.borrow().layout.size();
        clients::resize(window, size, at);
        self.keep(account, size);
    }

    /// Дає вибраний розмір уже відкритим вікнам. Повертає їхню кількість.
    pub fn resize_all(&self) -> usize {
        let windows: Vec<_> = self.windows().into_iter().filter(|(_, a)| !a.as_ref().is_some_and(pinned)).collect();
        for (client, account) in &windows {
            self.set_size(client.window, account.as_ref(), clients::read_place(client.window));
        }
        windows.len()
    }

    /// Повертає вікнам розмір, якщо його змінив сам Roblox. Ручні зміни не чіпає.
    pub fn keep_sizes(&self) {
        let has_size = self.model.settings.borrow().layout.has_size();
        for (client, account) in self.windows() {
            let Some(account) = account.filter(|_| !input::is_dragging(client.window)) else { continue };
            let appeared = self.watched.borrow().get(&account.user_id).and_then(|w| w.appeared);
            let loading = has_size && !pinned(&account) && appeared.is_some_and(|t| since(t) < limits().loading);
            self.keep_size(client.window, &account, loading);
        }
    }

    /// Гравець щойно відпустив вікно, яке рухав або розтягував.
    pub fn dragged(&self, window: Window) {
        if let Some((_, Some(account))) = self.windows().into_iter().find(|(c, _)| c.window == window) {
            self.keep_size(window, &account, false);
        }
    }

    fn keep_size(&self, window: Window, account: &Account, loading: bool) {
        if clients::is_busy(window) {
            return;
        }
        let now = clients::game_size(window);
        let (step, wanted) = {
            let mut watched = self.watched.borrow_mut();
            let Some(size) = watched.get_mut(&account.user_id).and_then(|w| w.size.as_mut()) else { return };
            (size.check(now, loading), size.wanted())
        };
        let (layout, hidden) = {
            let s = self.model.settings.borrow();
            (s.layout, s.hide_usernames)
        };
        match step {
            SizeStep::Fine => {}
            SizeStep::Resize => clients::resize(window, wanted, None),
            SizeStep::DropFrame => spawn(async move {
                clients::set_frames(vec![window], true, layout.topmost).await;
                clients::resize(window, wanted, None);
            }),
            SizeStep::GiveUp => {
                spawn(clients::set_frames(vec![window], layout.borderless, layout.topmost));
                let name = if hidden { tr!("Account") } else { account.display_name() };
                log::write(tr!("{}: Roblox does not let the window become {}×{}, it stays {}×{}.", name, wanted.width, wanted.height, now.width, now.height));
            }
        }
    }

    /// Запам'ятовує місця вікон. Повертає true, якщо щось змінилося і його треба зберегти.
    pub fn remember_windows(&self) -> bool {
        let (on, sized) = {
            let s = self.model.settings.borrow();
            (s.remember_windows, s.layout.has_size())
        };
        if !on {
            return false;
        }
        let windows: HashMap<u32, Window> = clients::all().iter().map(|c| (c.pid, c.window)).collect();
        let watched = self.watched.borrow();
        let mut changed = false;
        for a in self.model.accounts.borrow_mut().iter_mut().filter(|a| !a.pin_window) {
            let Some(&window) = watched.get(&a.user_id).and_then(|w| windows.get(&w.pid)) else { continue };
            // Гра на весь екран: мале вікно туди не повертаємо.
            let Some(place) = clients::read_place(window).filter(|_| !(sized && clients::is_busy(window))) else { continue };
            changed |= a.remember(place, sized);
        }
        changed
    }

    /// Розкладає вікна сіткою. Повертає їхню кількість.
    pub async fn arrange(&self) -> usize {
        let windows = self.windows();
        for (client, account) in &windows {
            if let Some(place) = account.as_ref().filter(|a| a.pin_window).and_then(|a| a.window) {
                self.put(client.window, place, account.as_ref());
            }
        }
        let grid: Vec<_> = windows.iter().filter(|(_, a)| !a.as_ref().is_some_and(|a| a.out_of_grid || pinned(a))).collect();
        let layout = self.model.settings.borrow().layout;
        let places = clients::grid(grid.iter().map(|(c, _)| c.window).collect(), layout).await;
        for ((client, account), place) in grid.into_iter().zip(places) {
            self.put(client.window, place, account.as_ref());
        }
        windows.len()
    }

    // ---------- Анти-АФК ----------

    /// Скільки вікон отримали натискання і скільки їх було. Нічого, якщо ще не час або вікон немає.
    pub async fn anti_afk(&self, now: bool) -> Option<(usize, usize)> {
        let (minutes, action) = {
            let s = self.model.settings.borrow();
            (s.anti_afk_minutes, s.afk_action)
        };
        let interval = Duration::from_secs(60 * minutes.max(1) as u64);
        if !now && !afk_is_due(self.last_afk.get().elapsed(), interval, input::user_idle()) {
            return None;
        }
        self.last_afk.set(Instant::now());
        let windows: Vec<_> = clients::all().iter().map(|c| c.window).filter(|w| *w != 0).collect();
        if windows.is_empty() {
            return None;
        }
        let count = windows.len();
        Some((work(move || input::tap(&windows, action)).await, count))
    }

    // ---------- Перезапуск ----------

    /// Запускає знову акаунти, які вилетіли з гри.
    pub async fn relaunch(
        &self,
        net: &Net,
        launch: impl AsyncFn(Account, LaunchTarget) -> Result<()>,
        report: impl Fn(&Account, &str),
        cancel: &Cancel,
    ) -> Result<()> {
        let known = |a: &Account| !a.no_relaunch && self.watched.borrow().get(&a.user_id).is_some_and(|w| w.target.is_some());
        let accounts: Vec<_> = self.model.accounts.borrow().iter().filter(|a| known(a)).cloned().collect();
        for account in accounts {
            if !self.is_watched(&account) {
                continue;
            }
            let asker = account.clone();
            let status = cancel.wrap(net.ask(move |api| api.statuses(&asker, &[asker.user_id]))).await?;
            let mut in_game = match status {
                Ok(statuses) => statuses.get(&account.user_id).is_some_and(|s| s.kind == rbx_core::api::PlayerStatus::IN_GAME),
                Err(e @ ApiError::SessionExpired) => {
                    report(&account, &e.to_string());
                    continue;
                }
                Err(ApiError::Cancelled) => return Err(ApiError::Cancelled),
                Err(_) => continue, // невідомо, тому нічого не робимо
            };
            if !self.is_watched(&account) {
                continue; // поки чекали відповіді, вікно закрили навмисно
            }
            self.read_log(&account);
            let (keep_menu, when_left) = {
                let s = self.model.settings.borrow();
                (s.keep_menu, s.relaunch_when_left)
            };
            if !in_game && self.watched.borrow().get(&account.user_id).is_some_and(Watched::is_connecting) {
                continue; // повільно завантажується, а не вилетів
            }
            let rules = self.rules();
            let open = self.is_open(account.user_id);
            // Рішення ухвалюємо одразу, поки запис акаунта в руках, а розповідаємо про нього вже потім.
            let verdict = {
                let mut watched = self.watched.borrow_mut();
                let Some(w) = watched.get_mut(&account.user_id) else { continue };
                if in_game {
                    w.in_menu = false;
                } else if keep_menu && w.in_menu {
                    // Вийшов сам, тож це не виліт. Якщо потім закриє й вікно, теж не повертаємо.
                    w.policy.observe(true, Utc::now(), &rules);
                    drop(watched);
                    if open {
                        report(&account, states::LEFT_TO_MENU);
                    }
                    continue;
                }
                if !when_left && open {
                    in_game = true; // просили стежити лише за вікном
                }
                if w.policy.observe(in_game, Utc::now(), &rules) {
                    Some(w.target.clone())
                } else {
                    let gave_up = !in_game && w.policy.gave_up(&rules) && !std::mem::replace(&mut w.gave_up_reported, true);
                    drop(watched);
                    if in_game {
                        report(&account, states::IN_GAME);
                    } else if gave_up {
                        report(&account, states::CRASHED_FOR_GOOD);
                    }
                    None
                }
            };
            let Some(Some(target)) = verdict else { continue };
            report(&account, states::CRASHED);
            let target = self.rejoin_target(net, &account, target, cancel).await?;
            if self.is_watched(&account) {
                launch(account, target).await?;
            }
        }
        Ok(())
    }


    fn log_folder() -> PathBuf {
        local_roblox().join("logs")
    }

    fn read_log(&self, account: &Account) {
        let mut watched = self.watched.borrow_mut();
        // Коли вікна вже немає, лишається те, що знали раніше.
        let Some(w) = watched.get_mut(&account.user_id).filter(|w| w.pid != 0) else { return };
        if w.log.is_none() || w.log_pid != w.pid {
            (w.log, w.log_pid) = (None, w.pid);
            let Some(started) = clients::started(w.pid) else { return };
            w.log = ClientLogFile::find(&Self::log_folder(), account.user_id, started);
        }
        if let Some(log) = &mut w.log {
            log.update();
        }
        if w.log.as_ref().is_some_and(|l| l.log.user_id > 0 && l.log.user_id != account.user_id) {
            w.log = None; // виявилося, що це журнал іншого акаунта
        }
        let connected = w.log.as_ref().is_some_and(|l| l.log.connected);
        w.connected = connected.then(|| w.connected.unwrap_or_else(Utc::now));
        let seen = w.log.as_ref().map(|l| (l.log.in_menu, l.log.place_from_menu)).unwrap_or_default();
        w.in_menu = seen.0;
        // У меню вибрали іншу гру: після вильоту повертаємо вже в неї.
        if seen.1 > 0 {
            w.target = Some(LaunchTarget::Place(seen.1));
        }
    }

    /// Куди повернути акаунт після ручного перезапуску: на той самий сервер, якщо він у грі.
    /// `last_place`: гра, у якій його востаннє бачили; потрібна, коли вікно лишилося з минулого запуску програми.
    pub async fn restart_target(&self, net: &Net, account: &Account, last_place: i64, cancel: &Cancel) -> Result<Option<LaunchTarget>> {
        self.read_log(account);
        let target = self.watched.borrow().get(&account.user_id).and_then(|w| w.target.clone());
        let place = match target {
            Some(LaunchTarget::Place(place)) if place > 0 => place,
            Some(LaunchTarget::Server(server)) => server.place,
            Some(LaunchTarget::Place(_)) | None => last_place,
            other => return Ok(other),
        };
        if place == 0 {
            return Ok(None);
        }
        match cancel.wrap(net.current_server(account, place)).await? {
            Ok(Some(server)) => return Ok(Some(LaunchTarget::Server(server))),
            Err(e @ (ApiError::SessionExpired | ApiError::Cancelled)) => return Err(e),
            _ => {} // сервера не знаємо, але гру знаємо
        }
        self.rejoin_target(net, account, LaunchTarget::Place(place), cancel).await.map(Some)
    }

    /// Повертає акаунт до решти: їхній сервер міг змінитися після запуску.
    async fn rejoin_target(&self, net: &Net, account: &Account, target: LaunchTarget, cancel: &Cancel) -> Result<LaunchTarget> {
        let place = match &target {
            LaunchTarget::Place(place) => *place,
            LaunchTarget::Server(server) => server.place,
            _ => return Ok(target),
        };
        if self.model.settings.borrow().same_server {
            let mates: Vec<_> = self.model.accounts.borrow().iter().filter(|a| a.user_id != account.user_id && self.is_open(a.user_id)).cloned().collect();
            for mate in mates {
                if let Ok(Some(server)) = cancel.wrap(net.current_server(&mate, place)).await? {
                    return Ok(LaunchTarget::Server(server));
                }
            }
        }
        // Старого сервера вже може не існувати.
        Ok(LaunchTarget::Place(place))
    }

    /// Графіка, гучність, FPS і стартовий розмір вікна. Через них запуск не зриваємо.
    fn apply_roblox_settings(&self, account: &Account) {
        if let Err(e) = self.try_apply_roblox_settings(account) {
            log::trace(&format!("Roblox settings were not written: {e}"));
        }
    }

    fn try_apply_roblox_settings(&self, account: &Account) -> std::io::Result<()> {
        let mut s = self.model.settings.borrow_mut();
        let standard = s.graphics == GraphicsOptions::default();
        if s.graphics_written || !standard {
            let folders = clients::roblox_folders();
            for client in client_finder::client_folders(folders.iter().map(PathBuf::as_path)) {
                s.graphics.write(&client)?;
            }
            if s.graphics_written == standard {
                s.graphics_written = !standard;
                self.model.unsaved.set(true);
            }
        }
        let (values, sized) = (roblox_settings::values(&s, account.user_id), s.layout.has_size());
        if values.is_empty() && !sized {
            return Ok(());
        }
        let Some(file) = roblox_settings::find_file(&local_roblox()) else { return Ok(()) };
        if sized && s.roblox_window.is_empty() {
            s.roblox_window = roblox_settings::read_window(&file)?;
            self.model.unsaved.set(true);
        }
        if s.sets_fps() && s.roblox_fps.is_empty() {
            s.roblox_fps = roblox_settings::read_fps(&file)?;
            self.model.unsaved.set(true);
        }
        roblox_settings::apply(&file, &values)?;
        if !sized && !s.roblox_window.is_empty() {
            s.roblox_window.clear(); // повернули, як було
            self.model.unsaved.set(true);
        }
        if !s.sets_fps() && !s.roblox_fps.is_empty() {
            s.roblox_fps.clear();
            self.model.unsaved.set(true);
        }
        Ok(())
    }

    // ---------- Режим економії та фонові вікна ----------

    /// Сайт Roblox показує ці акаунти в грі.
    pub fn seen_in_game(&self, ids: impl Iterator<Item = i64>) {
        let mut watched = self.watched.borrow_mut();
        for id in ids {
            if let Some(w) = watched.get_mut(&id).filter(|w| w.pid != 0 && w.launched.is_some_and(|t| since(t) > limits().trust_site)) {
                w.present = true;
            }
        }
    }

    /// Клієнти, які ще завантажуються: їм потрібна вся швидкість.
    fn loading_pids(&self, usage: &[Usage]) -> HashSet<u32> {
        let waiting: Vec<i64> = self.watched.borrow().iter().filter(|(_, w)| w.is_connecting()).map(|(id, _)| *id).collect();
        waiting.into_iter().filter_map(|id| self.model.find(id)).for_each(|a| self.read_log(&a));
        let watched = self.watched.borrow();
        let loading = |u: &&Usage| match watched.values().find(|w| w.pid == u.pid) {
            Some(w) => w.is_loading(),
            None if u.has_window() => u.age() <= limits().loading,
            None => u.age() <= limits().patience, // вікна ще немає
        };
        usage.iter().filter(loading).map(|u| u.pid).collect()
    }

    pub fn throttle(&self, usage: &[Usage]) {
        let loading = self.loading_pids(usage);
        let open: HashSet<u32> = usage.iter().map(|u| u.pid).collect();
        self.economy.borrow_mut().retain(|p| open.contains(p));
        self.background.borrow_mut().retain(|p, _| open.contains(p));
        let s = self.model.settings.borrow();
        let active = clients::active_pid();
        let due = self.last_background_trim.get().is_none_or(|t| t.elapsed() > Duration::from_secs(60));
        let trim = s.max_alts && s.trim_background && due;
        if trim {
            self.last_background_trim.set(Some(Instant::now()));
        }
        for u in usage {
            let loading = loading.contains(&u.pid);
            self.set_economy(u.pid, economy_is_on(&s, u.pid == active, loading));
            if !u.has_window() {
                continue;
            }
            let background = s.max_alts && u.pid != active && !loading;
            if self.background.borrow_mut().insert(u.pid, background).unwrap_or_default() != background && background && s.minimize_background {
                clients::minimize(u.window);
            }
            if trim && background {
                clients::trim_memory(u.pid);
            }
        }
    }

    fn set_economy(&self, pid: u32, on: bool) {
        if !on {
            // Чужих налаштувань процесу не скасовуємо.
            if self.economy.borrow_mut().remove(&pid) {
                clients::set_slow(pid, false);
            }
            return;
        }
        self.economy.borrow_mut().insert(pid);
        // Повторюємо щоразу: Roblox, поки завантажується, може скинути режим.
        if !clients::set_slow(pid, true) && !self.denied.replace(true) {
            log::write(tr!("Windows did not allow Efficiency mode for Roblox. Try running the app as administrator."));
        }
    }

    /// Викликають, коли програма закривається. Режим економії у вікон лишається, бо їх так запускали,
    /// а сповільнені тимчасово, доки вони у фоні, повертаються до звичайної швидкості.
    pub fn stop_throttling(&self) {
        if !self.model.settings.borrow().economy {
            for pid in self.economy.take() {
                clients::set_slow(pid, false);
            }
        }
    }

    // ---------- Догляд ----------

    /// Закриває завислі й «роздуті» клієнти, звільняє пам'ять. Далі їх поверне автоперезапуск.
    pub async fn care(&self, usage: &[Usage]) -> Vec<Care> {
        let (clean_at, trim_every, max_memory, close_hung, hidden) = {
            let s = self.model.settings.borrow();
            (s.clean_at_percent, s.trim_every_minutes, i64::from(s.max_memory_mb), s.close_hung, s.hide_usernames)
        };
        let mut done = vec![];
        let wait = self.last_trim.get().elapsed();
        let full = clean_at > 0 && wait >= Duration::from_secs(60) && system::memory().percent > clean_at;
        let due = trim_every > 0 && wait >= Duration::from_secs(60 * trim_every as u64);
        if !usage.is_empty() && (full || due) {
            self.last_trim.set(Instant::now());
            let loading = self.loading_pids(usage); // їхня пам'ять зараз потрібна їм самим
            usage.iter().filter(|u| !loading.contains(&u.pid)).for_each(|u| clients::trim_memory(u.pid));
            done.push(Care::Trimmed(usage.iter().map(|u| u.memory_mb).sum()));
        }
        if max_memory == 0 && !close_hung {
            return done;
        }
        let mut bad = vec![];
        let loading = self.loading_pids(usage);
        {
            let mut hung_since = self.hung_since.borrow_mut();
            hung_since.retain(|pid, _| usage.iter().any(|u| u.pid == *pid && !u.responding));
            for u in usage.iter().filter(|u| u.has_window()) {
                if loading.contains(&u.pid) {
                    hung_since.remove(&u.pid); // на слабкому комп'ютері це не зависання
                }
                let hung = !u.responding && !loading.contains(&u.pid) && hung_since.entry(u.pid).or_insert_with(Instant::now).elapsed() > limits().hung;
                if close_hung && hung {
                    bad.push((u.pid, None));
                } else if max_memory > 0 && u.memory_mb > max_memory {
                    bad.push((u.pid, Some(u.memory_mb)));
                }
            }
        }
        for (pid, memory) in bad {
            let name = match self.owner(pid) {
                None => "Roblox".to_owned(),
                Some(_) if hidden => tr!("account").to_owned(),
                Some(a) => a.display_name().to_owned(),
            };
            self.watched.borrow_mut().values_mut().filter(|w| w.pid == pid).for_each(|w| w.pid = 0);
            clients::close(|c| c.pid == pid).await;
            done.push(memory.map_or(Care::ClosedHung(name.clone()), |mb| Care::ClosedHeavy(name, mb)));
        }
        done
    }
}

/// Що зробив догляд за клієнтами.
pub enum Care {
    /// Скільки мегабайтів займав Roblox до звільнення.
    Trimmed(i64),
    ClosedHung(String),
    ClosedHeavy(String, i64),
}

impl ClientStarter for Supervisor {
    async fn close_existing(&self, account: &Account) {
        self.assign();
        // Закриваємо навмисно, це не виліт.
        let pid = self.watched.borrow_mut().get_mut(&account.user_id).map_or(0, |w| std::mem::take(&mut w.pid));
        if pid != 0 {
            clients::close(|c| c.pid == pid).await;
        }
    }

    async fn start(&self, account: &Account, target: &LaunchTarget, uri: &str) -> Result<()> {
        self.apply_roblox_settings(account);
        let memory = system::memory();
        if memory.percent >= TIGHT_MEMORY && clients::all().iter().any(|c| c.window != 0) {
            log::write(tr!("{}% of the computer's memory is in use. New windows may load slowly or crash.", memory.percent));
        }
        let mut fresh = Watched::new(Some(target.clone()), clients::all().iter().map(|c| c.pid).collect());
        let previous = self.watched.borrow_mut().remove(&account.user_id);
        if let Some(old) = &previous {
            fresh.policy = old.policy.clone();
            fresh.policy.relaunched(Utc::now());
        }
        self.watched.borrow_mut().insert(account.user_id, fresh);
        let (uri, launcher) = (uri.to_owned(), self.model.settings.borrow().use_launcher);
        let opened = work(move || clients::open(&uri, launcher)).await;
        if opened.is_err() {
            // Roblox не відкрився, тож і стежити нема за чим.
            let mut watched = self.watched.borrow_mut();
            watched.remove(&account.user_id);
            watched.extend(previous.map(|old| (account.user_id, old)));
        }
        opened
    }

    fn is_closed_by_player(&self, account: &Account) -> bool {
        self.is_closed(account)
    }

    fn is_loading(&self, account: &Account) -> bool {
        self.assign();
        self.read_log(account);
        self.watched.borrow().get(&account.user_id).is_some_and(Watched::is_connecting)
    }

    fn is_skipped(&self, account: &Account) -> bool {
        self.watched.borrow().get(&account.user_id).is_some_and(|w| w.skipped)
    }

    async fn wait_for_room(&self, account: &Account) -> bool {
        self.choice.take();
        let answer = loop {
            // Акаунт, вікно якого вже відкрите, лише перезапускається.
            let on = self.model.settings.borrow().pause_when_full && !self.is_open(account.user_id) && !self.is_closed(account);
            let room = self.room(&clients::usage());
            if !on || room.clients.is_empty() || room.at_most() > 0 {
                break true;
            }
            if let Some(choice) = self.choice.take() {
                break choice == Choice::Launch;
            }
            let (free, each) = (gigabytes(room.free_mb()), gigabytes(room.each_mb));
            if self.paused.replace(Some((account.user_id, room))).is_none() {
                log::write(tr!("Launching is paused: about {} GB of memory is left, and an account needs {} GB.", free, each));
            }
            sleep(Duration::from_secs(1)).await;
        };
        self.paused.take();
        answer
    }
}
