//! «Пір'їнка», пам'ять, межа FPS, графік, оновлення та звіт.

use std::time::Duration;

use rbx_core::graphics::{GraphicsApi, GraphicsOptions};
use rbx_core::history::{History, Load, Measure};
use rbx_core::macros::Macro;
use rbx_core::memory::{learn, reasonable_clients, Room};
use rbx_core::{report, roblox_settings, updates, AppSettings, Preset, SavedGame};

fn own() -> AppSettings {
    let mut s = AppSettings { fps_cap: 60, max_clients: 0, max_alts: false, ..AppSettings::default() };
    (s.layout.width, s.layout.height, s.layout.columns) = (960, 540, 3);
    s.graphics = GraphicsOptions { quality: 7, api: GraphicsApi::Vulkan, ..GraphicsOptions::default() };
    s.normalize();
    s
}

fn text(s: &AppSettings) -> String {
    serde_json::to_string(s).unwrap()
}

#[test]
fn feather_makes_everything_light_and_gives_it_all_back() {
    let (before, mut s) = (own(), own());
    s.turn_feather_on(8100);
    assert_eq!((s.fps_cap, s.background_fps, s.layout.width, s.layout.height, s.max_clients), (20, 15, 480, 320, 5));
    assert!(s.economy && s.max_alts && s.graphics.quality == 1 && s.graphics.no_grass);
    // Того, що не стосується легкості, вона не чіпає.
    assert_eq!((s.layout.columns, s.graphics.api), (3, GraphicsApi::Vulkan));
    let light = text(&s);
    s.turn_feather_on(8100);
    assert_eq!(text(&s), light, "друге ввімкнення не забуває, що було спершу");
    let mut again: AppSettings = serde_json::from_str(&light).unwrap();
    again.normalize();
    assert_eq!(again.feather, s.feather);
    again.turn_feather_off();
    assert_eq!(text(&again), text(&before));
}

#[test]
fn feather_keeps_what_was_changed_by_hand() {
    let mut s = own();
    s.turn_feather_on(8100);
    (s.fps_cap, s.layout.width, s.graphics.quality) = (30, 640, 3);
    s.turn_feather_off();
    assert_eq!((s.fps_cap, s.layout.width, s.layout.height, s.graphics.quality), (30, 640, 320, 3));
    assert_eq!((s.background_fps, s.graphics.no_grass, s.max_clients), (0, false, 0));
}

#[test]
fn preset_goes_under_the_feather() {
    let mut s = own();
    let heavy = Preset::from("Гарно", vec![1], "5", "", &AppSettings { fps_cap: 240, ..own() });
    s.turn_feather_on(8100);
    s.under_feather(|s| heavy.apply_to(s));
    assert_eq!((s.fps_cap, s.graphics.quality, s.layout.width), (20, 1, 480));
    s.turn_feather_off();
    assert_eq!((s.fps_cap, s.graphics.quality, s.layout.width), (240, 7, 960));
    s.under_feather(|s| s.fps_cap = 30);
    assert_eq!((s.fps_cap, s.feather), (30, None));
}

#[test]
fn main_account_has_its_own_frame_rate() {
    let mut s = AppSettings { fps_cap: 60, background_fps: 15, ..AppSettings::default() };
    let fps = |s: &AppSettings, id| roblox_settings::values(s, id).get("FramerateCap").cloned().unwrap_or_default();
    assert_eq!((fps(&s, 1), fps(&s, 2)), ("60".into(), "60".into()), "головного не вибрано, тож усі однакові");
    s.main_account = 2;
    assert_eq!((fps(&s, 1), fps(&s, 2)), ("15".into(), "60".into()));
    // Головний «як у Roblox»: після фонового в нього має повернутися своя межа.
    (s.fps_cap, s.roblox_fps) = (0, "144".into());
    assert_eq!((fps(&s, 1), fps(&s, 2)), ("15".into(), "144".into()));
    assert!(s.sets_fps());
    s.main_account = 0;
    assert_eq!(fps(&s, 1), "144");
    assert!(!s.sets_fps());
    s.roblox_fps.clear();
    assert!(roblox_settings::values(&s, 1).is_empty());
    s.background_fps = 3;
    s.normalize();
    assert_eq!(s.background_fps, 10);
}

#[test]
fn memory_is_counted_for_accounts_ahead() {
    // Ноутбук із 8 ГБ: порожній вміщує чотири без гальмувань і п'ятий із ними.
    let mut room = Room { total_mb: 8100, used_mb: 2600, clients: vec![], each_mb: 1300 };
    assert_eq!((room.free_mb(), room.easily(), room.at_most()), (5500, 4, 5));
    // Windows забрала пам'ять у чотирьох фонових, але вона їм ще знадобиться.
    (room.clients, room.used_mb) = (vec![600; 4], 2600 + 2400);
    assert_eq!((room.free_mb(), room.easily(), room.at_most()), (300, 0, 1));
    (room.clients, room.used_mb) = (vec![1000; 5], 7300);
    assert_eq!((room.easily(), room.at_most()), (0, 0));
    // Важка гра займає більше, ніж зазвичай.
    let heavy = Room { total_mb: 16_000, used_mb: 9000, clients: vec![3000, 3000], each_mb: 1300 };
    assert_eq!(heavy.free_mb(), 7000);
    assert_eq!(Room::default().at_most(), 0);
}

#[test]
fn reasonable_number_of_windows_grows_with_memory() {
    assert_eq!([2000, 4000, 8100, 16_200, 32_500].map(reasonable_clients), [1, 2, 5, 11, 24]);
}

#[test]
fn usual_memory_is_learned_little_by_little() {
    assert_eq!(learn(0, 900), 900);
    assert_eq!(learn(1300, 900), 1250);
    let long = (0..60).fold(1300, |each, _| learn(each, 900));
    assert!((900..910).contains(&long), "{long}");
    assert_eq!(learn(0, 20), 200, "клієнт, у якого щойно забрали пам'ять, не вважається крихітним");
}

const S: fn(u64) -> Duration = Duration::from_secs;

fn load(memory_mb: f32, cpu: f32) -> Load {
    Load { memory_mb, cpu }
}

#[test]
fn history_averages_and_forgets_the_old() {
    let mut h = History::new(S(30), S(3600));
    assert!(!h.is_ready());
    assert!(!h.add(S(10), [(7, load(100.0, 10.0))]));
    assert!(h.add(S(30), [(7, load(300.0, 20.0))]));
    assert!(!h.is_ready(), "однієї точки для лінії замало");
    h.add(S(60), [(7, load(900.0, 50.0))]);
    assert!(h.is_ready());
    assert_eq!(h.line(7, Measure::Memory, 100.0, 50.0), "M0.0 40.0 L100.0 5.0 ");
    assert_eq!((h.top(Measure::Memory), h.top(Measure::Cpu), h.span()), (1000.0, 50.0, S(30)));
    let (x, ago, loads) = h.at(0.2).unwrap();
    assert_eq!((x, ago, loads), (0.0, S(30), vec![(0, 7, load(200.0, 15.0))]));
    for i in 3..=200 {
        h.add(S(30 * i), [(7, load(1.0, 1.0))]);
    }
    assert_eq!(h.span(), S(3600));
}

#[test]
fn closed_account_leaves_a_gap_and_keeps_its_color() {
    let mut h = History::new(S(1), S(10));
    for (at, who) in [(1, vec![1, 2]), (2, vec![1, 2]), (3, vec![2]), (4, vec![1, 2, 3])] {
        h.add(S(at), who.into_iter().map(|k| (k, load(100.0, 1.0))).collect::<Vec<_>>());
    }
    assert_eq!(h.who().find(|(_, k)| *k == 2).map(|(i, _)| i), h.who().position(|(_, k)| k == 2));
    assert_eq!(h.line(1, Measure::Memory, 30.0, 10.0), "M0.0 0.0 L10.0 0.0 M30.0 0.0 ");
    let color = |h: &History<i32>, k| h.who().find(|(_, x)| *x == k).map(|(i, _)| i);
    let before = (color(&h, 1), color(&h, 2), color(&h, 3));
    for at in 5..=20 {
        h.add(S(at), [(3, load(1.0, 1.0))]);
    }
    assert_eq!((color(&h, 1), color(&h, 3)), (None, before.2), "колір лишається за акаунтом");
    // Комп'ютер спав: лінія не йде через проміжок, якого ніхто не міряв.
    h.add(S(28), [(3, load(1.0, 1.0))]);
    assert_eq!(h.line(3, Measure::Memory, 10.0, 10.0).matches('M').count(), 2);
}

#[test]
fn newer_version_is_noticed() {
    let answer = |tag: &str| format!(r#"{{"tag_name":"{tag}","html_url":"https://evil.example"}}"#).into_bytes();
    assert_eq!(updates::newer(&answer("v4.2.0"), "4.1.0").as_deref(), Some("4.2.0"));
    assert_eq!(updates::newer(&answer("4.10"), "4.9.3").as_deref(), Some("4.10.0"));
    for same in ["v4.1.0", "4.1", "v4.0.9", "версія", ""] {
        assert_eq!(updates::newer(&answer(same), "4.1.0"), None, "{same}");
    }
    assert_eq!(updates::newer(b"<html>", "4.1.0"), None);
}

#[test]
fn only_github_is_asked_about_updates() {
    for good in ["Owner/rbx-accounts", " https://github.com/Owner/rbx-accounts/releases/tag/v4 ", "github.com/Owner/rbx-accounts", "https://github.com/Owner/rbx-accounts.git"] {
        assert_eq!(updates::repository(good).as_deref(), Some("Owner/rbx-accounts"), "{good}");
    }
    for bad in ["", "Owner", "https://evil.example/Owner/name", "http://github.com/Owner/name", "https://github.com@evil.example/a/b", "a/../b", "a b/c", "a/b?c"] {
        assert_eq!(updates::repository(bad), None, "{bad}");
    }
    assert_eq!(updates::page("a/b"), "https://github.com/a/b/releases/latest");
}

#[test]
fn report_has_no_private_data() {
    let mut s = own();
    s.alert_url = "https://discord.com/api/webhooks/1/secret".into();
    (s.last_private, s.last_follow, s.last_job, s.main_account) = ("https://x?code=private".into(), "friend_name".into(), "job-id".into(), 987_654);
    s.presets.push(Preset { name: "Мій набір".into(), private_link: "private".into(), accounts: vec![987_654], ..Preset::default() });
    s.macros.push(Macro { name: "Мій макрос".into(), ..Macro::default() });
    s.recent.push(SavedGame { place_id: 5, name: "Deathmatch".into() });
    s.other.insert("Future".into(), "secret".into());
    let text = report::settings(&s).to_string();
    for private in ["secret", "private", "friend_name", "job-id", "987654", "Мій", "Deathmatch"] {
        assert!(!text.contains(private), "{private}: {text}");
    }
    assert!(text.contains(r#""FpsCap":60"#) && text.contains(r#""Presets":1"#));
}

#[test]
fn names_are_hidden_whole() {
    let words = [("ivan".to_owned(), "Акаунт 1".to_owned()), ("ivan_2".into(), "Акаунт 2".into()), ("Я".into(), "Акаунт 3".into())];
    assert_eq!(report::hide("ivan: у грі. ivan_2, ivanna, @ivan Я", &words), "Акаунт 1: у грі. Акаунт 2, ivanna, @Акаунт 1 Я");
    let log = "добре\r\n.ROBLOSECURITY=_|WARNING\r\nгаразд";
    assert_eq!(report::without_secrets(log), "добре\r\nгаразд");
}
