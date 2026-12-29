//! Вікно програми та все, що відбувається без участі людини: оновлення, догляд, перезапуск.

use rbx_core::{lang, states, tr, trn};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_lite::FutureExt;
use rbx_core::api::{ApiError, PlayerStatus, Request, Result, Transport};
use rbx_core::squad::LaunchOptions;
use rbx_core::storage::Storage;
use rbx_core::text::{number, tenth};
use rbx_core::{discord, Account, Cancel, LaunchTarget, RobloxApi};
use rbx_ui::{AccountRow, Act, Ask, Cfg, Do, Forms, Kit, Live, Look, MacroWindow, Main, Rows, TableRow, Tile, Tone};
use slint::{ComponentHandle, Image, ModelRc, SharedString, Timer, TimerMode, VecModel};

use crate::launch::Running;
use crate::list::List;
use crate::look::Theme;
use crate::net::Net;
use crate::saver::Saver;
use crate::progress::Queue;
use crate::supervisor::{Care, Model, Supervisor};
use crate::tasks::{sleep, spawn, work, Busy};
use crate::win::clients::{self, Usage, Window};
use crate::win::signals::{Hotkey, Signals};
use crate::win::system::{self, Dpapi, MultiClientGuard};
use crate::win::{frame, input, shortcuts, web};
use crate::{ask, cfg, charts, forms, games, guard, log, macros, menu, tray};

const TICK: Duration = Duration::from_secs(3);
/// Скільки рядків журналу видно у вікні. Решта у файлі.
const LOG_LINES: usize = 150;

/// Списки, у яких можна щось вибрати.
pub struct Lists {
    pub accounts: List<i64, AccountRow>,
    /// Вікна Roblox упізнаємо за номером процесу.
    pub windows: List<u32, TableRow>,
    pub monitor: List<u32, TableRow>,
    pub presets: List<String, TableRow>,
    pub macros: List<usize, TableRow>,
    pub servers: List<String, TableRow>,
    pub places: List<i64, TableRow>,
    pub games: List<i64, Tile>,
    pub favorites: List<i64, Tile>,
    pub outfits: List<i64, Tile>,
}

pub struct App {
    pub ui: Main,
    /// Макроси окремим вікном, поверх гри.
    pub side: RefCell<Option<MacroWindow>>,
    pub model: Rc<Model>,
    pub supervisor: Supervisor,
    pub net: Net,
    pub http: Arc<dyn Transport>,
    saver: Saver,
    pub multi: RefCell<MultiClientGuard>,
    signals: RefCell<Option<Signals>>,

    /// Програма закривається: усе, що триває, має зупинитися.
    pub closing: Cancel,
    /// Запуск, який саме триває.
    pub running: RefCell<Option<Cancel>>,
    /// Хто в тому запуску вже запущений, а хто чекає.
    pub queue: RefCell<Option<Queue>>,
    /// Скільки запусків уже було.
    pub launches: Cell<u32>,

    pub states: RefCell<HashMap<i64, String>>,
    pub presence: RefCell<HashMap<i64, PlayerStatus>>,
    /// Аватари: великий і малий.
    pub faces: RefCell<HashMap<i64, [Image; 2]>>,
    pub checked: RefCell<HashSet<i64>>,
    /// Групи в тому порядку, у якому вони в списку. Порожня означає «без групи».
    pub groups: RefCell<Vec<String>>,
    pub usage: RefCell<Vec<Usage>>,
    pub cpu: RefCell<HashMap<u32, f64>>,
    cpu_before: RefCell<HashMap<u32, Duration>>,
    cpu_at: Cell<Instant>,

    pub lists: Lists,
    pub ask: ask::State,
    pub menu: menu::State,
    pub games: games::State,
    pub macros: macros::State,
    pub forms: forms::State,
    pub tray: tray::State,
    pub charts: charts::State,

    log: RefCell<VecDeque<String>>,
    own_size: Cell<bool>,
    hotkeys: Cell<bool>,
    watching: Cell<bool>,
    tapping: Cell<bool>,
    caring: Cell<bool>,
    asking: Cell<bool>,
    loading_faces: Cell<bool>,
    last_watch: Cell<Instant>,
    next_presence: Cell<Instant>,
    pub next_update_check: Cell<Instant>,
    /// Скільки вікон чекати перед розкладанням і до якого часу.
    pub expected: Cell<Option<(usize, Instant)>>,
    arrange_at: Cell<Option<Instant>>,
    ticks: Timer,
    save_soon: Timer,
}

thread_local! {
    static APP: RefCell<Weak<App>> = const { RefCell::new(Weak::new()) };
}

/// Виконує дію з програмою, якщо вона ще працює. Лише в потоці вікна.
pub fn with(action: impl FnOnce(&Rc<App>)) {
    if let Some(app) = APP.with_borrow(Weak::upgrade) {
        action(&app);
    }
}

/// Те саме з іншого потоку.
pub fn from_thread(action: impl FnOnce(&Rc<App>) + Send + 'static) {
    let _ = slint::invoke_from_event_loop(move || guard(|| with(action)));
}

/// Вмикає мову для текстів програми й самих вікон. Без цього Slint узяв би мову Windows.
fn speak(language: &str) {
    lang::set(language);
    if let Err(e) = slint::select_bundled_translation(lang::code()) {
        log::trace(&format!("Language {language}: {e}"));
    }
}

/// Відкриває вікно й працює, доки його не закриють.
pub fn start(title: &str, storage: Storage<Dpapi>, http: Arc<dyn Transport>) -> std::result::Result<(), String> {
    let settings = storage.load_settings();
    lang::set(&settings.language);
    let (accounts, broken) = storage.load_accounts().map_err(|e| tr!("Could not read the saved accounts: {}\n\nTry opening the app again.", e))?;
    let model = Rc::new(Model::default());
    model.settings.replace(settings);
    model.accounts.replace(accounts);
    let failed = |e: slint::PlatformError| tr!("Could not open the window: {}", e);
    let ui = Main::new().map_err(failed)?;
    speak(&model.settings.borrow().language);
    // Подія приходить не з потоку вікна, а список акаунтів змінюється лише в ньому.
    let api = RobloxApi::new(http.clone(), |_| from_thread(|app| app.save_accounts()));
    let app = Rc::new(App::new(ui, model, Net::new(api), http, Saver::new(storage)));
    APP.set(Rc::downgrade(&app));
    app.wire();
    app.ui.set_caption(title.into());
    let names = lang::ALL.map(|l| SharedString::from(l.name));
    app.ui.global::<Live>().set_languages(ModelRc::new(VecModel::from_iter(names)));
    app.place();
    app.show_everything();
    app.ui.show().map_err(failed)?;
    let shown = app.clone();
    // Вікно Windows з'являється лише тоді, коли програма почала обробляти події.
    spawn(async move {
        while frame::of(shown.ui.window()).is_none() {
            sleep(Duration::from_millis(5)).await;
        }
        shown.opened(broken);
    });
    let result = slint::run_event_loop_until_quit().map_err(failed);
    log::listen(None);
    result
}

impl App {
    fn new(ui: Main, model: Rc<Model>, net: Net, http: Arc<dyn Transport>, saver: Saver) -> Self {
        let now = Instant::now();
        Self {
            ui,
            side: RefCell::default(),
            supervisor: Supervisor::new(model.clone()),
            model,
            net,
            http,
            saver,
            multi: RefCell::default(),
            signals: RefCell::default(),
            closing: Cancel::new(),
            running: RefCell::default(),
            queue: RefCell::default(),
            launches: Cell::new(0),
            states: RefCell::default(),
            presence: RefCell::default(),
            faces: RefCell::default(),
            checked: RefCell::default(),
            groups: RefCell::default(),
            usage: RefCell::default(),
            cpu: RefCell::default(),
            cpu_before: RefCell::default(),
            cpu_at: Cell::new(now),
            lists: Lists {
                accounts: List::many(),
                windows: List::many(),
                monitor: List::many(),
                presets: List::single(),
                macros: List::single(),
                servers: List::single(),
                places: List::single(),
                games: List::single(),
                favorites: List::single(),
                outfits: List::single(),
            },
            ask: Default::default(),
            menu: Default::default(),
            games: Default::default(),
            macros: Default::default(),
            forms: Default::default(),
            tray: Default::default(),
            charts: Default::default(),
            log: RefCell::default(),
            own_size: Cell::new(false),
            hotkeys: Cell::new(false),
            watching: Cell::new(false),
            tapping: Cell::new(false),
            caring: Cell::new(false),
            asking: Cell::new(false),
            loading_faces: Cell::new(false),
            last_watch: Cell::new(now),
            next_presence: Cell::new(now),
            next_update_check: Cell::new(now),
            expected: Cell::new(None),
            arrange_at: Cell::new(None),
            ticks: Timer::default(),
            save_soon: Timer::default(),
        }
    }

    // ---------- Зв'язок із вікном ----------

    fn wire(self: &Rc<Self>) {
        self.wire_actions(self.ui.global::<Act>());
        self.ui.global::<Kit>().on_number(|text, before| rbx_core::text::read_number(&text).unwrap_or(before));
        self.ui.global::<Cfg>().on_edited(|| guard(|| with(|app| app.settings_edited())));
        self.ui.global::<Ask>().on_answer(|yes| guard(|| with(|app| app.answer(yes))));
        self.wire_forms(self.ui.global::<Forms>());
        let live = self.ui.global::<Live>();
        live.set_accounts(self.lists.accounts.model());
        live.set_windows(self.lists.windows.model());
        live.set_monitor(self.lists.monitor.model());
        live.set_presets(self.lists.presets.model());
        live.set_macros(self.lists.macros.model());
        live.set_servers(self.lists.servers.model());
        live.set_places(self.lists.places.model());
        live.set_games(self.lists.games.model());
        live.set_favorites(self.lists.favorites.model());
        live.set_outfits(self.lists.outfits.model());
        live.on_chart_line(|id, cpu, width, height, _| {
            let mut line = String::new();
            guard(|| with(|app| line = app.chart_line(&id, cpu, width, height)));
            line.into()
        });
        // Згортання триває, доки не закінчиться ця подія, тож сховати вікно можна лише після неї.
        shortcuts::listen(self.ui.window(), || from_thread(|app| app.minimized()));
        self.ui.window().on_close_requested(|| {
            guard(|| with(App::close_or_hide));
            slint::CloseRequestResponse::KeepWindowShown
        });
        self.supervisor.on_lost(|account| {
            with(|app| {
                app.set_state(account, states::WINDOW_CLOSED);
                app.alert(tr!("{}: the Roblox window closed.", app.model.shown(account)));
            });
        });
        log::listen(Some(Box::new(|line| with(|app| app.show_log(line)))));
    }

    /// Команди спільні для головного вікна й окремого вікна макросів.
    pub fn wire_actions(&self, act: Act) {
        act.on_run(|what| guard(|| with(|app| app.act(what))));
        act.on_press(|rows, row, control, shift| guard(|| with(|app| app.press(rows, row, control, shift))));
        act.on_open(|rows, row| guard(|| with(|app| app.open_row(rows, row))));
        act.on_step(|rows, step| {
            let mut show = -1;
            guard(|| with(|app| show = app.step(rows, step)));
            show
        });
        act.on_check(|row| guard(|| with(|app| app.check_row(row))));
        act.on_check_chosen(|| guard(|| with(|app| app.check_selected())));
        act.on_menu(|_| guard(|| with(|app| app.account_menu())));
        act.on_menu_chosen(|item| guard(|| with(|app| app.choose_in_menu(item, false))));
        act.on_submenu(|item| guard(|| with(|app| app.open_submenu(item))));
        act.on_submenu_chosen(|item| guard(|| with(|app| app.choose_in_menu(item, true))));
        act.on_menu_step(|from, step, side| {
            let mut next = -1;
            guard(|| with(|app| next = app.step_in_menu(from, step, side)));
            next
        });
        act.on_menu_top(|item| {
            let mut top = 0.0;
            guard(|| with(|app| top = app.menu_top(item)));
            top
        });
        act.on_point_at_chart(|part| guard(|| with(|app| app.point_at_chart(part))));
        act.on_page_changed(|| guard(|| with(|app| app.show_page())));
    }

    fn press(self: &Rc<Self>, rows: Rows, row: i32, control: bool, shift: bool) {
        let l = &self.lists;
        match rows {
            Rows::Accounts => {
                l.accounts.press(row, control, shift);
                self.show_buttons();
            }
            Rows::Windows => l.windows.press(row, control, shift),
            Rows::Monitor => l.monitor.press(row, control, shift),
            Rows::Presets => l.presets.press(row, control, shift),
            Rows::Macros => l.macros.press(row, control, shift),
            Rows::Servers => l.servers.press(row, control, shift),
            Rows::Places => l.places.press(row, control, shift),
            Rows::Games => l.games.press(row, control, shift),
            Rows::Favorites => l.favorites.press(row, control, shift),
            Rows::Outfits => l.outfits.press(row, control, shift),
        }
    }

    fn step(self: &Rc<Self>, rows: Rows, step: i32) -> i32 {
        let l = &self.lists;
        match rows {
            Rows::Accounts => {
                let row = l.accounts.step(step);
                self.show_buttons();
                row
            }
            Rows::Windows => l.windows.step(step),
            Rows::Monitor => l.monitor.step(step),
            Rows::Presets => l.presets.step(step),
            Rows::Macros => l.macros.step(step),
            Rows::Servers => l.servers.step(step),
            Rows::Places => l.places.step(step),
            Rows::Games => l.games.step(step),
            Rows::Favorites => l.favorites.step(step),
            Rows::Outfits => l.outfits.step(step),
        }
    }

    /// Подвійний клік по рядку.
    fn open_row(self: &Rc<Self>, rows: Rows, row: i32) {
        self.press(rows, row, false, false);
        match rows {
            Rows::Accounts => self.edit_accounts(self.selected()),
            Rows::Windows => self.act(Do::WindowShow),
            Rows::Monitor => self.act(Do::MonitorShow),
            Rows::Presets => self.act(Do::PresetRun),
            Rows::Macros => self.act(Do::Play),
            Rows::Servers => self.act(Do::ServerPick),
            Rows::Places => self.act(Do::PlacePick),
            Rows::Games => self.act(Do::GamePick),
            Rows::Favorites => self.act(Do::FavoritePick),
            Rows::Outfits => self.act(Do::OutfitWear),
        }
    }

    /// Виконує дію, не зупиняючи вікна. Помилку показує людині.
    pub fn run<F>(self: &Rc<Self>, action: impl FnOnce(Rc<Self>) -> F)
    where
        F: Future<Output = Result<()>> + 'static,
    {
        let app = self.clone();
        let action = action(self.clone());
        spawn(async move {
            let text = match AssertUnwindSafe(action).catch_unwind().await {
                Ok(Ok(()) | Err(ApiError::Cancelled)) => return,
                Ok(Err(e)) => e.to_string(),
                // Де саме сталася помилка, уже записано в журнал.
                Err(panic) => {
                    let text = panic.downcast_ref::<String>().cloned().or_else(|| panic.downcast_ref::<&str>().map(|s| (*s).to_owned()));
                    tr!("Unexpected error: {}", text.unwrap_or_default())
                }
            };
            if !app.closing.is_cancelled() {
                log::write(&text);
                app.tell(text).await;
            }
        });
    }

    // ---------- Поява й закриття ----------

    /// Ставить вікно посередині екрана. Завелике зменшує, щоб воно не вилазило за край.
    fn place(&self) {
        let scale = frame::system_scale();
        let border = frame::border(scale);
        let area = system::screen_at(Default::default()).work;
        let width = ((1240.0 * scale) as i32).min(area.width - border.width);
        let height = ((800.0 * scale) as i32).min(area.height - border.height);
        let window = self.ui.window();
        window.set_size(slint::PhysicalSize::new(width.max(200) as u32, height.max(200) as u32));
        window.set_position(slint::PhysicalPosition::new(
            area.x + (area.width - width - border.width).max(0) / 2,
            area.y + (area.height - height - border.height).max(0) / 2,
        ));
    }

    /// Вікно програми. Нуль, поки його немає.
    pub fn handle(&self) -> Window {
        frame::of(self.ui.window()).unwrap_or_default()
    }

    fn opened(self: &Rc<Self>, broken: Option<PathBuf>) {
        frame::set_icon(self.handle());
        self.show_theme();
        log::write(tr!("App started."));
        web::clean_leftovers();
        if let Some(file) = broken {
            let text = tr!("Could not read the saved accounts. The file was kept here:\n{}", file.display());
            self.run(|app| async move {
                app.tell(text).await;
                Ok(())
            });
        }
        let signals = Signals::new(Box::new(|key| with(|app| app.hotkey(key))), Box::new(|window| with(|app| app.supervisor.dragged(window))));
        self.signals.replace(Some(signals));
        self.set_hotkeys();
        self.set_tray();
        if self.model.settings.borrow().multi_client {
            self.multi.borrow_mut().try_hold();
        }
        self.tick();
        self.ticks.start(TimerMode::Repeated, TICK, || guard(|| with(|app| app.tick())));
        self.load_faces();
        self.run(|app| async move { app.start_up().await });
    }

    async fn start_up(self: &Rc<Self>) -> Result<()> {
        let accounts = self.model.accounts.borrow().clone();
        if self.model.settings.borrow().check_on_start && !accounts.is_empty() {
            self.check_sessions(accounts).await;
        }
        let preset = {
            let s = self.model.settings.borrow();
            s.presets.iter().find(|p| !s.startup_preset.is_empty() && p.name == s.startup_preset).cloned()
        };
        if let Some(preset) = preset.filter(|_| !self.is_running()) {
            self.run_preset(preset);
        }
        Ok(())
    }

    pub fn close(self: &Rc<Self>) {
        if self.closing.is_cancelled() {
            return;
        }
        // Поле, у якому ще друкували, має віддати свій текст.
        self.ui.invoke_drop_focus();
        let app = self.clone();
        spawn(async move {
            sleep(Duration::from_millis(40)).await;
            // Навіть якщо щось піде не так, програма має закритися.
            guard(|| app.finish());
            let _ = slint::quit_event_loop();
        });
    }

    fn finish(&self) {
        self.closing.cancel();
        if let Some(running) = self.running.borrow().as_ref() {
            running.cancel();
        }
        self.ticks.stop();
        self.save_soon.stop();
        self.save_settings();
        self.save_accounts();
        self.macros.stop();
        self.supervisor.stop_throttling();
        self.signals.take();
        self.remove_tray();
        web::close_all();
        self.saver.finish();
    }

    // ---------- Збереження ----------

    pub fn save_accounts(&self) {
        self.saver.accounts(&self.model.accounts.borrow());
    }

    pub fn save_settings(&self) {
        self.model.unsaved.set(false);
        self.saver.settings(&self.model.settings.borrow());
    }

    /// Поки людина крутить число, писати файл на кожен крок немає сенсу.
    fn save_settings_soon(&self) {
        self.model.unsaved.set(true);
        self.save_soon.start(TimerMode::SingleShot, Duration::from_millis(500), || guard(|| with(|app| app.save_settings())));
    }

    // ---------- Налаштування ----------

    /// Показує все, що залежить від налаштувань.
    pub fn show_everything(self: &Rc<Self>) {
        self.own_size.set(false);
        self.show_settings();
        self.show_theme();
        self.show_accounts();
        self.show_presets();
        self.show_macros();
        self.show_buttons();
        self.show_header();
        self.show_page();
    }

    pub fn show_settings(&self) {
        let settings = self.model.settings.borrow();
        cfg::show(&self.ui.global::<Cfg>(), &settings, self.own_size.get());
        let live = self.ui.global::<Live>();
        live.set_has_size(settings.layout.has_size());
        live.set_compact(settings.compact_list);
        let feather = settings.feather.is_some();
        drop(settings);
        live.set_feather(feather);
        self.show_main_account();
        self.show_graphics();
    }

    fn settings_edited(self: &Rc<Self>) {
        let before = self.model.settings.borrow().clone();
        let mut now = before.clone();
        self.own_size.set(cfg::read(&self.ui.global::<Cfg>(), &mut now, self.own_size.get()));
        now.normalize();
        self.model.settings.replace(now.clone());
        self.show_settings();
        self.save_settings_soon();
        if now.multi_client != before.multi_client {
            let mut multi = self.multi.borrow_mut();
            if now.multi_client {
                multi.try_hold();
            } else {
                multi.release();
            }
            drop(multi);
            self.show_header();
        }
        if now.hide_usernames != before.hide_usernames {
            self.show_accounts();
            self.show_buttons();
            self.show_presets();
            self.load_faces();
        }
        if now.hotkeys != before.hotkeys {
            self.set_hotkeys();
        }
        if now.tray != before.tray {
            self.set_tray();
        }
        if now.language != before.language {
            speak(&now.language);
            self.name_forms();
            self.redraw_charts();
            self.ui.global::<Live>().set_update(Default::default());
            self.show_everything();
        }
        if now.update_from != before.update_from {
            self.ui.global::<Live>().set_update(Default::default());
        }
        if now.window_opacity != before.window_opacity {
            self.show_theme();
        }
        if now.layout != before.layout {
            self.show_page();
        }
    }

    /// Кольори обох вікон і прозорість головного.
    pub fn show_theme(&self) {
        let (theme, opacity) = {
            let s = self.model.settings.borrow();
            let (themes, at) = Theme::choice(&s);
            let live = self.ui.global::<Live>();
            live.set_themes(ModelRc::new(VecModel::from_iter(themes.iter().map(|(title, t)| t.swatch(title)))));
            live.set_theme(at as i32);
            (themes[at].1, s.window_opacity)
        };
        self.show_colors(&theme);
        if self.handle() != 0 {
            frame::set_opacity(self.handle(), opacity);
        }
    }

    pub fn show_colors(&self, theme: &Theme) {
        theme.show(&self.ui.global::<Look>());
        let (back, text) = theme.caption();
        let mut windows = vec![self.handle()];
        if let Some(side) = self.side.borrow().as_ref() {
            theme.show(&side.global::<Look>());
            windows.extend(frame::of(side.window()));
        }
        for window in windows.into_iter().filter(|w| *w != 0) {
            frame::set_caption(window, !theme.is_light(), back, text);
        }
    }

    // ---------- Догляд за запущеними ----------

    pub fn tick(self: &Rc<Self>) {
        self.measure();
        // Нові вікна шукаємо останніми: щойно переставлене вікно ще може показувати старе місце.
        self.supervisor.keep_sizes();
        if self.supervisor.remember_windows() {
            self.save_accounts();
        }
        self.supervisor.assign();
        self.run(|app| async move {
            app.supervisor.close_late().await;
            Ok(())
        });
        self.supervisor.throttle(&self.usage.borrow());
        self.supervisor.learn_memory(&self.usage.borrow());
        self.note_load();
        self.arrange_when_ready();
        self.show_header();
        self.show_accounts();
        self.show_page();
        if self.model.unsaved.get() && !self.save_soon.running() {
            self.save_settings();
        }

        let now = Instant::now();
        let (status, watch, anti_afk, relaunch, opacity) = {
            let s = self.model.settings.borrow();
            let seconds = |n: i32| Duration::from_secs(n.max(1) as u64);
            (seconds(s.status_seconds), seconds(s.watch_seconds), s.anti_afk, s.auto_relaunch, s.window_opacity)
        };
        frame::set_opacity(self.handle(), opacity);
        self.run(|app| async move {
            app.care().await;
            Ok(())
        });
        // Якщо проміжок зменшили, чекати старого не треба.
        let next = self.next_presence.get();
        if (now >= next || next > now + status) && !self.model.accounts.borrow().is_empty() {
            self.run(|app| async move { app.ask_presence().await });
        }
        self.check_updates_daily();
        if anti_afk && !self.macros.is_busy() {
            self.run(|app| async move { app.anti_afk(false).await });
        }
        if relaunch && !self.is_running() && now - self.last_watch.get() >= watch {
            self.run(|app| async move { app.watch().await });
        }
    }

    /// Скільки процесора й пам'яті займає кожен клієнт.
    pub fn measure(&self) {
        let usage = clients::usage();
        let now = Instant::now();
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        let span = (now - self.cpu_at.replace(now)).as_secs_f64() * cores as f64;
        let before = self.cpu_before.replace(usage.iter().map(|u| (u.pid, u.cpu)).collect());
        let load = |u: &Usage| match before.get(&u.pid) {
            Some(old) if span > 0.0 => (u.cpu.saturating_sub(*old).as_secs_f64() / span * 100.0).clamp(0.0, 100.0),
            _ => 0.0,
        };
        self.cpu.replace(usage.iter().map(|u| (u.pid, load(u))).collect());
        self.usage.replace(usage);
    }

    /// Вікно акаунта, якщо воно відкрите.
    pub fn window_of(&self, id: i64) -> Option<Window> {
        let pid = self.supervisor.pid_of(id);
        self.usage.borrow().iter().find(|u| pid != 0 && u.pid == pid && u.has_window()).map(|u| u.window)
    }

    pub fn show_header(&self) {
        let usage = self.usage.borrow();
        let accounts = self.model.accounts.borrow();
        let open = accounts.iter().filter(|a| self.supervisor.is_open(a.user_id)).count();
        let windows = usage.iter().filter(|u| u.has_window()).count();
        let (cpu, memory) = (self.cpu.borrow().values().sum::<f64>(), usage.iter().map(|u| u.memory_mb).sum::<i64>());
        let count = usage.len().max(1);
        let live = self.ui.global::<Live>();
        live.set_running(tr!("Running {} of {}  (windows: {})", open, accounts.len(), windows).into());
        live.set_cpu(tr!("CPU: {}%  (average {}%)", tenth(cpu), tenth(cpu / count as f64)).into());
        live.set_memory(tr!("Memory: {} MB  (average {} MB)", number(memory), number(memory / count as i64)).into());
        let (text, tone) = if !self.model.settings.borrow().multi_client {
            (tr!("off"), Tone::Muted)
        } else if self.multi.borrow().is_held() {
            (tr!("ready"), Tone::Good)
        } else {
            (tr!("click to fix"), Tone::Warn)
        };
        live.set_multi(tr!("●  Several clients: {}", text).into());
        live.set_multi_tone(tone);
        self.show_tray_tip();
    }

    async fn care(self: &Rc<Self>) {
        let Some(_busy) = Busy::take(&self.caring) else { return };
        let usage = self.usage.borrow().clone();
        for event in self.supervisor.care(&usage).await {
            let (text, closed) = match event {
                Care::Trimmed(mb) => (tr!("Memory freed: Roblox was using {} MB.", number(mb)), false),
                Care::ClosedHung(name) => (tr!("Closed a frozen client: {}.", name), true),
                Care::ClosedHeavy(name, mb) => (tr!("Closed {}: it was using {} MB.", name, number(mb)), true),
            };
            log::write(&text);
            if closed {
                self.alert(text);
            }
        }
    }

    pub async fn anti_afk(self: &Rc<Self>, now: bool) -> Result<()> {
        let Some(_busy) = Busy::take(&self.tapping) else { return Ok(()) };
        match self.supervisor.anti_afk(now).await {
            Some((sent, total)) if sent == total => log::write(trn!("Anti-AFK worked in {} window.", "Anti-AFK worked in {} windows.", sent)),
            Some((sent, total)) => log::write(tr!("Anti-AFK worked in only {} of {} windows.", sent, total)),
            None if now => log::write(tr!("Anti-AFK: no Roblox windows are open.")),
            None => {}
        }
        Ok(())
    }

    /// Повертає в гру акаунти, які вилетіли.
    async fn watch(self: &Rc<Self>) -> Result<()> {
        let Some(_busy) = Busy::take(&self.watching) else { return Ok(()) };
        self.last_watch.set(Instant::now());
        let net = self.net.with_cancel(&self.closing);
        let launch = async |account: Account, target: LaunchTarget| self.launch_again(account, target).await;
        let report = |account: &Account, text: &str| {
            if self.set_state(account, text) && text != states::IN_GAME && text != states::LEFT_TO_MENU {
                self.alert(format!("{}: {text}.", self.model.shown(account)));
            }
        };
        let result = self.supervisor.relaunch(&net, launch, report, &self.closing).await;
        self.last_watch.set(Instant::now());
        result
    }

    async fn launch_again(self: &Rc<Self>, account: Account, target: LaunchTarget) -> Result<()> {
        if self.is_running() || !self.model.settings.borrow().auto_relaunch {
            return Ok(());
        }
        let running = Running::new(self, 1);
        let (accounts, delay) = ([account], self.launch_delay());
        // Акаунт, який вилетів, повертаємо одразу: місце в пам'яті він щойно звільнив.
        let options = LaunchOptions { delay, same_server: false, wait_for_room: false };
        self.launch_squad(&accounts, target, options, &Cell::new(0), &running.cancel).await?;
        self.wait_loaded(&accounts, &running.cancel).await?;
        Ok(running.cancel.wrap(sleep(delay)).await?)
    }

    async fn ask_presence(self: &Rc<Self>) -> Result<()> {
        let Some(_busy) = Busy::take(&self.asking) else { return Ok(()) };
        let status = Duration::from_secs(self.model.settings.borrow().status_seconds.max(1) as u64);
        self.next_presence.set(Instant::now() + status);
        let accounts = self.model.accounts.borrow().clone();
        let ids: Vec<i64> = accounts.iter().map(|a| a.user_id).collect();
        // У першого акаунта може бути стара сесія: тоді питаємо від імені іншого.
        for asker in accounts.into_iter().take(3) {
            let ids = ids.clone();
            let answer = self.net.with_cancel(&self.closing).ask(move |api| {
                let mut all = HashMap::new();
                for part in ids.chunks(50) {
                    all.extend(api.statuses(&asker, part)?);
                }
                Ok::<_, ApiError>(all)
            });
            if let Ok(statuses) = answer.await {
                self.supervisor.seen_in_game(statuses.iter().filter(|(_, s)| s.kind == rbx_core::api::PlayerStatus::IN_GAME).map(|(id, _)| *id));
                self.presence.borrow_mut().extend(statuses);
                self.show_accounts();
                break;
            }
        }
        self.next_presence.set(self.next_presence.get().max(Instant::now() + status));
        Ok(())
    }

    /// Стан акаунтів оновиться за вказаний час, а не коли дійде черга.
    pub fn ask_presence_in(&self, time: Duration) {
        self.next_presence.set(Instant::now() + time);
    }

    // ---------- Повідомлення ----------

    fn show_log(&self, line: &str) {
        let mut lines = self.log.borrow_mut();
        lines.push_back(line.to_owned());
        if lines.len() > LOG_LINES {
            lines.pop_front();
        }
        self.ui.global::<Live>().set_log(Vec::from_iter(lines.iter().map(String::as_str)).join("\n").into());
    }

    /// Пише в канал Discord, якщо людина цього хотіла.
    pub fn alert(self: &Rc<Self>, text: String) {
        self.tell_in_tray(text.as_str());
        let url = {
            let s = self.model.settings.borrow();
            if !s.alerts || !discord::is_valid(&s.alert_url) {
                return;
            }
            s.alert_url.clone()
        };
        self.run(|app| async move {
            if !app.send_alert(url, text).await {
                log::write(tr!("Could not send the Discord alert."));
            }
            Ok(())
        });
    }

    pub async fn send_alert(&self, url: String, text: String) -> bool {
        let http = self.http.clone();
        let request = Request { method: "POST", url, headers: vec![("Content-Type", "application/json".into())], body: Some(discord::body(&text)) };
        work(move || http.send(&request).is_ok_and(|r| r.is_success())).await
    }

    // ---------- Гарячі клавіші та вікна Roblox ----------

    fn set_hotkeys(&self) {
        let on = self.model.settings.borrow().hotkeys;
        if self.hotkeys.replace(on) == on {
            return;
        }
        if let Some(signals) = self.signals.borrow().as_ref() {
            for key in signals.set_hotkeys(on) {
                log::write(tr!("The hotkey {} is already taken by another app.", key));
            }
        }
    }

    fn hotkey(self: &Rc<Self>, key: Hotkey) {
        match key {
            Hotkey::Arrange => self.act(Do::Arrange),
            Hotkey::Previous => self.focus_next(-1),
            Hotkey::Next => self.focus_next(1),
            Hotkey::Record => self.act(Do::Record),
            Hotkey::Play => self.act(Do::Play),
        }
    }

    fn focus_next(&self, step: isize) {
        let windows = self.supervisor.windows();
        let active = input::active();
        let next = match windows.iter().position(|(c, _)| c.window == active) {
            Some(at) => (at as isize + step).rem_euclid(windows.len() as isize) as usize,
            None => 0,
        };
        if let Some((client, _)) = windows.get(next) {
            clients::show(client.window);
        }
    }

    fn arrange_when_ready(self: &Rc<Self>) {
        let now = Instant::now();
        if let Some((count, until)) = self.expected.get() {
            if self.usage.borrow().iter().filter(|u| u.has_window()).count() >= count || now > until {
                self.expected.set(None);
                self.arrange_at.set(Some(now + Duration::from_secs(self.model.settings.borrow().arrange_delay_seconds.max(0) as u64)));
            }
        }
        if self.arrange_at.get().is_some_and(|at| now >= at) {
            self.arrange_at.set(None);
            self.act(Do::Arrange);
        }
    }

    pub async fn arrange(&self) {
        match self.supervisor.arrange().await {
            0 => log::write(tr!("No Roblox windows are open.")),
            n => log::write(tr!("Windows arranged: {}.", n)),
        }
        self.show_page();
    }

    /// Завантажує аватари, яких ще немає.
    pub fn load_faces(self: &Rc<Self>) {
        if self.model.settings.borrow().hide_usernames {
            return;
        }
        self.run(|app| async move {
            let Some(_busy) = Busy::take(&app.loading_faces) else { return Ok(()) };
            app.fetch_faces().await;
            Ok(())
        });
    }
}
