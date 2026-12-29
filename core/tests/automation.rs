use std::collections::HashSet;
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use rbx_core::api::ServerInfo;
use rbx_core::automation::{afk_is_due, economy_is_on, AwaitedWindow, RelaunchPolicy, RelaunchRules, Time};
use rbx_core::layout::{LayoutOptions, Size, SizeKeeper, SizeStep};
use rbx_core::macros::{Macro, MacroStep, StepKind};
use rbx_core::squad::pick_server;
use rbx_core::*;

fn start() -> Time {
    DateTime::parse_from_rfc3339("2026-12-26T12:00:00Z").unwrap().with_timezone(&Utc)
}
fn after(seconds: i64) -> Time {
    start() + TimeDelta::seconds(seconds)
}
fn minutes(m: u64) -> Duration {
    Duration::from_secs(m * 60)
}
fn settings(json: &str) -> AppSettings {
    let mut s: AppSettings = serde_json::from_str(json).unwrap();
    s.normalize();
    s
}

// ---------- Чиє це вікно, якщо Windows не показує адресу запуску ----------

fn guess(accounts: &[(i64, i64, Option<i64>)]) -> Option<i64> {
    let ago = |s: i64| start() - TimeDelta::seconds(s);
    AwaitedWindow::guess(accounts.iter().map(|(user_id, launched, appeared)| AwaitedWindow { user_id: *user_id, launched: ago(*launched), appeared: appeared.map(ago) }), start())
}

#[test]
fn new_window_belongs_to_the_only_account_waiting_for_it() {
    assert_eq!(guess(&[(1, 600, None), (2, 5, None)]), Some(2));
}

#[test]
fn just_launched_account_wins_over_the_one_that_crashed() {
    assert_eq!(guess(&[(1, 60, Some(55)), (2, 5, Some(40))]), Some(2));
}

#[test]
fn window_reopened_after_an_update_stays_with_its_account() {
    assert_eq!(guess(&[(1, 30, Some(25))]), Some(1));
}

#[test]
fn owner_is_not_guessed_when_two_accounts_wait() {
    assert_eq!(guess(&[(1, 9, None), (2, 5, None)]), None);
    assert_eq!(guess(&[]), None);
}

// ---------- Анти-АФК і перезапуск ----------

#[test]
fn anti_afk_timing() {
    for (since, idle, due) in [
        (14, 60, false),
        (15, 0, false), // людина друкує: чекаємо
        (15, 5, true),
        (16, 0, true), // довше чекати не можна
    ] {
        assert_eq!(afk_is_due(minutes(since), minutes(15), Duration::from_secs(idle)), due, "{since} {idle}");
    }
}

#[test]
fn longest_allowed_interval_beats_the_twenty_minute_kick() {
    let s = settings(r#"{"AntiAfkMinutes":60,"FpsCap":1}"#);
    assert!(afk_is_due(minutes(19), minutes(s.anti_afk_minutes as u64), Duration::ZERO));
    assert_eq!(s.fps_cap, AppSettings::MIN_FPS);
}

#[test]
fn relaunch_needs_grace_and_two_misses() {
    let (mut p, rules) = (RelaunchPolicy::new(start()), RelaunchRules::default());
    for (in_game, at, relaunch) in [(false, 30, false), (false, 100, false), (true, 130, false), (false, 160, false), (false, 190, true), (false, 220, false)] {
        assert_eq!(p.observe(in_game, after(at), &rules), relaunch, "{at}");
    }
}

#[test]
fn relaunch_gives_up_but_recovers_after_success() {
    let (mut p, rules) = (RelaunchPolicy::new(start()), RelaunchRules::default());
    let relaunches = (1..=100).filter(|m| p.observe(false, after(m * 60), &rules)).count();
    assert_eq!((relaunches as i32, p.gave_up(&rules)), (rules.max_attempts, true));
    p.observe(true, after(101 * 60), &rules);
    assert!(!p.gave_up(&rules));
}

// ---------- Розкладка ----------

const SCREEN: WindowPlace = WindowPlace::new(100, 50, 1920, 1040);

fn on_screen(c: &WindowPlace) -> bool {
    c.x >= 100 && c.y >= 50 && c.x + c.width <= 2020 && c.y + c.height <= 1090 && c.width > 0 && c.height > 0
}
fn different<T: std::hash::Hash + Eq>(items: impl Iterator<Item = T>) -> usize {
    items.collect::<HashSet<_>>().len()
}

#[test]
fn layout_fits_every_window() {
    for (count, columns, rows, want) in [
        (1, 0, 0, (1, 1)),
        (4, 0, 0, (2, 2)),
        (5, 0, 0, (3, 2)),
        (4, 4, 0, (4, 1)),
        (4, 0, 1, (4, 1)),
        (9, 2, 2, (2, 5)), // більше вікон, ніж клітинок: додаємо рядки
    ] {
        let o = LayoutOptions { columns, rows, gap: 10, ..LayoutOptions::default() };
        assert_eq!(o.grid(count), want);
        let cells = o.cells(count, SCREEN, Size::default());
        assert_eq!(different(cells.iter()), count);
        assert!(cells.iter().all(on_screen), "{cells:?}");
    }
}

#[test]
fn fixed_size_windows_are_not_stretched_and_stay_on_screen() {
    for (count, w, h, columns) in [
        (4, 496, 359, 2),  // усі вміщаються: квадрат
        (4, 976, 579, 2),  // з рамками трохи ширші за екран: перекриття замість стовпчика
        (12, 496, 359, 4), // три рядки по чотири видно краще, ніж чотири по три
        (1, 496, 359, 1),
    ] {
        let o = LayoutOptions { width: w - 16, height: h - 39, ..LayoutOptions::default() };
        let cells = o.cells(count, SCREEN, Size::new(16, 39));
        assert_eq!(different(cells.iter().map(|c| c.x)), columns, "{count} {w}x{h}");
        assert_eq!(different(cells.iter()), count);
        assert!(cells.iter().all(|c| (c.width, c.height) == (w, h) && on_screen(c)), "{cells:?}");
    }
}

#[test]
fn fixed_size_keeps_own_columns_and_survives_a_small_screen() {
    let sized = |width, height| LayoutOptions { width, height, ..LayoutOptions::default() };
    let small = |x, y| WindowPlace::new(x, y, 1366, 728);
    let row = LayoutOptions { rows: 1, gap: 10, ..sized(480, 320) }.cells(4, small(0, 0), Size::default());
    assert_eq!((different(row.iter().map(|c| c.y)), different(row.iter().map(|c| c.x))), (1, 4));
    assert!(row.iter().all(|c| c.x + c.width <= 1366));
    assert!(sized(1920, 1080).cells(3, small(5, 5), Size::default()).iter().all(|c| (c.x, c.y) == (5, 5)));
    assert!(sized(480, 320).cells(0, small(0, 0), Size::default()).is_empty());
}

#[test]
fn window_size_is_kept_in_limits_and_old_settings_have_none() {
    assert!(!settings(r#"{"Layout":{"Columns":3}}"#).layout.has_size());
    assert_eq!(settings(r#"{"Layout":{"Width":1,"Height":2}}"#).layout.size(), LayoutOptions::MIN);
    assert_eq!(settings(r#"{"Layout":{"Width":480}}"#).layout.size(), Size::default());
    assert_eq!(settings(r#"{"Layout":null}"#).layout.size(), Size::default());
    assert_eq!(settings(r#"{"Layout":{"Width":480,"Height":320}}"#).layout.size(), Size::new(480, 320));
}

#[test]
fn roblox_growth_is_undone_but_own_resize_is_respected() {
    let (small, grown, mine) = (Size::new(480, 320), Size::new(800, 600), Size::new(1000, 700));
    let mut k = SizeKeeper::new(small);
    assert_eq!(k.check(Size::new(1280, 720), true), SizeStep::Resize);
    assert_eq!(k.check(small, true), SizeStep::Fine);
    assert_eq!(k.check(grown, false), SizeStep::Resize); // сам Roblox
    assert_eq!(k.check(Size::new(481, 320), false), SizeStep::Fine);
    assert_eq!(k.check(mine, false), SizeStep::Fine); // гравець
    assert_eq!(k.check(grown, false), SizeStep::Fine); // далі не втручаємося

    // Вікно, більше за мінімум Roblox, той не збільшує: отже, його зменшив гравець.
    assert_eq!(SizeKeeper::new(mine).check(grown, false), SizeStep::Fine);
    // Замала лише висота: Roblox збільшує тільки її.
    assert_eq!(SizeKeeper::new(Size::new(1000, 300)).check(Size::new(1000, 600), false), SizeStep::Resize);
}

#[test]
fn stubborn_window_loses_its_frame_and_then_is_left_alone() {
    let mut k = SizeKeeper::new(Size::new(480, 320));
    let mut steps: Vec<_> = (0..12).map(|_| k.check(Size::new(800, 600), true)).collect();
    assert_eq!(steps.iter().filter(|s| **s == SizeStep::GiveUp).count(), 1);
    steps.dedup();
    assert_eq!(steps, [SizeStep::Resize, SizeStep::DropFrame, SizeStep::GiveUp, SizeStep::Fine]);
}

#[test]
fn sized_windows_do_not_overwrite_the_old_places() {
    let (old, small, other) = (WindowPlace::new(0, 0, 1920, 1080), WindowPlace::new(488, 354, 496, 359), WindowPlace::new(5, 5, 900, 700));
    let mut a = Account { window: Some(old), ..Account::default() };
    assert!(a.remember(small, true));
    assert!(!a.remember(small, true)); // те саме місце: зберігати нічого
    assert_eq!((a.window, a.sized_window), (Some(old), Some(small)));
    a.pin_window = true; // закріплене місце одне для всіх розмірів
    a.remember(other, true);
    assert_eq!((a.window, a.sized_window), (Some(other), Some(small)));
}

#[test]
fn bigger_window_is_moved_back_onto_the_screen() {
    for (x, y, w, h, want) in [
        (100, 50, 496, 359, (100, 50)),     // вміщується: не рухаємо
        (1500, 800, 1296, 759, (624, 281)), // більше вікно на місці малого
        (-300, -20, 496, 359, (0, 0)),
        (300, 300, 2576, 1479, (0, 0)), // більше за екран: видно заголовок
    ] {
        assert_eq!(WindowPlace::new(x, y, w, h).inside(WindowPlace::new(0, 0, 1920, 1040)), WindowPlace::new(want.0, want.1, w, h));
    }
}

// ---------- Режим економії ----------

#[test]
fn economy_covers_every_window_except_the_one_being_played() {
    for (economy, max_alts, slow_background, active, loading, on) in [
        (true, false, true, true, false, true),    // усі вікна, і активне теж
        (true, false, true, false, true, false),   // поки гра завантажується, вона працює на повну
        (true, true, true, true, false, false),    // «Більше акаунтів одночасно»: вікно, у якому граєш, на повну
        (true, true, false, false, true, false),
        (true, true, false, false, false, true),   // решта ощадні, хоч «Сповільнювати фонові» вимкнено
        (false, true, true, false, false, true),   // без режиму економії все, як раніше: лише фонові
        (false, true, true, false, true, false),   // і не під час завантаження
        (false, true, true, true, false, false),
        (false, true, false, false, false, false),
        (false, false, true, false, false, false),
    ] {
        let s = AppSettings { economy, max_alts, slow_background, ..AppSettings::default() };
        assert_eq!(economy_is_on(&s, active, loading), on, "{economy} {max_alts} {slow_background} {active} {loading}");
    }
}

#[test]
fn economy_is_on_for_old_settings_and_stays_off_once_switched_off() {
    assert!(settings(r#"{"MaxAlts":false}"#).economy);
    let off = serde_json::to_string(&AppSettings { economy: false, ..AppSettings::default() }).unwrap();
    assert!(!settings(&off).economy);
}

// ---------- Набори, сервери, кольори, макроси ----------

#[test]
fn preset_remembers_settings() {
    let layout = LayoutOptions { columns: 4, width: 480, height: 320, ..LayoutOptions::default() };
    let mut s = AppSettings { anti_afk: true, fps_cap: 30, layout, ..AppSettings::default() };
    let p = Preset::from("Бій", vec![1, 2], "5", "", &s);
    (s.layout, s.anti_afk) = (LayoutOptions { columns: 1, ..LayoutOptions::default() }, false);
    p.apply_to(&mut s);
    assert!(s.anti_afk);
    assert_eq!(s.layout, layout);
}

#[test]
fn server_choice_needs_room_for_everyone() {
    let server = |job: &str, playing| ServerInfo { job: job.into(), playing, max_players: 10, ping: 1, fps: 0 };
    let servers = [server("full", 9), server("small", 1), server("big", 5)];
    assert_eq!(pick_server(&servers, ServerChoice::Smallest, 4).unwrap().job, "small");
    assert!((0..50).all(|_| pick_server(&servers, ServerChoice::Random, 4).unwrap().job != "full"));
    assert!(pick_server(&servers, ServerChoice::Smallest, 10).is_none());
}

#[test]
fn recent_games_do_not_repeat_and_stay_short() {
    let mut s = AppSettings::default();
    for id in (1..=20).chain([15]) {
        s.add_recent(SavedGame { place_id: id, name: String::new() });
    }
    assert_eq!((s.recent.len(), s.recent[0].place_id, s.recent[1].place_id), (AppSettings::MAX_RECENT, 15, 20));
}

#[test]
fn alerts_go_only_to_discord() {
    for (url, ok) in [
        ("https://discord.com/api/webhooks/1/abc", true),
        ("http://discord.com/api/webhooks/1/abc", false),
        ("https://discord.com.evil.example/api/webhooks/1/abc", false),
        ("https://discord.com@evil.example/api/webhooks/1/abc", false),
        ("https://discord.com/other", false),
    ] {
        assert_eq!(discord::is_valid(url), ok, "{url}");
    }
    assert_eq!(String::from_utf8(discord::body("@everyone")).unwrap(), r#"{"content":"@everyone","allowed_mentions":{"parse":[]}}"#);
}

#[test]
fn old_default_colors_are_upgraded_but_own_colors_stay() {
    let fresh = AppSettings::default();
    for (back, field, accent) in [("#26262B", "#33333A", "#2F6FDE"), ("#1A1D23", "#262834", "#6158E8")] {
        let mut s = AppSettings { back_color: back.into(), field_color: field.into(), accent_color: accent.into(), ..AppSettings::default() };
        s.normalize();
        assert_eq!((&s.back_color, &s.accent_color), (&fresh.back_color, &fresh.accent_color));
        // Вибрали знову вже в новій версії.
        (s.back_color, s.field_color, s.accent_color) = (back.into(), field.into(), accent.into());
        s.normalize();
        assert_eq!(s.accent_color, accent);
    }
    assert_eq!(settings(r##"{"BackColor":"#FF0000"}"##).back_color, "#FF0000");
}

#[test]
fn macro_file_is_read_and_garbage_is_refused() {
    let place = MacroStep { x: 0.5, y: 0.5, ..MacroStep::new(5, StepKind::MoveTo, 0) };
    let own = Macro { name: "x".into(), steps: vec![MacroStep::new(999_999, StepKind::KeyDown, 87), place] };
    let read = Macro::parse(&serde_json::to_string(&own).unwrap()).unwrap();
    assert_eq!((read.steps[0].delay_ms, read.steps[1], read.length()), (60_000, place, Duration::from_millis(60_005)));
    for bad in ["", "{}", "[]", r#"{"Steps":[null]}"#, r#"{"Steps":[{"DelayMs":1,"Kind":99,"Code":1}]}"#, r#"{"Steps":[{"DelayMs":1,"Kind":-1,"Code":1}]}"#] {
        assert_eq!(Macro::parse(bad), None, "{bad}");
    }
}
