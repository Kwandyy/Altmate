use crate::text::{is_roblox, Url};

/// Куди саме заходить акаунт.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LaunchTarget {
    /// Будь-який сервер гри (вибирає Roblox).
    Place(i64),
    /// Конкретний публічний сервер.
    Server(ServerRef),
    /// Приватний сервер за посиланням.
    PrivateServer { place: i64, link: String },
    /// Нове коротке посилання roblox.com/share; у гру його перетворює лише Roblox.
    ShareLink(String),
    /// Сервер, на якому зараз грає інший гравець.
    FollowUser(i64),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerRef {
    pub place: i64,
    pub job: String,
}

impl LaunchTarget {
    pub fn server(place: i64, job: impl Into<String>) -> Self {
        Self::Server(ServerRef { place, job: job.into() })
    }

    /// Розбирає поля «Посилання або Place ID» та «Job ID».
    /// Приватне посилання можна вставити в будь-яке з них.
    pub fn parse(place: &str, job: &str) -> Option<Self> {
        let (place, job) = (place.trim(), job.trim());
        if let Some(t @ (Self::PrivateServer { .. } | Self::ShareLink(_))) = parse_link(job) {
            return Some(t);
        }
        match parse_link(place) {
            // Помилковий Job ID не можна мовчки відкидати: акаунти зайшли б на випадковий сервер.
            Some(Self::Place(id)) if !job.is_empty() => Some(Self::server(id, guid(job)?)),
            other => other,
        }
    }

    pub fn place_id(&self) -> Option<i64> {
        match self {
            Self::Place(place) | Self::PrivateServer { place, .. } => Some(*place),
            Self::Server(s) => Some(s.place),
            _ => None,
        }
    }
}

fn parse_link(text: &str) -> Option<LaunchTarget> {
    if text.is_empty() {
        return None;
    }
    if let Ok(bare) = text.parse::<i64>() {
        return (bare > 0).then_some(LaunchTarget::Place(bare));
    }

    // roblox://placeId=… не є звичайною адресою, тому такі посилання читаємо лише за параметрами.
    let deep = text.get(..9).is_some_and(|p| p.eq_ignore_ascii_case("roblox://"));
    let full = if text.contains("://") { text.to_owned() } else { format!("https://{text}") };
    let mut path = String::new();
    if !deep {
        let url = Url::parse(&full)?;
        let web = url.is_https() || url.scheme.eq_ignore_ascii_case("http");
        if !web || !is_roblox(url.host) {
            return None;
        }
        path = url.path.to_ascii_lowercase();
    }

    if let (false, Some(code)) = (deep, query(text, "code")) {
        if matches!(path.strip_suffix('/').unwrap_or(&path), "/share" | "/share-links") {
            let server = query(text, "type").is_some_and(|t| t.eq_ignore_ascii_case("Server"));
            return server.then(|| LaunchTarget::ShareLink(code.to_owned()));
        }
    }

    let place = game_in(&path).or_else(|| query(text, "placeId")?.parse().ok()).filter(|p| *p > 0)?;
    if let Some(link) = query(text, "privateServerLinkCode").or_else(|| query(text, "linkCode")) {
        return Some(LaunchTarget::PrivateServer { place, link: link.to_owned() });
    }
    let job = query(text, "gameInstanceId").or_else(|| query(text, "gameId")).and_then(guid);
    Some(match job {
        Some(job) => LaunchTarget::server(place, job),
        None => LaunchTarget::Place(place),
    })
}

/// Номер гри з адреси `/games/123/назва`.
fn game_in(path: &str) -> Option<i64> {
    path.match_indices("/games/").find_map(|(at, word)| {
        let rest = &path[at + word.len()..];
        let len = rest.bytes().take_while(u8::is_ascii_digit).count();
        let ends = matches!(rest.as_bytes().get(len), None | Some(b'/'));
        if ends { rest[..len].parse().ok() } else { None }
    })
}

fn query<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let lower = text.to_ascii_lowercase();
    let key = format!("{}=", name.to_ascii_lowercase());
    lower.match_indices(&key).find_map(|(at, _)| {
        if at == 0 || !b"?&/".contains(&text.as_bytes()[at - 1]) {
            return None;
        }
        let rest = &text[at + key.len()..];
        let len = rest.bytes().take_while(|b| b.is_ascii_alphanumeric() || b"_-".contains(b)).count();
        (len > 0).then(|| &rest[..len])
    })
}

/// Job ID у звичному вигляді або нічого, якщо це не він.
pub fn guid(text: &str) -> Option<String> {
    let text = text.trim();
    let inner = [('{', '}'), ('(', ')')].iter().find_map(|(a, b)| text.strip_prefix(*a)?.strip_suffix(*b)).unwrap_or(text);
    let hex: String = match inner.len() {
        32 => inner.to_owned(),
        36 if [8, 13, 18, 23].iter().all(|i| inner.as_bytes()[*i] == b'-') => inner.replace('-', ""),
        _ => return None,
    };
    if hex.len() != 32 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let h = hex.to_ascii_lowercase();
    Some(format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..]))
}

/// Складає адресу roblox-player:, якою сайт Roblox запускає клієнт.
pub mod launch_uri {
    use super::LaunchTarget;
    use crate::text::escape;

    const LAUNCHER: &str = "https://assetgame.roblox.com/game/PlaceLauncher.ashx";

    /// Результат містить одноразовий квиток входу: його не можна показувати чи записувати.
    pub fn build(target: &LaunchTarget, ticket: &str, tracker: &str, now_ms: i64) -> String {
        format!(
            "roblox-player:1+launchmode:play+gameinfo:{}+launchtime:{now_ms}+placelauncherurl:{}+browsertrackerid:{tracker}+robloxLocale:en_us+gameLocale:en_us+channel:+LaunchExp:InApp",
            escape(ticket),
            escape(&place_launcher(target, tracker)),
        )
    }

    /// Запуск на головну сторінку Roblox, без гри.
    pub fn build_home(ticket: &str, tracker: &str, now_ms: i64) -> String {
        format!(
            "roblox-player:1+launchmode:app+gameinfo:{}+launchtime:{now_ms}+browsertrackerid:{tracker}+robloxLocale:en_us+gameLocale:en_us",
            escape(ticket)
        )
    }

    pub fn place_launcher(target: &LaunchTarget, tracker: &str) -> String {
        let head = |request: &str| format!("{LAUNCHER}?request={request}&browserTrackerId={tracker}");
        match target {
            LaunchTarget::Place(place) => format!("{}&placeId={place}&isPlayTogetherGame=false", head("RequestGame")),
            LaunchTarget::Server(s) => format!("{}&placeId={}&gameId={}&isPlayTogetherGame=false", head("RequestGameJob"), s.place, escape(&s.job)),
            LaunchTarget::PrivateServer { place, link } => format!("{}&placeId={place}&linkCode={}", head("RequestPrivateGame"), escape(link)),
            LaunchTarget::FollowUser(user) => format!("{}&userId={user}", head("RequestFollowUser")),
            // Черга запуску завжди спершу розкриває коротке посилання.
            LaunchTarget::ShareLink(_) => unreachable!("a short link must be opened first"),
        }
    }
}
