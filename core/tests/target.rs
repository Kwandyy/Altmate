use rbx_core::target::launch_uri;
use rbx_core::LaunchTarget::{self, *};

const JOB: &str = "11111111-2222-3333-4444-555555555555";

fn parse(place: &str) -> Option<LaunchTarget> {
    LaunchTarget::parse(place, "")
}

#[test]
fn place_forms() {
    for text in [
        "5315046213",
        " https://www.roblox.com/games/5315046213/My-Game ",
        "roblox.com/games/5315046213",
        "https://www.roblox.com/uk/games/5315046213/Game?x=1",
        "roblox://placeId=5315046213",
    ] {
        assert_eq!(parse(text), Some(Place(5315046213)), "{text}");
    }
}

#[test]
fn job_id_selects_server() {
    assert_eq!(LaunchTarget::parse("5", JOB), Some(LaunchTarget::server(5, JOB)));
    assert_eq!(LaunchTarget::parse("5", &format!("{{{}}}", JOB.to_uppercase())), Some(LaunchTarget::server(5, JOB)));
    assert_eq!(LaunchTarget::parse("5", &JOB.replace('-', "")), Some(LaunchTarget::server(5, JOB)));
}

#[test]
fn bad_job_id_is_rejected() {
    assert_eq!(LaunchTarget::parse("5", "abc"), None);
    assert_eq!(LaunchTarget::parse("5", &"ї".repeat(18)), None);
}

#[test]
fn link_with_a_server_opens_that_server() {
    assert_eq!(parse(&format!("https://www.roblox.com/games/77/G?gameInstanceId={JOB}")), Some(LaunchTarget::server(77, JOB)));
    assert_eq!(parse(&format!("roblox://placeId=77&gameId={JOB}")), Some(LaunchTarget::server(77, JOB)));
}

#[test]
fn private_link_works_in_either_field() {
    let link = "https://www.roblox.com/games/77/Game?privateServerLinkCode=123_ab-c";
    let server = Some(PrivateServer { place: 77, link: "123_ab-c".into() });
    assert_eq!(parse(link), server);
    assert_eq!(LaunchTarget::parse("5", link), server);
}

#[test]
fn share_link() {
    for text in ["https://www.roblox.com/share?code=abc123&type=Server", "https://www.roblox.com/share-links/?type=server&code=abc123"] {
        assert_eq!(parse(text), Some(ShareLink("abc123".into())), "{text}");
    }
}

#[test]
fn rejected() {
    for text in [
        "",
        "0",
        "-5",
        "привіт",
        "https://roblox.com.evil.example/games/5/x",
        "https://evilroblox.com/games/5/x",
        "https://roblox.com@evil.example/games/5/x",
        "ftp://www.roblox.com/games/5/x",
        "https://www.roblox.com/share?code=abc&type=ExperienceDetails",
        "https://www.roblox.com/games/99999999999999999999999/x",
    ] {
        assert_eq!(parse(text), None, "{text}");
    }
}

#[test]
fn nested_address_is_escaped() {
    let uri = launch_uri::build(&PrivateServer { place: 7, link: "code".into() }, "T+1", "99", 1234);
    assert!(uri.starts_with("roblox-player:1+launchmode:play+gameinfo:T%2B1+launchtime:1234+placelauncherurl:https%3A%2F%2F"), "{uri}");
    assert!(uri.ends_with("+browsertrackerid:99+robloxLocale:en_us+gameLocale:en_us+channel:+LaunchExp:InApp"), "{uri}");
    assert!(uri.contains("request%3DRequestPrivateGame"), "{uri}");
    assert!(uri.contains("placeId%3D7%26linkCode%3Dcode"), "{uri}");
}
