//! Налаштування на сторінках: показує їх і забирає зміни.

use rbx_core::graphics::GraphicsApi;
use rbx_core::lang;
use rbx_core::layout::{LayoutOptions, Size};
use rbx_core::{AfkAction, AppSettings, ServerChoice, TrayMode};
use rbx_ui::Cfg;
use slint::SharedString;

/// Готові розміри вікна Roblox. Нуль у списку означає «не задавати», останній пункт «свій розмір».
const SIZES: [Size; 10] = [
    Size::new(1280, 720),
    Size::new(960, 540),
    Size::new(800, 600),
    Size::new(640, 480),
    Size::new(640, 360),
    Size::new(480, 320),
    Size::new(400, 300),
    Size::new(320, 240),
    Size::new(240, 180),
    Size::new(200, 150),
];
const OWN_SIZE: i32 = SIZES.len() as i32 + 1;
const FPS: [i32; 7] = [0, 15, 20, 30, 60, 120, 240];
const BACKGROUND_FPS: [i32; 6] = [0, 10, 15, 20, 30, 60];
const SMOOTHING: [i32; 4] = [-1, 1, 2, 4];

trait Same {
    fn same(&self, other: &Self) -> bool;
}
impl Same for bool {
    fn same(&self, other: &Self) -> bool {
        self == other
    }
}
impl Same for i32 {
    fn same(&self, other: &Self) -> bool {
        self == other
    }
}
impl Same for SharedString {
    /// Пробіл, який людина щойно надрукувала, не має зникати в неї під руками.
    fn same(&self, other: &Self) -> bool {
        self.trim() == other.trim()
    }
}

/// Номер значення у списку. Чужого значення у списку немає, і тоді не вибрано нічого.
fn at<T: PartialEq>(list: &[T], value: &T) -> i32 {
    list.iter().position(|v| v == value).map_or(-1, |i| i as i32)
}

fn pick<T: Copy>(list: &[T], index: i32) -> Option<T> {
    list.get(usize::try_from(index).ok()?).copied()
}

fn shown<T>(show: impl Fn(&AppSettings) -> T, s: &AppSettings) -> T {
    show(s)
}

fn take<T>(read: impl Fn(&mut AppSettings, T), s: &mut AppSettings, value: T) {
    read(s, value);
}

macro_rules! fields {
    (
        plain { $($get:ident $set:ident = $($field:ident).+;)* }
        text { $($text_get:ident $text_set:ident = $text:ident;)* }
        other { $($other_get:ident $other_set:ident = $show:expr, $read:expr;)* }
    ) => {
        fn show_fields(cfg: &Cfg, s: &AppSettings) {
            $( if !cfg.$get().same(&s.$($field).+) { cfg.$set(s.$($field).+); } )*
            $( let value = SharedString::from(&s.$text); if !cfg.$text_get().same(&value) { cfg.$text_set(value); } )*
            $( let value = shown($show, s); if !cfg.$other_get().same(&value) { cfg.$other_set(value); } )*
        }

        /// Записує лише те, що людина справді змінила: значення, яких немає у списках, лишаються.
        fn read_fields(cfg: &Cfg, s: &mut AppSettings) {
            let before = s.clone();
            $( s.$($field).+ = cfg.$get(); )*
            $( s.$text = cfg.$text_get().trim().to_owned(); )*
            $( let value = cfg.$other_get(); if !value.same(&shown($show, &before)) { take($read, s, value); } )*
        }
    };
}

fields! {
    plain {
        get_launch_mode set_launch_mode = launch_mode;
        get_launch_delay set_launch_delay = launch_delay_seconds;
        get_same_server set_same_server = same_server;
        get_use_own_game set_use_own_game = use_own_game;
        get_multi_client set_multi_client = multi_client;
        get_max_clients set_max_clients = max_clients;
        get_anti_afk set_anti_afk = anti_afk;
        get_anti_afk_minutes set_anti_afk_minutes = anti_afk_minutes;
        get_auto_relaunch set_auto_relaunch = auto_relaunch;
        get_relaunch_when_left set_relaunch_when_left = relaunch_when_left;
        get_keep_menu set_keep_menu = keep_menu;
        get_watch_seconds set_watch_seconds = watch_seconds;
        get_give_up_after set_give_up_after = give_up_after;
        get_close_hung set_close_hung = close_hung;
        get_max_memory set_max_memory = max_memory_mb;
        get_columns set_columns = layout.columns;
        get_grid_rows set_grid_rows = layout.rows;
        get_gap set_gap = layout.gap;
        get_borderless set_borderless = layout.borderless;
        get_topmost set_topmost = layout.topmost;
        get_arrange_after set_arrange_after = arrange_after_launch;
        get_arrange_delay set_arrange_delay = arrange_delay_seconds;
        get_remember_windows set_remember_windows = remember_windows;
        get_hotkeys set_hotkeys = hotkeys;
        get_economy set_economy = economy;
        get_max_alts set_max_alts = max_alts;
        get_slow_background set_slow_background = slow_background;
        get_trim_background set_trim_background = trim_background;
        get_minimize_background set_minimize_background = minimize_background;
        get_clean_at set_clean_at = clean_at_percent;
        get_trim_every set_trim_every = trim_every_minutes;
        get_volume set_volume = volume;
        get_no_grass set_no_grass = graphics.no_grass;
        get_simple_shapes set_simple_shapes = graphics.simple_shapes;
        get_pause_light set_pause_light = graphics.pause_light;
        get_gray_sky set_gray_sky = graphics.gray_sky;
        get_macro_pause set_macro_pause = macro_pause_ms;
        get_macro_mouse set_macro_mouse = macro_mouse;
        get_hide_while_macro set_hide_while_macro = hide_while_macro;
        get_rejoin_servers set_rejoin_servers = rejoin_servers;
        get_status_seconds set_status_seconds = status_seconds;
        get_check_on_start set_check_on_start = check_on_start;
        get_hide_usernames set_hide_usernames = hide_usernames;
        get_alerts set_alerts = alerts;
        get_opacity set_opacity = window_opacity;
        get_pause_when_full set_pause_when_full = pause_when_full;
    }
    text {
        get_last_place set_last_place = last_place;
        get_last_job set_last_job = last_job;
        get_last_private set_last_private = last_private;
        get_last_follow set_last_follow = last_follow;
        get_alert_url set_alert_url = alert_url;
        get_update_from set_update_from = update_from;
    }
    other {
        get_server set_server = |s| s.server.index() as i32, |s, v| s.server = ServerChoice::from_index(v.into()).unwrap_or_default();
        get_use_launcher set_use_launcher = |s| s.use_launcher.into(), |s, v| s.use_launcher = v == 1;
        get_afk_action set_afk_action = |s| s.afk_action.index() as i32, |s, v| s.afk_action = AfkAction::from_index(v.into()).unwrap_or_default();
        get_screen set_screen = |s| s.layout.monitor, |s, v| s.layout.monitor = v.max(0);
        get_fps set_fps = |s| at(&FPS, &s.fps_cap), |s, v| s.fps_cap = pick(&FPS, v).unwrap_or_default();
        get_background_fps set_background_fps = |s| at(&BACKGROUND_FPS, &s.background_fps), |s, v| s.background_fps = pick(&BACKGROUND_FPS, v).unwrap_or_default();
        get_language set_language = |s| lang::index(&s.language) as i32, |s, v| s.language = pick(&lang::ALL.map(|l| l.code), v).unwrap_or_default().into();
        get_tray set_tray = |s| s.tray.index() as i32, |s, v| s.tray = TrayMode::from_index(v.into()).unwrap_or_default();
        get_quality set_quality = |s| s.graphics.quality.max(0), |s, v| s.graphics.quality = if v > 0 { v } else { -1 };
        get_textures set_textures = |s| s.graphics.textures + 1, |s, v| s.graphics.textures = v - 1;
        get_smoothing set_smoothing = |s| at(&SMOOTHING, &s.graphics.smoothing), |s, v| s.graphics.smoothing = pick(&SMOOTHING, v).unwrap_or(-1);
        get_graphics_api set_graphics_api = |s| s.graphics.api.index() as i32, |s, v| s.graphics.api = GraphicsApi::from_index(v.into()).unwrap_or_default();
        get_macro_speed set_macro_speed = |s| (s.macro_speed * 10.0).round() as i32, |s, v| s.macro_speed = f64::from(v) / 10.0;
    }
}

fn size_index(layout: &LayoutOptions, own: bool) -> i32 {
    match SIZES.iter().position(|s| *s == layout.size()) {
        _ if !layout.has_size() => 0,
        Some(i) if !own => i as i32 + 1,
        _ => OWN_SIZE,
    }
}

/// `own_size`: людина вибрала «свій розмір», навіть якщо зараз він збігається з готовим.
pub fn show(cfg: &Cfg, s: &AppSettings, own_size: bool) {
    show_fields(cfg, s);
    let size = size_index(&s.layout, own_size);
    if cfg.get_size() != size {
        cfg.set_size(size);
    }
    if cfg.get_width() != s.layout.width {
        cfg.set_width(s.layout.width);
    }
    if cfg.get_height() != s.layout.height {
        cfg.set_height(s.layout.height);
    }
}

/// Повертає, чи вибрано «свій розмір».
pub fn read(cfg: &Cfg, s: &mut AppSettings, own_size: bool) -> bool {
    let before = size_index(&s.layout, own_size);
    read_fields(cfg, s);
    let (size, own) = match cfg.get_size() {
        OWN_SIZE if before == OWN_SIZE => (Size::new(cfg.get_width(), cfg.get_height()), true),
        // Свій розмір починається з того, що було вибрано досі.
        OWN_SIZE => (if s.layout.has_size() { s.layout.size() } else { Size::new(480, 320) }, true),
        0 => (Size::default(), false),
        i => (pick(&SIZES, i - 1).unwrap_or(s.layout.size()), false),
    };
    (s.layout.width, s.layout.height) = (size.width, size.height);
    own
}
