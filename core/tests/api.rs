use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use rbx_core::api::{PlaceInfo, Request, Response, ServerInfo, Transport, TransportError};
use rbx_core::target::ServerRef;
use rbx_core::{Account, ApiError, Cancel, LaunchTarget, RobloxApi, Session};

type Reply = Box<dyn Fn(&Request, usize) -> Response + Send + Sync>;

struct Seen {
    url: String,
    headers: Vec<(&'static str, String)>,
    body: String,
}

struct Server {
    seen: Mutex<Vec<Seen>>,
    reply: Reply,
}

impl Transport for Server {
    fn send(&self, r: &Request) -> Result<Response, TransportError> {
        let mut seen = self.seen.lock().unwrap();
        let body = r.body.clone().map(|b| String::from_utf8(b).unwrap()).unwrap_or_default();
        seen.push(Seen { url: r.url.clone(), headers: r.headers.clone(), body });
        let n = seen.len();
        drop(seen);
        Ok((self.reply)(r, n))
    }
}

impl Server {
    fn new(reply: impl Fn(&Request, usize) -> Response + Send + Sync + 'static) -> Arc<Self> {
        Arc::new(Self { seen: Mutex::default(), reply: Box::new(reply) })
    }
    fn api(self: &Arc<Self>) -> RobloxApi {
        RobloxApi::new(self.clone(), |_| {})
    }
    fn count(&self) -> usize {
        self.seen.lock().unwrap().len()
    }
    fn header(&self, i: usize, name: &str) -> Option<String> {
        self.seen.lock().unwrap()[i].headers.iter().find(|(n, _)| *n == name).map(|(_, v)| v.clone())
    }
    fn body(&self, i: usize) -> String {
        self.seen.lock().unwrap()[i].body.clone()
    }
}

fn json(body: &str) -> Response {
    status(200, body, &[])
}
fn status(status: u16, body: &str, headers: &[(&str, &str)]) -> Response {
    Response { status, body: body.as_bytes().to_vec(), headers: headers.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect() }
}
fn account(cookie: &str) -> Account {
    Account { user_id: 1, cookie: Session::new(cookie), ..Account::default() }
}

#[test]
fn ticket_repeats_with_csrf_token() {
    let s = Server::new(|_, n| if n == 1 { status(403, "", &[("x-csrf-token", "TOK")]) } else { status(200, "", &[("RBX-Authentication-Ticket", "TICKET")]) });
    assert_eq!(s.api().ticket(&account("C")).unwrap(), "TICKET");
    assert_eq!(s.header(1, "x-csrf-token").unwrap(), "TOK");
    assert_eq!(s.header(1, "Cookie").unwrap(), ".ROBLOSECURITY=C");
}

#[test]
fn expired_session_is_recognised() {
    assert_eq!(Server::new(|_, _| status(401, "", &[])).api().ticket(&account("C")), Err(ApiError::SessionExpired));
}

#[test]
fn repeated_403_does_not_loop() {
    let s = Server::new(|_, _| status(403, "", &[("x-csrf-token", "T")]));
    assert!(matches!(s.api().ticket(&account("C")), Err(ApiError::Other(_))));
    assert_eq!(s.count(), 2);
}

#[test]
fn rate_limit_is_waited_out_once() {
    rbx_core::lang::set("uk");
    let s = Server::new(|_, _| status(429, "", &[("Retry-After", "0")]));
    let e = s.api().ticket(&account("C")).unwrap_err();
    assert!(e.to_string().starts_with("Забагато запитів"), "{e}");
    assert_eq!(s.count(), 2);
}

#[test]
fn stop_button_ends_the_waiting() {
    let cancel = Cancel::new();
    let (stop, s) = (cancel.clone(), Server::new(|_, _| status(429, "", &[("Retry-After", "30")])));
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(50));
        stop.cancel();
    });
    let started = std::time::Instant::now();
    assert_eq!(s.api().with_cancel(&cancel).ticket(&account("C")), Err(ApiError::Cancelled));
    assert!(started.elapsed().as_secs() < 5);
    assert_eq!(s.count(), 1);
}

#[test]
fn renewed_session_is_kept_but_deletion_is_not() {
    let fresh = "x".repeat(200);
    let cookie = format!(".ROBLOSECURITY={fresh}; path=/");
    let s = Server::new(move |_, n| status(200, "", &[("Set-Cookie", if n == 1 { &cookie } else { ".ROBLOSECURITY=; path=/" })]));
    let saved = Arc::new(AtomicUsize::new(0));
    let count = saved.clone();
    let api = RobloxApi::new(s, move |id| {
        assert_eq!(id, 1);
        count.fetch_add(1, Ordering::SeqCst);
    });
    let account = account("old");
    let copy = account.clone();
    for _ in 0..2 {
        assert!(api.ticket(&account).is_err());
    }
    assert_eq!(copy.cookie.get(), fresh); // копії акаунта бачать нову сесію
    assert_eq!(saved.load(Ordering::SeqCst), 1);
}

#[test]
fn presence() {
    for (kind, root, found) in [
        (2, 50, true),   // підмісце тієї самої гри
        (2, 999, false), // інша гра
        (1, 50, false),  // на сайті, а не в грі
    ] {
        let body = format!(r#"{{"userPresences":[{{"userId":1,"userPresenceType":{kind},"placeId":51,"rootPlaceId":{root},"gameId":"J"}}]}}"#);
        let server = Server::new(move |_, _| json(&body)).api().current_server(&account("C"), 50).unwrap();
        assert_eq!(server, found.then(|| ServerRef { place: 51, job: "J".into() }), "{kind} {root}");
    }
}

#[test]
fn statuses_are_read_by_player() {
    rbx_core::lang::set("uk");
    let s = Server::new(|_, _| json(r#"{"userPresences":[{"userId":1,"userPresenceType":2,"placeId":5,"gameId":"J","lastLocation":"Гра"},{"userId":2,"userPresenceType":0,"placeId":null}]}"#));
    let all = s.api().statuses(&account("C"), &[1, 2]).unwrap();
    assert_eq!((all[&1].text(), all[&1].place_id, all[&1].game.as_str()), ("у грі", 5, "Гра"));
    assert_eq!((all[&2].text(), all[&2].place_id), ("не в мережі", 0));
}

#[test]
fn share_link_resolves() {
    let server = |state: &str| {
        let body = format!(r#"{{"privateServerInviteData":{{"status":"{state}","placeId":9,"linkCode":"L"}}}}"#);
        Server::new(move |_, _| json(&body)).api().resolve_share(&account("C"), "c")
    };
    assert_eq!(server("Valid"), Ok(LaunchTarget::PrivateServer { place: 9, link: "L".into() }));
    assert!(server("Expired").is_err());
}

#[test]
fn outfit_is_worn_and_missing_items_are_counted() {
    let s = Server::new(|r, _| {
        json(if r.url.ends_with("/details") {
            r#"{"playerAvatarType":"R15","scale":{"height":1},"bodyColors":{"headColorId":1},"assets":[{"id":10},{"id":11}]}"#
        } else if r.url.ends_with("set-wearing-assets") {
            r#"{"invalidAssetIds":[11]}"#
        } else {
            "{}"
        })
    });
    assert_eq!(s.api().wear_outfit(&account("C"), 7), Ok(1));
    assert_eq!(s.count(), 5);
    assert_eq!(s.header(0, "Cookie"), None); // чужий образ читаємо без своєї сесії
    assert!(s.body(4).contains(r#""id":10"#));
}

#[test]
fn images_come_only_from_roblox_and_without_session() {
    let s = Server::new(|_, _| Response { status: 200, body: vec![1, 2], ..Response::default() });
    let api = s.api();
    assert_eq!(api.image("https://evil.example/a.png"), None);
    assert_eq!(api.image("http://tr.rbxcdn.com/a.png"), None);
    assert_eq!(api.image("https://tr.rbxcdn.com/a.png"), Some(vec![1, 2]));
    assert_eq!((s.count(), s.header(0, "Cookie")), (1, None));
}

#[test]
fn places_follow_pages() {
    let s = Server::new(|r, _| {
        json(if r.url.starts_with("https://apis.roblox.com") {
            r#"{"universeId":9}"#
        } else if r.url.ends_with("cursor=") {
            r#"{"nextPageCursor":"n","data":[{"id":1,"name":"A"}]}"#
        } else {
            r#"{"data":[{"id":2,"name":"B"}]}"#
        })
    });
    let place = |id, name: &str| PlaceInfo { place_id: id, name: name.into() };
    assert_eq!(s.api().places(5), Ok(vec![place(1, "A"), place(2, "B")]));
}

#[test]
fn servers_tolerate_missing_and_fractional_numbers() {
    let s = Server::new(|_, _| json(r#"{"nextPageCursor":null,"data":[{"id":"a","playing":3,"maxPlayers":10,"ping":45.7,"fps":59.9},{"id":"b","maxPlayers":10}]}"#));
    let (servers, next) = s.api().servers(1, "").unwrap();
    let info = |job: &str, playing, ping, fps| ServerInfo { job: job.into(), playing, max_players: 10, ping, fps };
    assert_eq!(servers, [info("a", 3, 45, 60), info("b", 0, 0, 0)]);
    assert_eq!(next, None);
}

#[test]
fn found_games_are_not_repeated() {
    let s = Server::new(|_, _| json(r#"{"nextPageToken":"p","searchResults":[{"contents":[{"rootPlaceId":5,"name":"A","totalUpVotes":3,"totalDownVotes":1,"playerCount":7}]},{"contents":[{"rootPlaceId":5},{"rootPlaceId":0},{"rootPlaceId":6,"name":"B"}]}]}"#));
    let (games, next) = s.api().search_games("бій", "").unwrap();
    assert_eq!(games.iter().map(|g| (g.place_id, g.rating, g.playing)).collect::<Vec<_>>(), [(5, Some(75), 7), (6, None, 0)]);
    assert_eq!(next.as_deref(), Some("p"));
    assert!(s.seen.lock().unwrap()[0].url.contains("searchQuery=%D0%B1%D1%96%D0%B9&"));
}

// ---------- Керування власним акаунтом ----------

#[test]
fn password_change_keeps_the_new_session() {
    let fresh = "n".repeat(150);
    let cookie = format!(".ROBLOSECURITY={fresh}; path=/");
    let s = Server::new(move |_, _| status(200, "{}", &[("Set-Cookie", &cookie)]));
    let a = account("old");
    s.api().change_password(&a, "a", "b").unwrap();
    assert_eq!(a.cookie.get(), fresh);
    assert_eq!(s.body(0), r#"{"currentPassword":"a","newPassword":"b"}"#);
}

#[test]
fn challenge_sends_person_to_the_site() {
    rbx_core::lang::set("uk");
    let s = Server::new(|_, _| status(403, "{}", &[("rblx-challenge-id", "x"), ("x-csrf-token", "t")]));
    assert!(s.api().request_friend(&account("C"), 5).unwrap_err().to_string().contains("сайті"));
    assert_eq!(s.count(), 1);
}

#[test]
fn refusal_shows_roblox_reason() {
    rbx_core::lang::set("uk");
    let s = Server::new(|_, _| status(400, r#"{"errors":[{"code":1,"message":"Name taken"}]}"#, &[]));
    let e = s.api().set_display_name(&account("C"), "x").unwrap_err();
    assert_eq!(e.to_string(), "Roblox відхилив запит: Name taken (код 400).");
}

#[test]
fn privacy_reads_options_and_ignores_other_settings() {
    let s = Server::new(|_, _| json(r#"{"whoCanJoinMeInExperiences":{"currentValue":"Friends","options":[{"option":{"optionValue":"All"}},{"option":{"optionValue":"Friends"}}]},"themeType":{"currentValue":"Dark","options":[{"option":{"optionValue":"Dark"}}]},"whoCanX":"odd"}"#));
    let settings = s.api().privacy(&account("C")).unwrap();
    assert_eq!(settings.len(), 1);
    assert_eq!((settings[0].current.as_str(), &settings[0].options[..]), ("Friends", &["All".to_owned(), "Friends".to_owned()][..]));
}
