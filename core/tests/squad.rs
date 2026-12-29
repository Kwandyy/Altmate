use std::cell::{Cell, RefCell};
use std::collections::{HashSet, VecDeque};
use std::time::Duration;

use rbx_core::api::Result;
use rbx_core::squad::{ClientStarter, LaunchOptions, SquadApi, SquadLauncher};
use rbx_core::target::ServerRef;
use rbx_core::LaunchTarget::{self, *};
use rbx_core::{Account, ApiError, Cancel};

#[derive(Default)]
struct Fake {
    presence: RefCell<VecDeque<Option<ServerRef>>>,
    expired: HashSet<i64>,
    started: RefCell<Vec<String>>,
    waits: RefCell<Vec<Duration>>,
    reported: RefCell<HashSet<i64>>,
    launched: Cell<usize>,
    /// Акаунти, які гравець закрив, і мить, коли він це робить.
    closed: RefCell<HashSet<i64>>,
    on_ticket: Option<fn(&Fake, i64)>,
    on_presence: Option<fn(&Fake, i64)>,
    on_start: Option<fn(&Fake, i64)>,
    /// Скільки перевірок підряд акаунт ще завантажується.
    loading: RefCell<Vec<(i64, usize)>>,
    /// На кого гравець попросив не чекати.
    skipped: RefCell<HashSet<i64>>,
    /// Кому не вистачило пам'яті, і кого через це пропустили.
    no_room: HashSet<i64>,
    asked_for_room: RefCell<Vec<i64>>,
    keep_room_free: bool,
}

impl SquadApi for Fake {
    async fn ticket(&self, a: &Account) -> Result<String> {
        if let Some(act) = self.on_ticket {
            act(self, a.user_id);
        }
        if self.expired.contains(&a.user_id) { Err(ApiError::SessionExpired) } else { Ok(format!("t{}", a.user_id)) }
    }
    async fn current_server(&self, a: &Account, _: i64) -> Result<Option<ServerRef>> {
        if let Some(act) = self.on_presence {
            act(self, a.user_id);
        }
        Ok(self.presence.borrow_mut().pop_front().flatten())
    }
    async fn resolve_share(&self, _: &Account, _: &str) -> Result<LaunchTarget> {
        Ok(PrivateServer { place: 5, link: "resolved".into() })
    }
}

impl ClientStarter for Fake {
    async fn close_existing(&self, _: &Account) {}
    async fn start(&self, a: &Account, _: &LaunchTarget, uri: &str) -> Result<()> {
        self.started.borrow_mut().push(uri.replace("%3D", "=").replace("%26", "&"));
        if let Some(act) = self.on_start {
            act(self, a.user_id);
        }
        Ok(())
    }
    fn is_closed_by_player(&self, a: &Account) -> bool {
        self.closed.borrow().contains(&a.user_id)
    }
    fn is_loading(&self, a: &Account) -> bool {
        match self.loading.borrow_mut().iter_mut().find(|(id, left)| *id == a.user_id && *left > 0) {
            Some((_, left)) => {
                *left -= 1;
                true
            }
            None => false,
        }
    }
    fn is_skipped(&self, a: &Account) -> bool {
        self.skipped.borrow().contains(&a.user_id)
    }
    async fn wait_for_room(&self, a: &Account) -> bool {
        self.asked_for_room.borrow_mut().push(a.user_id);
        !self.no_room.contains(&a.user_id)
    }
}

const DELAY: Duration = Duration::from_secs(8);

fn server(place: i64, job: &str) -> Option<ServerRef> {
    Some(ServerRef { place, job: job.into() })
}

impl Fake {
    fn seen(self, presence: impl IntoIterator<Item = Option<ServerRef>>) -> Self {
        self.presence.borrow_mut().extend(presence);
        self
    }

    fn run(&self, target: LaunchTarget) -> Result<usize> {
        self.run_until(target, &Cancel::new())
    }

    fn run_until(&self, target: LaunchTarget, cancel: &Cancel) -> Result<usize> {
        let four: Vec<_> = (1..=4).map(|i| Account { user_id: i, username: format!("acc{i}"), ..Account::default() }).collect();
        let delay = |d| {
            self.waits.borrow_mut().push(d);
            async {}
        };
        let launcher = SquadLauncher { api: self, starter: self, delay };
        let report = |a: &Account, _, _: &str| {
            self.reported.borrow_mut().insert(a.user_id);
        };
        let options = LaunchOptions { delay: DELAY, same_server: true, wait_for_room: self.keep_room_free };
        futures_lite::future::block_on(launcher.run(&four, target, options, &self.launched, report, cancel)).map(|()| self.launched.get())
    }

    /// Хто й у якому порядку запустився.
    fn who(&self) -> Vec<String> {
        self.started.borrow().iter().map(|s| s.split("gameinfo:").nth(1).unwrap().split('+').next().unwrap().to_owned()).collect()
    }
    fn all_from(&self, skip: usize, text: &str) -> bool {
        self.started.borrow().iter().skip(skip).all(|s| s.contains(text))
    }
}

#[test]
fn others_follow_first_account_to_its_new_server() {
    let f = Fake::default().seen([server(5, "old"), None, server(5, "old"), server(6, "new")]);
    assert_eq!(f.run(Place(5)), Ok(4));
    assert!(f.started.borrow()[0].contains("request=RequestGame&"));
    assert!(f.all_from(1, "placeId=6&gameId=new"));
}

#[test]
fn rejoining_the_same_server_is_eventually_accepted() {
    let f = Fake::default().seen((0..20).map(|_| server(5, "same")));
    assert_eq!(f.run(Place(5)), Ok(4));
    assert!(f.started.borrow()[3].contains("gameId=same"));
}

#[test]
fn unknown_server_stops_instead_of_scattering() {
    let f = Fake::default();
    assert!(matches!(f.run(Place(5)), Err(ApiError::Other(_))));
    assert_eq!((f.started.borrow().len(), f.launched.get()), (1, 1));
}

#[test]
fn expired_first_account_is_skipped() {
    let f = Fake { expired: [1].into(), ..Fake::default() }.seen([None, None, server(5, "J")]);
    assert_eq!(f.run(Place(5)), Ok(3));
    assert_eq!(f.who()[0], "t2");
    assert!(f.started.borrow()[1].contains("gameId=J"));
}

#[test]
fn share_link_is_resolved_once_and_pauses_between_launches() {
    let f = Fake::default();
    assert_eq!(f.run(ShareLink("c".into())), Ok(4));
    assert!(f.all_from(0, "linkCode=resolved"));
    assert_eq!(*f.waits.borrow(), [DELAY; 3]);
}

#[test]
fn next_account_waits_until_the_previous_one_is_in_the_game() {
    let f = Fake { loading: RefCell::new(vec![(2, 3)]), ..Fake::default() };
    assert_eq!(f.run(LaunchTarget::server(5, "J")), Ok(4));
    let poll = Duration::from_secs(2);
    assert_eq!(*f.waits.borrow(), [DELAY, poll, poll, poll, DELAY, DELAY]);
}

#[test]
fn stop_button_ends_the_queue() {
    thread_local!(static STOP: Cancel = Cancel::new());
    let f = Fake { on_start: Some(|_, id| if id == 2 { STOP.with(Cancel::cancel) }), ..Fake::default() };
    assert_eq!(f.run_until(LaunchTarget::server(5, "J"), &STOP.with(Cancel::clone)), Err(ApiError::Cancelled));
    assert_eq!((f.who(), f.launched.get()), (vec!["t1".to_owned(), "t2".to_owned()], 2));
}

// ---------- Гравець закриває акаунт, поки триває запуск ----------

#[test]
fn account_closed_while_waiting_in_the_queue_is_not_launched() {
    let f = Fake { on_start: Some(|f, id| if id == 1 { f.closed.borrow_mut().insert(3); }), ..Fake::default() };
    assert_eq!(f.run(LaunchTarget::server(5, "J")), Ok(3));
    assert_eq!(f.who(), ["t1", "t2", "t4"]);
}

#[test]
fn account_closed_during_its_own_start_is_not_launched() {
    let f = Fake { on_ticket: Some(|f, id| if id == 2 { f.closed.borrow_mut().insert(2); }), ..Fake::default() };
    assert_eq!(f.run(LaunchTarget::server(5, "J")), Ok(3));
    assert_eq!(f.who(), ["t1", "t3", "t4"]);
}

#[test]
fn next_account_picks_the_server_when_the_first_one_is_closed() {
    let f = Fake { on_presence: Some(|f, _| if f.started.borrow().len() == 1 { f.closed.borrow_mut().insert(1); }), ..Fake::default() };
    let f = f.seen([None, None, None, server(5, "J")]);
    f.run(Place(5)).unwrap();
    assert_eq!(f.who(), ["t1", "t2", "t3", "t4"]);
    assert!(f.started.borrow()[1].contains("request=RequestGame&")); // другий заходить на будь-який сервер
    assert!(f.all_from(2, "gameId=J")); // решта за ним
}

#[test]
fn closed_account_keeps_its_state_when_its_turn_comes() {
    let f = Fake { closed: RefCell::new([2].into()), ..Fake::default() };
    f.run(LaunchTarget::server(5, "J")).unwrap();
    assert_eq!(*f.reported.borrow(), [1, 3, 4].into());
}

#[test]
fn server_is_not_needed_when_everyone_else_is_closed() {
    let f = Fake { on_start: Some(|f, _| f.closed.borrow_mut().extend([2, 3, 4])), ..Fake::default() };
    assert_eq!(f.run(Place(5)), Ok(1)); // сервер так і не дізналися, але це вже не помилка
    assert_eq!(f.who(), ["t1"]);
}

#[test]
fn skipped_account_does_not_hold_the_queue() {
    // Перший завис на білому екрані: сервер вибирає другий.
    let skip_first = |f: &Fake, id: i64| {
        if id == 1 {
            f.skipped.borrow_mut().insert(1);
        }
    };
    let f = Fake { on_presence: Some(skip_first), ..Fake::default() }.seen([None, None, None, server(6, "second")]);
    f.loading.borrow_mut().push((1, 1000));
    assert_eq!(f.run(Place(5)), Ok(4));
    assert!(f.started.borrow()[1].contains("request=RequestGame&"));
    assert!(f.all_from(2, "placeId=6&gameId=second"));
}

#[test]
fn slow_first_account_gets_as_much_time_as_it_was_given() {
    let f = Fake::default().seen((0..100).map(|_| None).chain([server(6, "late")]));
    f.loading.borrow_mut().push((1, 60));
    assert_eq!(f.run(Place(5)), Ok(4));
    assert!(f.all_from(1, "gameId=late"));
}

#[test]
fn account_without_memory_is_skipped_and_others_go_on() {
    let private = || PrivateServer { place: 5, link: "x".into() };
    let f = Fake { no_room: [2].into(), keep_room_free: true, ..Fake::default() };
    assert_eq!(f.run(private()), Ok(3));
    assert_eq!(f.who(), ["t1", "t3", "t4"]);
    assert_eq!(*f.asked_for_room.borrow(), [1, 2, 3, 4]);
    // Під час повернення після вильоту про пам'ять не питаємо: акаунт її вже мав.
    let f = Fake { no_room: [2].into(), ..Fake::default() };
    assert_eq!(f.run(private()), Ok(4));
    assert!(f.asked_for_room.borrow().is_empty());
}
