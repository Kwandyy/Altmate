use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use rbx_core::client_log::{ClientLog, ClientLogFile};
use rbx_core::graphics::GraphicsOptions;
use rbx_core::layout::{LayoutOptions, Size};
use rbx_core::storage::{Protector, Storage};
use rbx_core::*;

fn folder() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

// ---------- Сховище ----------

struct Xor {
    broken: bool,
}

impl Protector for Xor {
    fn protect(&self, data: &[u8]) -> io::Result<Vec<u8>> {
        Ok(data.iter().map(|b| b ^ 0x5A).collect())
    }
    fn unprotect(&self, data: &[u8]) -> io::Result<Vec<u8>> {
        if self.broken { Err(io::ErrorKind::PermissionDenied.into()) } else { self.protect(data) }
    }
}

fn storage(dir: &Path, broken: bool) -> Storage<Xor> {
    Storage::new(dir, Xor { broken })
}

#[test]
fn accounts_round_trip_without_plain_session() {
    let dir = folder();
    let s = storage(dir.path(), false);
    assert_eq!(s.load_accounts().unwrap().0.len(), 0);
    s.save_accounts(&[Account { user_id: 3, username: "u".into(), cookie: Session::new("SECRET"), ..Account::default() }]).unwrap();
    assert!(!String::from_utf8_lossy(&fs::read(&s.accounts_path).unwrap()).contains("SECRET"));
    let (accounts, backup) = s.load_accounts().unwrap();
    assert_eq!((accounts.len(), accounts[0].cookie.get().as_str(), backup), (1, "SECRET", None));
    assert!(!format!("{accounts:?}").contains("SECRET")); // і в журнал не потрапить
}

#[test]
fn unreadable_accounts_are_backed_up() {
    let dir = folder();
    storage(dir.path(), false).save_accounts(&[Account::default()]).unwrap();
    let s = storage(dir.path(), true);
    let (accounts, backup) = s.load_accounts().unwrap();
    assert!(accounts.is_empty() && backup.unwrap().exists() && !s.accounts_path.exists());
}

#[test]
fn settings_survive_garbage_and_clamp_delay() {
    let dir = folder();
    let s = storage(dir.path(), false);
    let read = |text: &str| {
        fs::write(&s.settings_path, text).unwrap();
        s.load_settings()
    };
    assert_eq!(read("{oops").launch_delay_seconds, 8);
    assert_eq!(read(r#"{"LaunchDelaySeconds":0}"#).launch_delay_seconds, AppSettings::MIN_DELAY);
}

#[test]
fn settings_of_another_version_are_not_lost() {
    let dir = folder();
    let s = storage(dir.path(), false);
    fs::write(&s.settings_path, r#"{"FutureOption":{"A":[1]},"Server":99,"FpsCap":30}"#).unwrap();
    let settings = s.load_settings();
    assert_eq!((settings.server, settings.fps_cap), (ServerChoice::Roblox, 30));
    s.save_settings(&settings).unwrap();
    assert!(fs::read_to_string(&s.settings_path).unwrap().contains("FutureOption"));
}

// ---------- Налаштування Roblox ----------

#[test]
fn fps_changes_only_its_own_value_in_newest_file() {
    let dir = folder();
    let xml = "<roblox>\n\t<Item><Properties>\n\t\t<int name=\"FramerateCap\">60</int>\n\t\t<int name=\"Other\">7</int></Properties></Item>\n</roblox>";
    for v in [9, 13] {
        fs::write(dir.path().join(format!("GlobalBasicSettings_{v}.xml")), xml).unwrap();
    }
    fs::write(dir.path().join("GlobalBasicSettings_13_Studio.xml"), xml).unwrap();
    let file = roblox_settings::find_file(dir.path()).unwrap();
    assert!(file.ends_with("GlobalBasicSettings_13.xml"));
    let values = roblox_settings::values(&AppSettings { fps_cap: 30, volume: 5, ..AppSettings::default() }, 1);
    assert_eq!(values["MasterVolume"], "0.05");
    assert_eq!(roblox_settings::apply(&file, &values).unwrap(), 1);
    assert_eq!(fs::read_to_string(&file).unwrap(), xml.replace("60", "30"));
    assert!(roblox_settings::values(&AppSettings::default(), 1).is_empty());
}

#[test]
fn roblox_start_window_is_changed_and_put_back() {
    let dir = folder();
    let file = dir.path().join("s.xml");
    let xml = "\u{feff}<?xml version=\"1.0\"?>\r\n<!-- <bool name=\"Fullscreen\">x</bool> -->\r\n<roblox a='>'>\n\t<Item><Properties>\n\t\t<bool name=\"Fullscreen\">true</bool>\n\t\t<string name=\"Text\"><![CDATA[<b>&]]></string><Empty/>\n\t\t<Vector2 name=\"StartScreenSize\">\n\t\t\t<X>1280</X>\n\t\t\t<Y>720</Y>\n\t\t</Vector2>\n\t\t<Vector2 name=\"Other\"><X>1</X><Y>2</Y></Vector2></Properties></Item>\n</roblox>";
    fs::write(&file, xml).unwrap();
    let mut s = AppSettings {
        layout: LayoutOptions { width: 480, height: 320, ..LayoutOptions::default() },
        roblox_window: roblox_settings::read_window(&file).unwrap(),
        ..AppSettings::default()
    };
    assert_eq!(roblox_settings::apply(&file, &roblox_settings::values(&s, 1)).unwrap(), 3);
    assert_eq!(fs::read_to_string(&file).unwrap(), xml.replace("true", "false").replace("1280", "480").replace("720", "320"));
    s.layout = LayoutOptions::default();
    roblox_settings::apply(&file, &roblox_settings::values(&s, 1)).unwrap();
    assert_eq!(fs::read_to_string(&file).unwrap(), xml);
}

#[test]
fn broken_roblox_settings_are_left_alone() {
    let dir = folder();
    let file = dir.path().join("s.xml");
    let values = roblox_settings::values(&AppSettings { fps_cap: 30, ..AppSettings::default() }, 1);
    for broken in ["<a><int name=\"FramerateCap\">60</int>", "<a><int name=\"FramerateCap\">60</b></a>", "<a", "<a><!-- </a>"] {
        fs::write(&file, broken).unwrap();
        assert!(roblox_settings::apply(&file, &values).is_err(), "{broken}");
        assert_eq!(fs::read_to_string(&file).unwrap(), broken);
    }
}

// ---------- Графіка ----------

#[test]
fn graphics_touch_only_own_keys_and_can_be_undone() {
    let dir = folder();
    let file = dir.path().join("ClientSettings/ClientAppSettings.json");
    let none = GraphicsOptions::default();
    let read = || fs::read_to_string(&file).unwrap();
    assert!(!none.write(dir.path()).unwrap() && !file.exists());
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, r#"{"FFlagSomeoneElse":"True"}"#).unwrap();
    let low = GraphicsOptions::ready()[2].1;
    assert!(low.write(dir.path()).unwrap());
    assert!(!low.write(dir.path()).unwrap());
    assert!(read().contains("DFIntDebugFRMQualityLevelOverride") && read().contains("FFlagSomeoneElse"));
    assert!(none.write(dir.path()).unwrap());
    assert!(!read().contains("FRM") && read().contains("FFlagSomeoneElse"));
    fs::write(&file, "{broken").unwrap();
    assert!(!low.write(dir.path()).unwrap());
    assert_eq!(read(), "{broken");
    fs::remove_file(&file).unwrap();
    assert!(low.write(dir.path()).unwrap() && none.write(dir.path()).unwrap());
    assert!(!file.exists());
}

// ---------- Де лежить Roblox ----------

#[test]
fn launcher_is_recognised() {
    for (command, path, name) in [
        (r#""C:\Users\a b\Voidstrap\Voidstrap.exe" -player "%1""#, Some(r"C:\Users\a b\Voidstrap\Voidstrap.exe"), Some("Voidstrap")),
        (r"C:\Roblox\RobloxPlayerBeta.exe %1", Some(r"C:\Roblox\RobloxPlayerBeta.exe"), None),
        ("", None, None),
    ] {
        assert_eq!(client_finder::handler_path(command), path);
        assert_eq!(path.and_then(client_finder::launcher), name);
    }
}

#[test]
fn newest_client_wins_and_equal_versions_keep_order() {
    let root = folder();
    let client = |app: &str, v: &str| -> PathBuf {
        let dir = root.path().join(app).join("Versions").join(v);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(client_finder::CLIENT_EXE), v).unwrap();
        dir.join(client_finder::CLIENT_EXE)
    };
    let folders = ["Roblox", "none", "Voidstrap"].map(|f| root.path().join(f));
    let newest = || client_finder::newest(folders.iter().map(PathBuf::as_path), |f| fs::read_to_string(f).unwrap()).unwrap();
    let official = client("Roblox", "1.0");
    client("Voidstrap", "1.0");
    assert_eq!(newest(), official);
    let newer = client("Voidstrap", "2.0");
    assert_eq!(newest(), newer);
}

// ---------- Журнал клієнта ----------

const JOIN: &str = "2026-12-25T10:00:01.000Z,1.0,1a2b,6 [FLog::Output] ! Joining game '11111111-2222-3333-4444-555555555555' place 5 at 10.0.0.1";
const OTHER: &str = "2026-12-25T10:09:01.000Z,1.0,1a2b,6 [FLog::Output] ! Joining game '11111111-2222-3333-4444-666666666666' place 77 at 10.0.0.1";
const USER: &str = "x [FLog::GameJoinLoadTime] Report game_join_loadtime: placeid:5, universeid:9, userid:42, sid:1";
const OWN: &str = "x [FLog::Network] Sending disconnect with reason: 285";
const KICK: &str = "x [FLog::Network] Sending Disconnect with reason: 267";
const MENU: &str = "x [FLog::SingleSurfaceApp] leaveUGCGameInternal";
const TELEPORT: &str = "x [FLog::UgcExperienceController] UgcExperienceController: doTeleport: joinScriptUrl";

fn log(lines: &[&str]) -> ClientLog {
    let mut log = ClientLog::default();
    lines.iter().for_each(|l| log.read(l));
    log
}

#[test]
fn own_exit_is_menu() {
    for lines in [&[JOIN, OWN, MENU][..], &[JOIN, MENU], &[JOIN, OWN]] {
        assert!(log(lines).in_menu, "{lines:?}");
    }
}

#[test]
fn kick_silence_and_teleport_are_not_menu() {
    for lines in [&[JOIN, KICK][..], &[JOIN, KICK, MENU], &[JOIN, OWN, KICK], &[JOIN], &[MENU], &[JOIN, TELEPORT, OWN, MENU]] {
        assert!(!log(lines).in_menu, "{lines:?}");
    }
    assert_eq!(log(&[JOIN, TELEPORT, OWN, MENU, OTHER]).place_from_menu, 0);
}

#[test]
fn connection_is_seen_and_forgotten_when_joining_again() {
    for line in ["x [FLog::Network] Replicator created: 1", "x [FLog::Network] serverId: 10.0.0.1|5"] {
        assert!(log(&[JOIN, USER, line]).connected);
        assert!(!log(&[JOIN, line, OTHER]).connected);
    }
    assert!(!log(&[JOIN, USER]).connected);
}

#[test]
fn game_chosen_in_menu_is_remembered_and_kick_there_counts() {
    let log = log(&[USER, JOIN, OWN, MENU, OTHER, KICK]);
    assert_eq!((log.user_id, log.place_from_menu, log.in_menu), (42, 77, false));
}

#[test]
fn log_file_is_found_by_player_and_read_in_parts() {
    let dir = folder();
    let name = |id: &str| dir.path().join(format!("0.700_20261225T100000Z_Player_{id}_last.log"));
    fs::write(name("A"), format!("{JOIN}\r\n{}\r\n", USER.replace("42", "43"))).unwrap();
    fs::write(name("B"), format!("{JOIN}\r\n{USER}\r\n{}", &OWN[..20])).unwrap();
    let (now, hour) = (SystemTime::now(), Duration::from_secs(3600));
    let mut file = ClientLogFile::find(dir.path(), 42, now).unwrap();
    assert!(!file.log.in_menu);
    let text = fs::read_to_string(name("B")).unwrap() + &OWN[20..] + "\r\n";
    fs::write(name("B"), text).unwrap();
    file.update();
    assert!(file.log.in_menu);
    assert!(ClientLogFile::find(dir.path(), 99, now).is_none());
    assert!(ClientLogFile::find(dir.path(), 42, now + hour).is_none());
}

#[test]
fn newest_log_of_the_player_wins() {
    let dir = folder();
    let line = |menu: &str| format!("! Joining game 'a' place 5 at x\n[FLog::GameJoinLoadTime] userid:42,\n{menu}");
    // Назви навмисно не за часом: важить лише те, котрий створено пізніше.
    fs::write(dir.path().join("b_Player_1.log"), line("leaveUGCGameInternal\n")).unwrap();
    std::thread::sleep(Duration::from_millis(30));
    fs::write(dir.path().join("a_Player_2.log"), line("")).unwrap();
    let mut file = ClientLogFile::find(dir.path(), 42, SystemTime::now()).unwrap();
    file.update();
    assert!(!file.log.in_menu);
}

#[test]
fn the_only_log_without_a_player_is_trusted() {
    let dir = folder();
    fs::write(dir.path().join("0.7_Player_A.log"), JOIN).unwrap();
    assert!(ClientLogFile::find(dir.path(), 42, SystemTime::now()).is_some());
    fs::write(dir.path().join("0.7_Player_B.log"), JOIN).unwrap();
    assert!(ClientLogFile::find(dir.path(), 42, SystemTime::now()).is_none());
}

// ---------- Резервна копія ----------

#[test]
fn backup_needs_the_right_password() {
    let mut file = backup::create(&[Account { cookie: Session::new("SECRET"), ..Account::default() }], "correct horse").unwrap();
    assert_eq!(backup::open(&file, "correct horse").unwrap()[0].cookie.get(), "SECRET");
    assert!(backup::open(&file, "wrong horse").is_err());
    *file.last_mut().unwrap() ^= 1;
    assert!(backup::open(&file, "correct horse").is_err());
    assert!(backup::open(&[1, 2, 3], "correct horse").is_err());
}

// ---------- Файли версії на C# ----------

fn data(name: &str) -> Vec<u8> {
    fs::read(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(name)).unwrap()
}

#[test]
fn settings_of_the_csharp_version_are_read_whole() {
    let mut s: AppSettings = serde_json::from_slice(&data("settings.json")).unwrap();
    s.normalize();
    assert!(s.other.is_empty(), "невідомі поля: {:?}", s.other.keys());
    assert_eq!(s.layout.size(), Size::new(480, 320));
    assert_eq!((s.layout.topmost, s.layout.borderless, s.layout.monitor), (true, true, 1));
    assert_eq!((s.server, s.afk_action, s.graphics.api), (ServerChoice::Random, AfkAction::MouseNudge, graphics::GraphicsApi::Vulkan));
    assert_eq!((s.macro_speed, s.recent[0].name.as_str(), s.roblox_window["Fullscreen"].as_str()), (1.5, "Бій «Арена»", "true"));
    let p = &s.presets[0];
    assert_eq!((p.accounts.as_slice(), p.windows[&7000000001], p.servers[&7000000002].place_id), (&[7000000001, 7000000002][..], WindowPlace::new(1, 2, 3, 4), 5));
    assert_eq!(p.saved.unwrap().to_rfc3339(), "2026-12-26T12:00:00.123456700+02:00");
    assert_eq!((s.macros[0].steps.len(), s.macros[0].steps[1].x), (2, 0.25));
    // Записане назад має ті самі поля, що й у C#.
    let (ours, theirs): (serde_json::Value, serde_json::Value) = (serde_json::to_value(&s).unwrap(), serde_json::from_slice(&data("settings.json")).unwrap());
    let keys = |v: &serde_json::Value| v.as_object().unwrap().keys().cloned().collect::<std::collections::BTreeSet<_>>();
    // Нові можливості версії на Rust: C# таких полів не читає й не псує.
    let new = ["BackgroundFps", "ClientMb", "Feather", "Language", "MainAccount", "OwnTheme", "PauseWhenFull", "RobloxFps", "Tray", "TrayTold", "UpdateFrom"].map(String::from);
    assert_eq!(keys(&ours), &keys(&theirs) | &new.into());
    for nested in ["Layout", "Graphics"] {
        assert_eq!(ours[nested], theirs[nested], "{nested}");
    }
    assert_eq!(keys(&ours["Presets"][0]), keys(&theirs["Presets"][0]));
    assert_eq!(ours["Recent"], theirs["Recent"]);
    assert_eq!(s.macros, serde_json::from_value::<Vec<macros::Macro>>(theirs["Macros"].clone()).unwrap());
}

#[test]
fn backup_of_the_csharp_version_opens() {
    let accounts = backup::open(&data("accounts.bak"), "спільний пароль").unwrap();
    let a = &accounts[0];
    assert_eq!((a.user_id, a.username.as_str(), a.alias.as_str(), a.cookie.get().as_str()), (7000000001, "player_one", "Перший", "SECRET"));
    assert_eq!((a.window, a.sized_window, a.pin_window, a.tracker_id.as_str()), (Some(WindowPlace::new(1, 2, 3, 4)), None, true, "123456654321"));
    assert_eq!(a.last_used.unwrap().timestamp(), 1_798_279_200);
}

/// Записує те саме, що прочитав, щоб версія на C# могла перевірити: `RBX_OUT=тека cargo test -- --ignored`.
#[test]
#[ignore]
fn write_files_for_the_csharp_version() {
    let out = PathBuf::from(std::env::var("RBX_OUT").unwrap());
    let s: AppSettings = serde_json::from_slice(&data("settings.json")).unwrap();
    fs::write(out.join("settings.json"), serde_json::to_vec_pretty(&s).unwrap()).unwrap();
    let accounts = backup::open(&data("accounts.bak"), "спільний пароль").unwrap();
    fs::write(out.join("accounts.bak"), backup::create(&accounts, "спільний пароль").unwrap()).unwrap();
}
