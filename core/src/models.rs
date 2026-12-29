use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use chrono::{DateTime, FixedOffset, Local};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

use crate::feather::Feather;
use crate::graphics::GraphicsOptions;
use crate::layout::LayoutOptions;
use crate::macros::Macro;

/// `null` у файлі означає «звичайне значення», а не помилку.
pub(crate) fn or_default<'de, D: Deserializer<'de>, T: Deserialize<'de> + Default>(d: D) -> Result<T, D::Error> {
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

/// Перелік, який у файлі записано числом, як у версії на C#. Невідоме число стає першим варіантом.
#[macro_export]
macro_rules! int_enum {
    ($(#[$meta:meta])* $name:ident { $first:ident $(, $other:ident)* $(,)? }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        pub enum $name { #[default] $first $(, $other)* }
        impl $name {
            pub const ALL: &'static [$name] = &[$name::$first $(, $name::$other)*];
            pub fn from_index(i: i64) -> Option<Self> { Self::ALL.get(usize::try_from(i).ok()?).copied() }
            pub fn index(self) -> usize { self as usize }
        }
        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> { s.serialize_u8(*self as u8) }
        }
        impl<'de> serde::Deserialize<'de> for $name {
            fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                Ok(Self::from_index(<i64 as serde::Deserialize>::deserialize(d)?).unwrap_or_default())
            }
        }
    };
}

/// Сесія входу. Дає повний доступ до акаунта: не показувати й не записувати відкрито.
/// Копії акаунта мають спільну сесію, тож оновлену Roblox сесію бачать усі.
#[derive(Clone, Default)]
pub struct Session(Arc<Mutex<String>>);

impl Session {
    pub fn new(value: impl Into<String>) -> Self {
        Self(Arc::new(Mutex::new(value.into())))
    }
    pub fn get(&self) -> String {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
    pub fn set(&self, value: impl Into<String>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = value.into();
    }
}

impl fmt::Debug for Session {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("***")
    }
}
impl Serialize for Session {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.get())
    }
}
impl<'de> Deserialize<'de> for Session {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        or_default::<D, String>(d).map(Self::new)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Account {
    pub user_id: i64,
    #[serde(deserialize_with = "or_default")]
    pub username: String,
    #[serde(deserialize_with = "or_default")]
    pub alias: String,
    #[serde(deserialize_with = "or_default")]
    pub description: String,
    #[serde(deserialize_with = "or_default")]
    pub group: String,
    pub cookie: Session,
    pub tracker_id: String,
    pub last_used: Option<DateTime<FixedOffset>>,
    /// Гра, закріплена за акаунтом: має перевагу над полями головного вікна.
    #[serde(deserialize_with = "or_default")]
    pub pinned_place: String,
    #[serde(deserialize_with = "or_default")]
    pub pinned_job: String,
    pub window: Option<WindowPlace>,
    /// Місце вікна, коли розмір вікон задає програма. Окремо, щоб із розміром «як у Roblox» вікна стали там, де були раніше.
    pub sized_window: Option<WindowPlace>,
    /// Не перезапускати цей акаунт, навіть якщо автоперезапуск увімкнено.
    pub no_relaunch: bool,
    /// Вікно не бере участі в сітці.
    pub out_of_grid: bool,
    /// Вікно завжди стає на збережене місце, а не в сітку.
    pub pin_window: bool,
}

impl Default for Account {
    fn default() -> Self {
        Self {
            user_id: 0,
            username: String::new(),
            alias: String::new(),
            description: String::new(),
            group: String::new(),
            cookie: Session::default(),
            tracker_id: format!("{}{}", fastrand::u32(100_000..175_000), fastrand::u32(100_000..900_000)),
            last_used: None,
            pinned_place: String::new(),
            pinned_job: String::new(),
            window: None,
            sized_window: None,
            no_relaunch: false,
            out_of_grid: false,
            pin_window: false,
        }
    }
}

impl Account {
    pub fn display_name(&self) -> &str {
        if self.alias.is_empty() { &self.username } else { &self.alias }
    }

    /// `sized`: розмір вікон задає програма. Повертає true, якщо місце змінилося.
    pub fn remember(&mut self, place: WindowPlace, sized: bool) -> bool {
        let slot = if sized && !self.pin_window { &mut self.sized_window } else { &mut self.window };
        slot.replace(place) != Some(place)
    }
}

/// Місце вікна разом із рамкою.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct WindowPlace {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl WindowPlace {
    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self { x, y, width, height }
    }

    /// Зсуває вікно, щоб воно не вилазило за край екрана. Завелике стає в лівий верхній кут, щоб було видно заголовок.
    pub fn inside(self, area: WindowPlace) -> Self {
        Self {
            x: area.x.max(self.x.min(area.x + area.width - self.width)),
            y: area.y.max(self.y.min(area.y + area.height - self.height)),
            ..self
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct SavedGame {
    pub place_id: i64,
    #[serde(deserialize_with = "or_default")]
    pub name: String,
}

impl fmt::Display for SavedGame {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        if self.name.is_empty() { write!(f, "{}", self.place_id) } else { write!(f, "{} ({})", self.name, self.place_id) }
    }
}

int_enum!(ServerChoice { Roblox, Smallest, Random });
int_enum!(AfkAction { Space, MouseNudge });
int_enum!(
    /// Значок біля годинника: чи є він і коли програма ховається в нього.
    TrayMode { Off, Icon, Minimize, Close }
);

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct LaunchPoint {
    pub place_id: i64,
    #[serde(deserialize_with = "or_default")]
    pub job_id: String,
}

/// Збережений набір: хто, куди і з якими налаштуваннями заходить.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Preset {
    #[serde(deserialize_with = "or_default")]
    pub name: String,
    pub saved: Option<DateTime<FixedOffset>>,
    #[serde(deserialize_with = "or_default")]
    pub accounts: Vec<i64>,
    #[serde(deserialize_with = "or_default")]
    pub place: String,
    #[serde(deserialize_with = "or_default")]
    pub job: String,
    #[serde(deserialize_with = "or_default")]
    pub windows: BTreeMap<i64, WindowPlace>,
    pub mode: i32,
    #[serde(deserialize_with = "or_default")]
    pub private_link: String,
    #[serde(deserialize_with = "or_default")]
    pub follow: String,
    /// Сервер, на якому був кожен акаунт.
    #[serde(deserialize_with = "or_default")]
    pub servers: BTreeMap<i64, LaunchPoint>,
    pub same_server: bool,
    pub anti_afk: bool,
    pub auto_relaunch: bool,
    pub server: ServerChoice,
    pub fps_cap: i32,
    pub volume: i32,
    #[serde(deserialize_with = "or_default")]
    pub layout: LayoutOptions,
    #[serde(deserialize_with = "or_default")]
    pub graphics: GraphicsOptions,
    pub max_alts: bool,
}

impl Default for Preset {
    fn default() -> Self {
        Self {
            name: String::new(),
            saved: None,
            accounts: vec![],
            place: String::new(),
            job: String::new(),
            windows: BTreeMap::new(),
            mode: 0,
            private_link: String::new(),
            follow: String::new(),
            servers: BTreeMap::new(),
            same_server: false,
            anti_afk: false,
            auto_relaunch: false,
            server: ServerChoice::default(),
            fps_cap: 0,
            volume: -1,
            layout: LayoutOptions::default(),
            graphics: GraphicsOptions::default(),
            max_alts: false,
        }
    }
}

impl Preset {
    pub fn from(name: &str, accounts: Vec<i64>, place: &str, job: &str, s: &AppSettings) -> Self {
        Self {
            name: name.into(),
            saved: Some(now()),
            accounts,
            place: place.into(),
            job: job.into(),
            same_server: s.same_server,
            anti_afk: s.anti_afk,
            auto_relaunch: s.auto_relaunch,
            server: s.server,
            fps_cap: s.fps_cap,
            volume: s.volume,
            layout: s.layout,
            graphics: s.graphics,
            max_alts: s.max_alts,
            ..Self::default()
        }
    }

    pub fn apply_to(&self, s: &mut AppSettings) {
        s.same_server = self.same_server;
        s.anti_afk = self.anti_afk;
        s.auto_relaunch = self.auto_relaunch;
        s.server = self.server;
        s.fps_cap = self.fps_cap;
        s.volume = self.volume;
        s.layout = self.layout.normalized();
        s.graphics = self.graphics;
        s.max_alts = self.max_alts;
    }
}

/// Поточний час, у файлі з точністю до мікросекунди.
pub fn now() -> DateTime<FixedOffset> {
    let now = Local::now().fixed_offset();
    DateTime::from_timestamp_micros(now.timestamp_micros()).map_or(now, |t| t.with_timezone(now.offset()))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct AppSettings {
    pub launch_delay_seconds: i32,
    pub multi_client: bool,
    pub same_server: bool,
    pub hide_usernames: bool,
    pub anti_afk: bool,
    pub anti_afk_minutes: i32,
    pub auto_relaunch: bool,
    pub remember_windows: bool,
    /// 0 означає «не змінювати налаштування Roblox».
    pub fps_cap: i32,
    /// Межа для всіх, крім головного акаунта. 0 означає «така сама».
    pub background_fps: i32,
    /// Акаунт, яким людина грає сама. 0, якщо не вибрано.
    pub main_account: i64,
    /// Яку межу FPS мав Roblox до того, як програма почала її змінювати.
    #[serde(deserialize_with = "or_default")]
    pub roblox_fps: String,
    /// Легкий режим для слабких комп'ютерів, якщо його ввімкнено.
    pub feather: Option<Feather>,
    /// Не запускати наступний акаунт, доки для нього немає пам'яті.
    pub pause_when_full: bool,
    /// Скільки пам'яті бере один клієнт на цьому комп'ютері; 0, поки не виміряли.
    pub client_mb: i32,
    #[serde(deserialize_with = "or_default")]
    pub graphics: GraphicsOptions,
    /// Програма вже записувала графіку, тож має право її прибрати.
    pub graphics_written: bool,
    /// Гучність у відсотках; -1 означає «не змінювати».
    pub volume: i32,
    /// Запускати Roblox у режимі економії Windows.
    pub economy: bool,
    /// Вікно, у якому граєш, працює на повну, решта сповільнюються.
    pub max_alts: bool,
    pub slow_background: bool,
    pub trim_background: bool,
    pub minimize_background: bool,
    /// Звільняти пам'ять, коли зайнято більше відсотків; 0 вимикає.
    pub clean_at_percent: i32,
    pub afk_action: AfkAction,
    pub watch_seconds: i32,
    pub give_up_after: i32,
    /// Перезапускати й тоді, коли вікно лишилося, але акаунт уже не в грі.
    pub relaunch_when_left: bool,
    /// Гравець сам вийшов у меню Roblox: вікно не чіпаємо.
    pub keep_menu: bool,
    pub use_own_game: bool,
    pub status_seconds: i32,
    pub check_on_start: bool,
    pub hotkeys: bool,
    /// Запускати через Voidstrap, Bloxstrap тощо, а не клієнт напряму.
    pub use_launcher: bool,
    pub compact_list: bool,
    /// Скільки чекати після появи останнього вікна, перш ніж розкладати.
    pub arrange_delay_seconds: i32,
    pub hide_while_macro: bool,
    pub tray: TrayMode,
    /// Людині вже показали, куди ховається програма.
    pub tray_told: bool,
    /// Де на GitHub лежать нові версії. Порожньо, якщо не перевіряти.
    #[serde(deserialize_with = "or_default")]
    pub update_from: String,
    pub alerts: bool,
    #[serde(deserialize_with = "or_default")]
    pub alert_url: String,
    #[serde(deserialize_with = "or_default")]
    pub startup_preset: String,
    pub rejoin_servers: bool,
    pub launch_mode: i32,
    #[serde(deserialize_with = "or_default")]
    pub last_private: String,
    #[serde(deserialize_with = "or_default")]
    pub last_follow: String,
    pub macro_speed: f64,
    pub macro_pause_ms: i32,
    pub macro_mouse: bool,
    pub trim_every_minutes: i32,
    /// Перезапустити клієнт, який зайняв більше мегабайтів; 0 вимикає.
    pub max_memory_mb: i32,
    pub close_hung: bool,
    pub max_clients: i32,
    pub server: ServerChoice,
    #[serde(deserialize_with = "or_default")]
    pub layout: LayoutOptions,
    pub arrange_after_launch: bool,
    /// Яке вікно Roblox відкривав до того, як програма почала задавати розмір.
    #[serde(deserialize_with = "or_default")]
    pub roblox_window: BTreeMap<String, String>,
    #[serde(deserialize_with = "or_default")]
    pub presets: Vec<Preset>,
    #[serde(deserialize_with = "or_default")]
    pub macros: Vec<Macro>,
    #[serde(deserialize_with = "or_default")]
    pub last_place: String,
    #[serde(deserialize_with = "or_default")]
    pub last_job: String,
    #[serde(deserialize_with = "or_default")]
    pub recent: Vec<SavedGame>,
    #[serde(deserialize_with = "or_default")]
    pub favorites: Vec<SavedGame>,
    pub back_color: String,
    pub field_color: String,
    pub button_color: String,
    pub text_color: String,
    pub accent_color: String,
    /// Власні кольори людини: п'ять кольорів через пробіл і, можливо, слово plain.
    #[serde(deserialize_with = "or_default")]
    pub own_theme: String,
    /// Непрозорість вікна у відсотках.
    pub window_opacity: i32,
    /// Для якого вигляду програми збережено кольори.
    pub look: i32,
    /// Код мови, якою говорить програма. Мову Windows не вгадуємо: спершу завжди англійська.
    #[serde(deserialize_with = "or_default")]
    pub language: String,
    /// Поля, яких ця версія не знає: зберігаємо, щоб не загубити налаштування іншої версії.
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            launch_delay_seconds: 8,
            multi_client: true,
            same_server: true,
            hide_usernames: false,
            anti_afk: false,
            anti_afk_minutes: 15,
            auto_relaunch: false,
            remember_windows: true,
            fps_cap: 0,
            background_fps: 0,
            main_account: 0,
            roblox_fps: String::new(),
            feather: None,
            pause_when_full: true,
            client_mb: 0,
            graphics: GraphicsOptions::default(),
            graphics_written: false,
            volume: -1,
            economy: true,
            max_alts: false,
            slow_background: true,
            trim_background: true,
            minimize_background: false,
            clean_at_percent: 0,
            afk_action: AfkAction::default(),
            watch_seconds: 45,
            give_up_after: 3,
            relaunch_when_left: true,
            keep_menu: true,
            use_own_game: true,
            status_seconds: 60,
            check_on_start: true,
            hotkeys: true,
            use_launcher: false,
            compact_list: false,
            arrange_delay_seconds: 3,
            hide_while_macro: false,
            tray: TrayMode::Minimize,
            tray_told: false,
            // У програмі, зібраній на GitHub, це сховище, з якого її зібрано.
            update_from: option_env!("GITHUB_REPOSITORY").map_or(String::new(), |name| format!("https://github.com/{name}")),
            alerts: false,
            alert_url: String::new(),
            startup_preset: String::new(),
            rejoin_servers: false,
            launch_mode: 0,
            last_private: String::new(),
            last_follow: String::new(),
            macro_speed: 1.0,
            macro_pause_ms: 0,
            macro_mouse: true,
            trim_every_minutes: 0,
            max_memory_mb: 0,
            close_hung: false,
            max_clients: 0,
            server: ServerChoice::default(),
            layout: LayoutOptions::default(),
            arrange_after_launch: false,
            roblox_window: BTreeMap::new(),
            presets: vec![],
            macros: vec![],
            last_place: String::new(),
            last_job: String::new(),
            recent: vec![],
            favorites: vec![],
            back_color: "#0A0A0B".into(),
            field_color: "#161618".into(),
            button_color: "#4C4C52".into(),
            text_color: "#F4F4F5".into(),
            accent_color: "#F4F4F5".into(),
            own_theme: String::new(),
            window_opacity: 95,
            look: 0,
            language: crate::lang::ALL[0].code.into(),
            other: Map::new(),
        }
    }
}

impl AppSettings {
    pub const MIN_DELAY: i32 = 3;
    pub const MAX_DELAY: i32 = 120;
    pub const MAX_RECENT: usize = 12;
    // Roblox відключає за бездіяльність через 20 хвилин.
    pub const MIN_AFK: i32 = 5;
    pub const MAX_AFK: i32 = 18;
    pub const MIN_FPS: i32 = 15;
    pub const MAX_FPS: i32 = 240;
    /// Вікнам, за якими ніхто не дивиться, вистачить і меншого.
    pub const MIN_BACKGROUND_FPS: i32 = 10;

    /// Межа FPS, з якою має стартувати цей акаунт. 0 означає «як у Roblox».
    pub fn fps_for(&self, user_id: i64) -> i32 {
        let background = self.main_account != 0 && self.main_account != user_id && self.background_fps > 0;
        if background { self.background_fps } else { self.fps_cap }
    }

    /// Чи хоч комусь програма задає межу FPS.
    pub fn sets_fps(&self) -> bool {
        self.fps_cap > 0 || self.background_fps > 0 && self.main_account != 0
    }

    pub fn add_recent(&mut self, game: SavedGame) {
        self.recent.retain(|g| g.place_id != game.place_id);
        self.recent.insert(0, game);
        self.recent.truncate(Self::MAX_RECENT);
    }

    pub fn normalize(&mut self) {
        self.launch_delay_seconds = self.launch_delay_seconds.clamp(Self::MIN_DELAY, Self::MAX_DELAY);
        self.anti_afk_minutes = self.anti_afk_minutes.clamp(Self::MIN_AFK, Self::MAX_AFK);
        // Хто не змінював кольорів попередніх версій, отримує новий вигляд. Власні кольори лишаємо.
        let untouched = [("#26262B", "#33333A", "#2F6FDE"), ("#1A1D23", "#262834", "#6158E8")]
            .contains(&(self.back_color.as_str(), self.field_color.as_str(), self.accent_color.as_str()));
        if self.look < 4 && untouched {
            let fresh = Self::default();
            self.back_color = fresh.back_color;
            self.field_color = fresh.field_color;
            self.button_color = fresh.button_color;
            self.text_color = fresh.text_color;
            self.accent_color = fresh.accent_color;
        }
        self.look = 4;
        let zero_or = |value: i32, min: i32, max: i32| if value <= 0 { 0 } else { value.clamp(min, max) };
        self.window_opacity = self.window_opacity.clamp(60, 100);
        self.clean_at_percent = zero_or(self.clean_at_percent, 30, 95);
        self.watch_seconds = self.watch_seconds.clamp(20, 600);
        self.status_seconds = self.status_seconds.clamp(20, 600);
        self.give_up_after = self.give_up_after.clamp(1, 20);
        self.arrange_delay_seconds = self.arrange_delay_seconds.clamp(0, 60);
        self.macro_speed = if self.macro_speed.is_finite() { self.macro_speed.clamp(0.1, 10.0) } else { 1.0 };
        self.macro_pause_ms = self.macro_pause_ms.clamp(0, 600_000);
        self.volume = self.volume.clamp(-1, 100);
        self.max_memory_mb = zero_or(self.max_memory_mb, 500, i32::MAX);
        self.trim_every_minutes = self.trim_every_minutes.max(0);
        self.max_clients = self.max_clients.max(0);
        self.fps_cap = zero_or(self.fps_cap, Self::MIN_FPS, Self::MAX_FPS);
        self.background_fps = zero_or(self.background_fps, Self::MIN_BACKGROUND_FPS, Self::MAX_FPS);
        self.client_mb = self.client_mb.clamp(0, 16_000);
        self.layout = self.layout.normalized();
    }
}
