use crate::tr;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, FixedOffset};
use serde_json::{json, Map, Value};

use crate::cancel::{Cancel, Cancelled};
use crate::models::Account;
use crate::target::{LaunchTarget, ServerRef};
use crate::text::{escape, is_roblox, Url};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApiError {
    SessionExpired,
    Cancelled,
    Other(String),
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(match self {
            Self::SessionExpired => crate::lang::tr(crate::states::SESSION_ENDED),
            Self::Cancelled => tr!("Stopped."),
            Self::Other(text) => text,
        })
    }
}
impl std::error::Error for ApiError {}
impl From<&str> for ApiError {
    fn from(text: &str) -> Self {
        Self::Other(text.into())
    }
}
impl From<String> for ApiError {
    fn from(text: String) -> Self {
        Self::Other(text)
    }
}
impl From<Cancelled> for ApiError {
    fn from(_: Cancelled) -> Self {
        Self::Cancelled
    }
}

pub type Result<T> = std::result::Result<T, ApiError>;

// ---------- Мережа ----------

pub struct Request {
    pub method: &'static str,
    pub url: String,
    pub headers: Vec<(&'static str, String)>,
    pub body: Option<Vec<u8>>,
}

#[derive(Clone, Debug, Default)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl Response {
    pub fn is_success(&self) -> bool {
        (200..300).contains(&self.status)
    }
    pub fn headers<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        self.headers.iter().filter(move |(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, v)| n.eq_ignore_ascii_case(name) && !v.is_empty()).map(|(_, v)| v.as_str())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportError {
    Offline,
    Timeout,
}

/// Хто насправді ходить у мережу: у програмі це Windows, у тестах підставний сервер.
pub trait Transport: Send + Sync {
    fn send(&self, request: &Request) -> std::result::Result<Response, TransportError>;
}

// ---------- Що повертає Roblox ----------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RobloxUser {
    pub id: i64,
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ServerInfo {
    pub job: String,
    pub playing: i32,
    pub max_players: i32,
    pub ping: i32,
    pub fps: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaceInfo {
    pub place_id: i64,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutfitInfo {
    pub id: i64,
    pub name: String,
}

#[derive(Clone, Debug)]
pub struct Profile {
    pub display_name: String,
    pub created: Option<DateTime<FixedOffset>>,
    pub friends: i64,
    pub robux: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlayerStatus {
    pub kind: i64,
    pub place_id: i64,
    pub job: String,
    pub game: String,
}

impl PlayerStatus {
    pub const IN_GAME: i64 = 2;

    pub fn text(&self) -> &'static str {
        match self.kind {
            2 => tr!("in game"),
            1 => tr!("on the website"),
            3 => tr!("in Studio"),
            _ => tr!("offline"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrivacySetting {
    pub name: String,
    pub current: String,
    pub options: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GameInfo {
    pub place_id: i64,
    pub name: String,
    pub rating: Option<i32>,
    pub playing: i64,
}

#[derive(Clone, Debug)]
pub struct GameSection {
    pub title: String,
    pub games: Vec<GameInfo>,
}

// ---------- Запити ----------

const COOKIE: &str = ".ROBLOSECURITY";
const USERS: &str = "https://users.roblox.com/v1/users";
const FRIENDS: &str = "https://friends.roblox.com/v1/users";
const PRESENCE: &str = "https://presence.roblox.com/v1/presence/users";
const APIS: &str = "https://apis.roblox.com";

/// Усі методи чекають відповіді, тому викликати їх треба не з потоку вікна.
#[derive(Clone)]
pub struct RobloxApi {
    transport: Arc<dyn Transport>,
    renewed: Arc<dyn Fn(i64) + Send + Sync>,
    search_session: String,
    cancel: Cancel,
}

impl RobloxApi {
    /// `renewed`: Roblox видав акаунту нову сесію, її треба зберегти.
    pub fn new(transport: Arc<dyn Transport>, renewed: impl Fn(i64) + Send + Sync + 'static) -> Self {
        let part = |bits: u32| fastrand::u64(0..1 << bits);
        let search_session = format!("{:08x}-{:04x}-4{:03x}-a{:03x}-{:012x}", part(32), part(16), part(12), part(12), part(48));
        Self { transport, renewed: Arc::new(renewed), search_session, cancel: Cancel::new() }
    }

    /// Той самий доступ, але запити припиняються разом із дією.
    pub fn with_cancel(&self, cancel: &Cancel) -> Self {
        Self { cancel: cancel.clone(), ..self.clone() }
    }

    /// Кому належить сесія, щойно отримана з вікна входу.
    pub fn user(&self, account: &Account) -> Result<RobloxUser> {
        let user = self.get(&format!("{USERS}/authenticated"), Some(account))?;
        match number(&user, "id") {
            0 => Err(tr!("Roblox sent an unexpected answer.").into()),
            id => Ok(RobloxUser { id, name: text(&user, "name") }),
        }
    }

    pub fn check_session(&self, account: &Account) -> Result<()> {
        self.get(&format!("{USERS}/authenticated"), Some(account)).map(drop)
    }

    pub fn ticket(&self, account: &Account) -> Result<String> {
        let response = self.send_raw("POST", "https://auth.roblox.com/v1/authentication-ticket/", Some(account), Some(&json!({})))?;
        response.header("rbx-authentication-ticket").map(str::to_owned).ok_or_else(|| tr!("Roblox did not give permission to launch. Try again in a minute.").into())
    }

    pub fn current_server(&self, account: &Account, place: i64) -> Result<Option<ServerRef>> {
        let doc = self.post(PRESENCE, Some(account), &json!({ "userIds": [account.user_id] }))?;
        let server = |p: &Value| {
            let own = number(p, "userId") == account.user_id && number(p, "userPresenceType") == PlayerStatus::IN_GAME;
            let (now, job) = (number(p, "placeId"), text(p, "gameId"));
            // Гра може складатися з кількох місць; Job ID дійсний лише разом зі своїм placeId.
            (own && now > 0 && (now == place || number(p, "rootPlaceId") == place) && !job.is_empty()).then_some(ServerRef { place: now, job })
        };
        Ok(array(&doc, "userPresences").iter().find_map(server))
    }

    /// Усі місця, з яких складається гра.
    pub fn places(&self, place: i64) -> Result<Vec<PlaceInfo>> {
        let universe = self.universe(place)?.ok_or(tr!("Game not found."))?;
        let (mut result, mut cursor) = (vec![], String::new());
        loop {
            let doc = self.get(&format!("https://develop.roblox.com/v1/universes/{universe}/places?sortOrder=Asc&limit=100&cursor={}", escape(&cursor)), None)?;
            result.extend(array(&doc, "data").iter().map(|p| PlaceInfo { place_id: number(p, "id"), name: text(p, "name") }));
            cursor = text(&doc, "nextPageCursor");
            if cursor.is_empty() || result.len() >= 1000 {
                return Ok(result);
            }
        }
    }

    pub fn outfits(&self, user: i64) -> Result<Vec<OutfitInfo>> {
        let doc = self.get(&format!("https://avatar.roblox.com/v1/users/{user}/outfits?page=1&itemsPerPage=50"), None)?;
        Ok(array(&doc, "data").iter().map(|o| OutfitInfo { id: number(o, "id"), name: text(o, "name") }).collect())
    }

    /// Повертає кількість речей, яких в акаунта немає, тому їх не вдягнено.
    pub fn wear_outfit(&self, account: &Account, outfit: i64) -> Result<usize> {
        let avatar = |path: &str| format!("https://avatar.roblox.com/{path}");
        let o = self.get(&avatar(&format!("v1/outfits/{outfit}/details")), None)?;
        let post = |path: &str, body: &Value| self.send_raw("POST", &avatar(path), Some(account), Some(body)).map(drop);
        let kind = text(&o, "playerAvatarType");
        if !kind.is_empty() {
            post("v1/avatar/set-player-avatar-type", &json!({ "playerAvatarType": kind }))?;
        }
        for (field, path) in [("scale", "v1/avatar/set-scales"), ("bodyColors", "v1/avatar/set-body-colors")] {
            if let Some(value) = o.get(field).filter(|v| v.is_object()) {
                post(path, value)?;
            }
        }
        let worn = self.post(&avatar("v2/avatar/set-wearing-assets"), Some(account), &json!({ "assets": array(&o, "assets") }))?;
        Ok(array(&worn, "invalidAssetIds").len())
    }

    pub fn resolve_share(&self, account: &Account, code: &str) -> Result<LaunchTarget> {
        let doc = self.post(&format!("{APIS}/sharelinks/v1/resolve-link"), Some(account), &json!({ "linkId": code, "linkType": "Server" }))?;
        let invite = doc.get("privateServerInviteData").filter(|d| text(d, "status").eq_ignore_ascii_case("Valid"));
        let server = invite.map(|d| (number(d, "placeId"), text(d, "linkCode"))).filter(|(place, link)| *place > 0 && !link.is_empty());
        let (place, link) = server.ok_or(tr!("The private server link is wrong or no longer works."))?;
        Ok(LaunchTarget::PrivateServer { place, link })
    }

    pub fn find_user(&self, name: &str) -> Result<Option<RobloxUser>> {
        let doc = self.post("https://users.roblox.com/v1/usernames/users", None, &json!({ "usernames": [name], "excludeBannedUsers": true }))?;
        Ok(array(&doc, "data").first().map(|u| RobloxUser { id: number(u, "id"), name: text(u, "name") }))
    }

    /// Сторінка публічних серверів і позначка наступної.
    pub fn servers(&self, place: i64, cursor: &str) -> Result<(Vec<ServerInfo>, Option<String>)> {
        let doc = self.get(&format!("https://games.roblox.com/v1/games/{place}/servers/Public?sortOrder=Asc&limit=100&cursor={}", escape(cursor)), None)?;
        let info = |s: &Value| ServerInfo {
            job: text(s, "id"),
            playing: number(s, "playing") as i32,
            max_players: number(s, "maxPlayers") as i32,
            ping: number(s, "ping") as i32,
            fps: s.get("fps").and_then(Value::as_f64).unwrap_or_default().round() as i32,
        };
        let servers = array(&doc, "data").iter().map(info).filter(|s| !s.job.is_empty()).collect();
        Ok((servers, some_text(&doc, "nextPageCursor")))
    }

    pub fn game_name(&self, place: i64) -> Result<Option<String>> {
        let Some(universe) = self.universe(place)? else { return Ok(None) };
        let games = self.get(&format!("https://games.roblox.com/v1/games?universeIds={universe}"), None)?;
        Ok(array(&games, "data").first().map(|g| text(g, "name")))
    }

    /// Знайдені ігри й позначка наступної сторінки.
    pub fn search_games(&self, query: &str, page: &str) -> Result<(Vec<GameInfo>, Option<String>)> {
        let doc = self.get(
            &format!("{APIS}/search-api/omni-search?searchQuery={}&sessionId={}&pageType=all&pageToken={}", escape(query), self.search_session, escape(page)),
            None,
        )?;
        let games = games(array(&doc, "searchResults").iter().flat_map(|group| array(group, "contents")));
        Ok((games, some_text(&doc, "nextPageToken")))
    }

    /// Добірки з головної сторінки: популярне, нове тощо.
    pub fn sections(&self) -> Result<Vec<GameSection>> {
        let doc = self.get(&format!("{APIS}/explore-api/v1/get-sorts?sessionId={}&device=computer&country=all", self.search_session), None)?;
        let sections = array(&doc, "sorts").iter().map(|s| GameSection { title: text(s, "sortDisplayName"), games: games(array(s, "games")) });
        Ok(sections.filter(|s| !s.games.is_empty()).collect())
    }

    // ---------- Власний акаунт ----------

    pub fn profile(&self, account: &Account) -> Result<Profile> {
        let user = self.get(&format!("{USERS}/{}", account.user_id), None)?;
        let friends = self.get(&format!("{FRIENDS}/{}/friends/count", account.user_id), None)?;
        let money = self.get("https://economy.roblox.com/v1/user/currency", Some(account))?;
        Ok(Profile {
            display_name: text(&user, "displayName"),
            created: DateTime::parse_from_rfc3339(&text(&user, "created")).ok(),
            friends: number(&friends, "count"),
            robux: number(&money, "robux"),
        })
    }

    /// Стан кількох акаунтів одним запитом.
    pub fn statuses(&self, asker: &Account, users: &[i64]) -> Result<HashMap<i64, PlayerStatus>> {
        let doc = self.post(PRESENCE, Some(asker), &json!({ "userIds": &users[..users.len().min(50)] }))?;
        let status = |p: &Value| {
            let status = PlayerStatus { kind: number(p, "userPresenceType"), place_id: number(p, "placeId"), job: text(p, "gameId"), game: text(p, "lastLocation") };
            (number(p, "userId"), status)
        };
        Ok(array(&doc, "userPresences").iter().rev().map(status).collect())
    }

    pub fn change_password(&self, a: &Account, current: &str, next: &str) -> Result<()> {
        self.act("POST", "https://auth.roblox.com/v2/user/passwords/change", a, json!({ "currentPassword": current, "newPassword": next }))
    }
    pub fn sign_out_others(&self, a: &Account) -> Result<()> {
        self.act("POST", "https://auth.roblox.com/v1/logoutfromallsessionsandreauthenticate", a, json!({}))
    }
    pub fn change_email(&self, a: &Account, password: &str, email: &str) -> Result<()> {
        self.act("POST", "https://accountsettings.roblox.com/v1/email", a, json!({ "password": password, "emailAddress": email }))
    }
    pub fn set_display_name(&self, a: &Account, name: &str) -> Result<()> {
        self.act("PATCH", &format!("{USERS}/{}/display-names", a.user_id), a, json!({ "newDisplayName": name }))
    }
    pub fn request_friend(&self, a: &Account, user: i64) -> Result<()> {
        self.act("POST", &format!("{FRIENDS}/{user}/request-friendship"), a, json!({ "friendshipOriginSourceType": 0 }))
    }
    pub fn accept_friend(&self, a: &Account, user: i64) -> Result<()> {
        self.act("POST", &format!("{FRIENDS}/{user}/accept-friend-request"), a, json!({}))
    }
    pub fn set_blocked(&self, a: &Account, user: i64, blocked: bool) -> Result<()> {
        let action = if blocked { "block" } else { "unblock" };
        self.act("POST", &format!("{APIS}/user-blocking-api/v1/users/{user}/{action}-user"), a, json!({}))
    }

    /// Налаштування приватності; назви й варіанти беремо з відповіді Roblox.
    pub fn privacy(&self, a: &Account) -> Result<Vec<PrivacySetting>> {
        let doc = self.get(&format!("{APIS}/user-settings-api/v1/user-settings/settings-and-options"), Some(a))?;
        let option = |o: &Value| text(o.get("option").filter(|i| i.is_object()).unwrap_or(o), "optionValue");
        let settings = doc.as_object().into_iter().flatten().filter(|(name, _)| name.starts_with("whoCan") || name.to_ascii_lowercase().contains("privateserver"));
        Ok(settings
            .map(|(name, value)| PrivacySetting {
                name: name.clone(),
                current: text(value, "currentValue"),
                options: array(value, "options").iter().map(option).filter(|o| !o.is_empty()).collect(),
            })
            .filter(|s| !s.options.is_empty())
            .collect())
    }

    pub fn set_privacy(&self, a: &Account, name: &str, value: &str) -> Result<()> {
        let body = Map::from_iter([(name.to_owned(), Value::from(value))]);
        self.act("POST", &format!("{APIS}/user-settings-api/v1/user-settings"), a, body.into())
    }

    // ---------- Картинки ----------

    pub fn icons(&self, places: &[i64]) -> Result<HashMap<i64, String>> {
        self.thumbnails("places/gameicons?placeIds=", places)
    }
    pub fn avatars(&self, users: &[i64]) -> Result<HashMap<i64, String>> {
        self.thumbnails("users/avatar-headshot?userIds=", users)
    }
    pub fn outfit_images(&self, outfits: &[i64]) -> Result<HashMap<i64, String>> {
        self.thumbnails("users/outfits?userOutfitIds=", outfits)
    }

    fn thumbnails(&self, path: &str, items: &[i64]) -> Result<HashMap<i64, String>> {
        let mut seen = HashSet::new();
        let ids: Vec<String> = items.iter().filter(|i| seen.insert(**i)).take(50).map(i64::to_string).collect();
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let doc = self.get(&format!("https://thumbnails.roblox.com/v1/{path}{}&size=150x150&format=Png", ids.join(",")), None)?;
        let image = |i: &Value| Some((number(i, "targetId"), some_text(i, "imageUrl")?));
        Ok(array(&doc, "data").iter().rev().filter_map(image).collect())
    }

    /// Повертає нічого, якщо картинку не вдалося отримати: без неї програма працює так само.
    pub fn image(&self, url: &str) -> Option<Vec<u8>> {
        let own = Url::parse(url).is_some_and(|u| u.is_https() && u.host.to_ascii_lowercase().ends_with(".rbxcdn.com"));
        if !own || self.cancel.is_cancelled() {
            return None;
        }
        let response = self.transport.send(&Request { method: "GET", url: url.into(), headers: vec![], body: None }).ok()?;
        response.is_success().then_some(response.body)
    }

    // ---------- Надсилання ----------

    fn universe(&self, place: i64) -> Result<Option<i64>> {
        let doc = self.get(&format!("{APIS}/universes/v1/places/{place}/universe"), None)?;
        Ok(Some(number(&doc, "universeId")).filter(|u| *u > 0))
    }

    fn act(&self, method: &'static str, url: &str, account: &Account, body: Value) -> Result<()> {
        self.send_raw(method, url, Some(account), Some(&body)).map(drop)
    }

    fn get(&self, url: &str, account: Option<&Account>) -> Result<Value> {
        parse(&self.send_raw("GET", url, account, None)?)
    }

    fn post(&self, url: &str, account: Option<&Account>, body: &Value) -> Result<Value> {
        parse(&self.send_raw("POST", url, account, Some(body))?)
    }

    fn send_raw(&self, method: &'static str, url: &str, account: Option<&Account>, body: Option<&Value>) -> Result<Response> {
        // Запобіжник: сесія ніколи не має піти на сторонню адресу.
        if !Url::parse(url).is_some_and(|u| u.is_https() && is_roblox(u.host)) {
            return Err(tr!("Requests are allowed only to roblox.com.").into());
        }
        let (mut csrf, mut rate_limited) = (None::<String>, false);
        loop {
            self.cancel.check()?;
            let mut headers = vec![("Referer", "https://www.roblox.com/".to_owned())];
            headers.extend(account.map(|a| ("Cookie", format!("{COOKIE}={}", a.cookie.get()))));
            headers.extend(csrf.clone().map(|token| ("x-csrf-token", token)));
            if body.is_some() {
                headers.push(("Content-Type", "application/json; charset=utf-8".into()));
            }
            let request = Request { method, url: url.into(), headers, body: body.map(|b| b.to_string().into_bytes()) };
            let response = self.transport.send(&request).map_err(|e| match e {
                TransportError::Offline => ApiError::from(tr!("No connection to Roblox. Check your internet.")),
                TransportError::Timeout => ApiError::from(tr!("Roblox did not answer in time.")),
            })?;

            if let Some(account) = account {
                self.renew_session(account, &response);
            }
            if response.is_success() {
                return Ok(response);
            }
            if response.header("rblx-challenge-id").is_some() {
                return Err(tr!("Roblox asks for an extra confirmation (a code or a check). Do this on the website: “Open the website”.").into());
            }
            match (response.status, response.header("x-csrf-token")) {
                // Перший POST Roblox відхиляє й повертає токен, з яким запит треба повторити.
                (403, Some(token)) if csrf.is_none() => csrf = Some(token.into()),
                (429, _) if !rate_limited => {
                    rate_limited = true;
                    let wait = response.header("retry-after").and_then(|s| s.trim().parse().ok()).unwrap_or(10);
                    self.pause(Duration::from_secs(wait).min(Duration::from_secs(30)))?;
                }
                (401, _) if account.is_some() => return Err(ApiError::SessionExpired),
                (429, _) => return Err(tr!("Too many requests. Wait a few minutes or make the pause between launches longer.").into()),
                (code, _) => {
                    let reason = reason(&response).map(|r| format!(": {r}")).unwrap_or_default();
                    return Err(tr!("Roblox refused the request{} (code {}).", reason, code).into());
                }
            }
        }
    }

    fn pause(&self, wait: Duration) -> Result<()> {
        const SLICE: Duration = Duration::from_millis(100);
        let mut left = wait;
        while !left.is_zero() {
            self.cancel.check()?;
            std::thread::sleep(left.min(SLICE));
            left = left.saturating_sub(SLICE);
        }
        Ok(())
    }

    fn renew_session(&self, account: &Account, response: &Response) {
        for cookie in response.headers("Set-Cookie") {
            let Some((name, value)) = cookie.split(';').next().and_then(|c| c.split_once('=')) else { continue };
            // Коротке значення означає видалення.
            if name.trim().eq_ignore_ascii_case(COOKIE) && value.len() >= 100 && value != account.cookie.get() {
                account.cookie.set(value);
                (self.renewed)(account.user_id);
            }
        }
    }
}

fn parse(response: &Response) -> Result<Value> {
    serde_json::from_slice(&response.body).map_err(|_| tr!("Roblox sent an unexpected answer.").into())
}

fn reason(response: &Response) -> Option<String> {
    let doc: Value = serde_json::from_slice(&response.body).ok()?;
    some_text(array(&doc, "errors").first()?, "message")
}

fn games<'a>(items: impl IntoIterator<Item = &'a Value>) -> Vec<GameInfo> {
    let mut seen = HashSet::new();
    let rating = |g: &Value| {
        let (up, down) = (number(g, "totalUpVotes"), number(g, "totalDownVotes"));
        (up + down > 0).then(|| (100 * up / (up + down)) as i32)
    };
    items
        .into_iter()
        .map(|g| GameInfo { place_id: number(g, "rootPlaceId"), name: text(g, "name"), rating: rating(g), playing: number(g, "playerCount") })
        .filter(|g| g.place_id > 0 && seen.insert(g.place_id))
        .collect()
}

fn array<'a>(value: &'a Value, name: &str) -> &'a [Value] {
    value.get(name).and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

fn text(value: &Value, name: &str) -> String {
    value.get(name).and_then(Value::as_str).unwrap_or_default().to_owned()
}

fn some_text(value: &Value, name: &str) -> Option<String> {
    Some(text(value, name)).filter(|t| !t.is_empty())
}

fn number(value: &Value, name: &str) -> i64 {
    value.get(name).and_then(|v| v.as_i64().or_else(|| v.as_f64().map(|f| f as i64))).unwrap_or_default()
}
