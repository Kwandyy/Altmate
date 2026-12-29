//! Список акаунтів і все, що з ними можна зробити.

use rbx_core::{lang, mark, states, tr};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use chrono::Utc;
use rbx_core::api::{ApiError, Result, RobloxApi};
use rbx_core::text::{ago, number, tenth};
use rbx_core::{backup, Account, Session};
use rbx_ui::{AccountRow, Live, Tone};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::app::App;
use crate::menu::Entry;
use crate::tasks::work;
use crate::win::{clients, dialogs};
use crate::{images, log};

pub const NOTHING_CHOSEN: &str = mark!("Pick an account in the list first.");
const COPY: dialogs::Kind = dialogs::Kind { title: mark!("Account backup"), extension: "rbxacc" };

/// Сторінки сайту, які відкриваються під вибраним акаунтом.
pub const SITES: [(&str, &str); 8] = [
    (mark!("Home"), "https://www.roblox.com/home"),
    (mark!("Username, email, password"), "https://www.roblox.com/my/account#!/info"),
    (mark!("Security and sign out of other devices"), "https://www.roblox.com/my/account#!/security"),
    (mark!("Privacy (who can join)"), "https://www.roblox.com/my/account#!/privacy"),
    (mark!("Avatar"), "https://www.roblox.com/my/avatar"),
    (mark!("Friends"), "https://www.roblox.com/users/friends"),
    (mark!("Communities"), "https://www.roblox.com/communities"),
    (mark!("Quick sign-in on another device"), "https://www.roblox.com/crossdevicelogin/ConfirmCode"),
];

impl App {
    // ---------- Список ----------

    /// Акаунти, які видно з теперішнім пошуком і групою.
    /// Усі акаунти, незалежно від пошуку й вибраної групи.
    pub fn visible_everywhere(&self) -> Vec<Account> {
        self.model.accounts.borrow().clone()
    }

    pub fn visible(&self) -> Vec<Account> {
        let live = self.ui.global::<Live>();
        let group = usize::try_from(live.get_group() - 1).ok().and_then(|i| self.groups.borrow().get(i).cloned());
        let text = live.get_filter().trim().to_lowercase();
        let hide = self.model.settings.borrow().hide_usernames;
        let matches = |a: &Account| {
            let names = [if hide { "" } else { &a.username }, &a.alias, &a.group];
            group.as_ref().is_none_or(|g| *g == a.group) && (text.is_empty() || names.iter().any(|n| n.to_lowercase().contains(&text)))
        };
        self.model.accounts.borrow().iter().filter(|a| matches(a)).cloned().collect()
    }

    fn by_ids(&self, ids: &[i64]) -> Vec<Account> {
        self.model.accounts.borrow().iter().filter(|a| ids.contains(&a.user_id)).cloned().collect()
    }

    /// Рядки, виділені у списку.
    pub fn selected(&self) -> Vec<Account> {
        self.by_ids(&self.lists.accounts.chosen())
    }

    pub fn selected_one(&self) -> Option<Account> {
        self.lists.accounts.first().and_then(|id| self.model.find(id))
    }

    pub fn with_checks(&self) -> Vec<Account> {
        let checked = self.checked.borrow();
        self.model.accounts.borrow().iter().filter(|a| checked.contains(&a.user_id)).cloned().collect()
    }

    /// Акаунти з галочками, а якщо галочок немає, то виділені.
    pub fn chosen(&self) -> Vec<Account> {
        let checked = self.with_checks();
        if checked.is_empty() { self.selected() } else { checked }
    }

    pub fn names(&self, accounts: &[Account]) -> String {
        Vec::from_iter(accounts.iter().map(|a| self.model.shown(a))).join(", ")
    }

    /// Змінює акаунти й зберігає їх.
    pub fn change(&self, ids: &[i64], mut action: impl FnMut(&mut Account)) {
        self.model.accounts.borrow_mut().iter_mut().filter(|a| ids.contains(&a.user_id)).for_each(&mut action);
        self.save_accounts();
        self.show_accounts();
        self.show_buttons();
    }

    pub fn show_accounts(&self) {
        self.show_groups();
        let rows: Vec<_> = self.visible().into_iter().map(|a| (a.user_id, self.card(&a))).collect();
        let empty = if self.model.accounts.borrow().is_empty() { tr!("Add your first account\nwith the “+ Add” button") } else { tr!("Nothing found") };
        self.ui.global::<Live>().set_accounts_empty(empty.into());
        self.lists.accounts.show(rows);
    }

    fn show_groups(&self) {
        let groups: BTreeSet<(String, String)> = self.model.accounts.borrow().iter().map(|a| (a.group.to_lowercase(), a.group.clone())).collect();
        let groups: Vec<String> = groups.into_iter().map(|(_, g)| g).collect();
        if *self.groups.borrow() == groups {
            return;
        }
        let live = self.ui.global::<Live>();
        let before = usize::try_from(live.get_group() - 1).ok().and_then(|i| self.groups.borrow().get(i).cloned());
        let names = groups.iter().map(|g| if g.is_empty() { tr!("No group") } else { g }).map(SharedString::from);
        live.set_groups(ModelRc::new(VecModel::from_iter(std::iter::once(tr!("All groups").into()).chain(names))));
        live.set_group(before.and_then(|b| groups.iter().position(|g| *g == b)).map_or(0, |i| i as i32 + 1));
        self.groups.replace(groups);
    }

    fn card(&self, a: &Account) -> AccountRow {
        let id = a.user_id;
        let (hide, compact, main) = {
            let s = self.model.settings.borrow();
            (s.hide_usernames, s.compact_list, s.main_account == id)
        };
        let states = self.states.borrow();
        let state = states.get(&id).map_or("", String::as_str);
        let presence = self.presence.borrow().get(&id).cloned();
        let open = self.supervisor.is_open(id);
        let bad = states::is_bad(state);
        let playing = presence.as_ref().filter(|p| open && p.kind == rbx_core::api::PlayerStatus::IN_GAME && !bad);
        let (status, tone) = if let Some(p) = playing {
            (if p.game.is_empty() { tr!("In game").into() } else { tr!("In game: {}", p.game) }, Tone::Good)
        } else if !state.is_empty() && !(open && state == states::LAUNCHED) {
            (lang::show(state).to_owned(), if bad { Tone::Warn } else { Tone::Text })
        } else if open {
            (mark!("Window open").into(), Tone::Good)
        } else if let Some(p) = &presence {
            (p.text().to_owned(), if p.kind == 0 { Tone::Muted } else { Tone::Text })
        } else {
            (String::new(), Tone::Muted)
        };
        let pid = self.supervisor.pid_of(id);
        let usage = self.usage.borrow().iter().find(|u| pid != 0 && u.pid == pid).map(|u| {
            let cpu = self.cpu.borrow().get(&pid).copied().unwrap_or_default();
            tr!("{}%  {} MB", tenth(cpu), number(u.memory_mb))
        });
        let used = a.last_used.map_or(tr!("never launched").into(), |at| ago((Utc::now() - at.to_utc()).to_std().unwrap_or(Duration::ZERO)));
        let nick = if hide || a.alias.is_empty() { String::new() } else { format!("@{} · ", a.username) };
        let name = self.model.shown(a);
        let face = self.faces.borrow().get(&id).filter(|_| !hide).map(|sizes| sizes[usize::from(compact)].clone());
        AccountRow {
            letter: name.chars().next().map_or("?".into(), |c| c.to_uppercase().to_string()).into(),
            name: name.into(),
            detail: format!("{}{nick}{used}", if main { tr!("Main · ") } else { "" }).into(),
            group: a.group.as_str().into(),
            status: status.into(),
            usage: usage.unwrap_or_default().into(),
            has_face: face.is_some(),
            face: face.unwrap_or_default(),
            checked: self.checked.borrow().contains(&id),
            on: false,
            tone,
            dot: if bad {
                Tone::Warn
            } else if open {
                Tone::Good
            } else if presence.is_some_and(|p| p.kind > 0) {
                Tone::Accent
            } else {
                Tone::Muted
            },
        }
    }

    pub fn state(&self, id: i64) -> String {
        self.states.borrow().get(&id).cloned().unwrap_or_default()
    }

    /// Повертає true, якщо стан змінився.
    pub fn set_state(&self, account: &Account, text: &str) -> bool {
        if self.state(account.user_id) == text {
            return false;
        }
        self.states.borrow_mut().insert(account.user_id, text.into());
        if !text.is_empty() && text != states::QUEUED {
            log::write(format!("{}: {}", self.model.shown(account), lang::show(text)));
        }
        self.show_accounts();
        true
    }

    /// Напис на головній кнопці й перелік тих, хто запуститься.
    pub fn show_buttons(&self) {
        let chosen = self.chosen();
        let live = self.ui.global::<Live>();
        let text = match chosen.len() {
            _ if self.is_running() => tr!("Stop launching").into(),
            0 => tr!("Launch selected").into(),
            n => tr!("Launch selected: {}", n),
        };
        live.set_launch_text(text.into());
        let who = if chosen.is_empty() { tr!("Tick the accounts on the left.").into() } else { tr!("Will launch: {}", self.names(&chosen)) };
        live.set_who(who.into());
    }

    // ---------- Галочки ----------

    pub fn check_row(&self, row: i32) {
        let Some(id) = self.lists.accounts.key(row) else { return };
        let mut checked = self.checked.borrow_mut();
        if !checked.remove(&id) {
            checked.insert(id);
        }
        drop(checked);
        self.checks_changed();
    }

    /// Пробіл: ставить галочки всім виділеним, а якщо вони вже є, то знімає.
    pub fn check_selected(&self) {
        self.toggle(self.lists.accounts.chosen());
    }

    pub fn check_all(&self) {
        self.toggle(self.lists.accounts.keys());
    }

    fn toggle(&self, ids: Vec<i64>) {
        let mut checked = self.checked.borrow_mut();
        if ids.iter().all(|id| checked.contains(id)) {
            checked.retain(|id| !ids.contains(id));
        } else {
            checked.extend(ids);
        }
        drop(checked);
        self.checks_changed();
    }

    pub fn checks_changed(&self) {
        self.show_accounts();
        self.show_buttons();
        self.show_page();
    }

    // ---------- Аватари ----------

    /// Завантажує аватари, яких ще немає. Без картинок усе працює так само.
    pub async fn fetch_faces(&self) {
        let mut tried = HashSet::new();
        let scale = self.ui.window().scale_factor();
        let sides = [36.0, 22.0].map(|side| (side * scale).round() as u32);
        loop {
            let missing: Vec<i64> = {
                let faces = self.faces.borrow();
                self.model.accounts.borrow().iter().map(|a| a.user_id).filter(|id| !faces.contains_key(id) && !tried.contains(id)).collect()
            };
            if missing.is_empty() {
                return;
            }
            tried.extend(missing.iter().copied());
            let net = self.net.with_cancel(&self.closing);
            images::load(&net, missing, RobloxApi::avatars, &sides, true, |id, images| {
                if let Ok(sizes) = <[slint::Image; 2]>::try_from(images) {
                    self.faces.borrow_mut().insert(id, sizes);
                    self.show_accounts();
                }
            })
            .await;
        }
    }

    // ---------- Меню ----------

    pub fn account_menu(self: &Rc<Self>) {
        let closing = self.selected().iter().filter(|a| self.can_close(a)).count();
        let close = if closing > 1 { tr!("Close and keep closed: {}", closing) } else { tr!("Close and keep closed").into() };
        let main = self.model.settings.borrow().main_account;
        let main = self.selected_one().filter(|_| self.selected().len() == 1).map(|a| (a.user_id, a.user_id == main));
        let mut sites: Vec<Entry> = SITES.iter().map(|(title, url)| Entry::new(lang::tr(title), |app| app.browse(url))).collect();
        sites.push(Entry::new(tr!("Player profile…"), |app| app.run(|app| async move { app.open_profile().await })));
        self.open_menu(vec![
            Entry::new(tr!("Launch"), |app| app.launch(app.selected())),
            Entry::new(tr!("Restart"), |app| app.run(|app| async move { app.restart(app.selected()).await })),
            Entry::new(tr!("Show window"), |app| {
                if let Some(window) = app.selected_one().and_then(|a| app.window_of(a.user_id)) {
                    clients::show(window);
                }
            }),
            Entry::new(close, |app| {
                app.run(|app| async move {
                    app.close_accounts(app.selected()).await;
                    Ok(())
                });
            })
            .enabled(closing > 0),
            Entry::new(tr!("Open Roblox without a game"), |app| app.run(|app| async move { app.open_home().await })),
            Entry::line(),
            match main {
                Some((_, true)) => Entry::new(tr!("No longer the main account"), |app| app.set_main_account(0)),
                Some((id, _)) => Entry::new(tr!("Make it the main account"), move |app| app.set_main_account(id)),
                None => Entry::new(tr!("Make it the main account"), |_| {}).enabled(false),
            },
            Entry::new(tr!("Edit…"), |app| app.edit_accounts(app.selected())),
            Entry::new(tr!("Password, email, privacy, friends…"), App::open_account),
            Entry::new(tr!("Move to a group…"), |app| app.run(|app| async move { app.set_group(app.selected()).await })),
            Entry::new(tr!("Check the session"), |app| {
                app.run(|app| async move {
                    app.check_sessions(app.selected()).await;
                    Ok(())
                });
            }),
            Entry::new(tr!("Sign in again"), |app| app.run(|app| async move { app.add_account().await })),
            Entry::more(tr!("Open on the website"), sites),
            Entry::line(),
            Entry::new(tr!("Remove"), |app| app.run(|app| async move { app.remove_accounts(app.selected()).await })).danger(),
        ]);
    }

    pub fn more_menu(&self) {
        self.open_menu(vec![
            Entry::new(tr!("Tick all / none"), |app| app.check_all()),
            Entry::new(tr!("Password, email, privacy, friends…"), App::open_account),
            Entry::new(tr!("Move to a group…"), |app| app.run(|app| async move { app.set_group(app.chosen()).await })),
            Entry::new(tr!("Compare accounts"), App::open_compare),
            Entry::line(),
            Entry::new(tr!("Sort by username"), |app| app.sort(|a| a.username.to_lowercase())),
            Entry::new(tr!("Sort by last launch"), |app| app.sort(|a| std::cmp::Reverse(a.last_used))),
            Entry::line(),
            Entry::new(tr!("Save a backup…"), |app| app.run(|app| async move { app.export().await })),
            Entry::new(tr!("Restore from a backup…"), |app| app.run(|app| async move { app.import().await })),
        ]);
    }

    fn sort<K: Ord>(&self, key: impl Fn(&Account) -> K) {
        self.model.accounts.borrow_mut().sort_by_key(key);
        self.save_accounts();
        self.show_accounts();
    }

    /// Міняє акаунт місцями з найближчим, який видно у списку.
    pub fn move_by(&self, id: i64, step: isize) {
        let visible: Vec<i64> = self.visible().iter().map(|a| a.user_id).collect();
        let mut accounts = self.model.accounts.borrow_mut();
        let Some(from) = accounts.iter().position(|a| a.user_id == id) else { return };
        let mut to = from;
        loop {
            let Some(next) = to.checked_add_signed(step).filter(|i| *i < accounts.len()) else { return };
            to = next;
            if visible.contains(&accounts[to].user_id) {
                break;
            }
        }
        accounts.swap(from, to);
        drop(accounts);
        self.save_accounts();
        self.show_accounts();
    }

    // ---------- Дії ----------

    pub async fn add_account(self: &Rc<Self>) -> Result<()> {
        let Some((user, cookie)) = self.login().await? else { return Ok(()) };
        let known = self.model.find(user.id);
        let account = {
            let mut accounts = self.model.accounts.borrow_mut();
            let at = accounts.iter().position(|a| a.user_id == user.id).unwrap_or_else(|| {
                accounts.push(Account { user_id: user.id, ..Account::default() });
                accounts.len() - 1
            });
            accounts[at].username = user.name;
            // Нова сесія не має потрапити в дії, які ще тривають зі старою: у них вона своя.
            accounts[at].cookie = Session::new(cookie);
            accounts[at].clone()
        };
        self.save_accounts();
        self.show_accounts();
        self.set_state(&account, if known.is_none() { states::ADDED } else { states::SESSION_UPDATED });
        self.load_faces();
        Ok(())
    }

    pub async fn set_group(self: &Rc<Self>, accounts: Vec<Account>) -> Result<()> {
        let Some(first) = accounts.first() else { return Err(lang::tr(NOTHING_CHOSEN).into()) };
        let Some(name) = self.prompt(tr!("Group name (leave empty to remove)"), &first.group).await else { return Ok(()) };
        self.change(&ids(&accounts), |a| a.group = name.clone());
        Ok(())
    }

    pub async fn remove_accounts(self: &Rc<Self>, accounts: Vec<Account>) -> Result<()> {
        if accounts.is_empty() {
            return Err(lang::tr(NOTHING_CHOSEN).into());
        }
        if !self.confirm(tr!("Remove from the app: {}?\nThe Roblox accounts themselves will stay.", self.names(&accounts))).await {
            return Ok(());
        }
        let gone = ids(&accounts);
        self.model.accounts.borrow_mut().retain(|a| !gone.contains(&a.user_id));
        accounts.iter().for_each(|a| self.supervisor.remove(a));
        self.checked.borrow_mut().retain(|id| !gone.contains(id));
        self.save_accounts();
        self.show_accounts();
        self.show_buttons();
        log::write(tr!("Accounts removed: {}.", accounts.len()));
        Ok(())
    }

    pub async fn check_sessions(&self, accounts: Vec<Account>) {
        let count = accounts.len();
        let mut expired = 0;
        for account in accounts {
            let asked = account.clone();
            match self.net.with_cancel(&self.closing).ask(move |api| api.check_session(&asked)).await {
                Ok(()) => {
                    if states::needs_sign_in(&self.state(account.user_id)) {
                        self.set_state(&account, states::SESSION_WORKS);
                    }
                }
                Err(ApiError::SessionExpired) => {
                    expired += 1;
                    self.set_state(&account, states::SIGN_IN_AGAIN);
                }
                Err(ApiError::Cancelled) => return,
                // Немає мережі: решту питати немає сенсу.
                Err(e) => {
                    self.set_state(&account, &e.to_string());
                    return;
                }
            }
        }
        match (count, expired) {
            (0, _) => {}
            (_, 0) => log::write(tr!("Sessions checked: {}, all of them work.", count)),
            _ => log::write(tr!("Sessions checked. Need to sign in again: {}.", expired)),
        }
    }

    async fn export(&self) -> Result<()> {
        let least = backup::MIN_PASSWORD;
        let Some(password) = self.prompt_secret(tr!("Password for the backup (at least {} characters)", least)).await else { return Ok(()) };
        if password.chars().count() < least {
            return Err(tr!("The password must have at least {} characters.", least).into());
        }
        let Some(again) = self.prompt_secret(tr!("Repeat the password")).await else { return Ok(()) };
        if again != password {
            return Err(tr!("The passwords do not match.").into());
        }
        let name = format!("accounts-{}.rbxacc", chrono::Local::now().format("%Y-%m-%d"));
        let Some(file) = dialogs::save_file(self.handle(), COPY, name).await else { return Ok(()) };
        let accounts = self.model.accounts.borrow().clone();
        work(move || {
            let data = backup::create(&accounts, &password)?;
            std::fs::write(&file, data).map_err(|e| ApiError::from(tr!("Could not save the file: {}", e)))
        })
        .await?;
        log::write(tr!("Backup saved."));
        Ok(())
    }

    async fn import(self: &Rc<Self>) -> Result<()> {
        let Some(file) = dialogs::open_file(self.handle(), COPY).await else { return Ok(()) };
        let Some(password) = self.prompt_secret(tr!("Backup password")).await else { return Ok(()) };
        let restored = work(move || {
            let data = std::fs::read(&file).map_err(|e| ApiError::from(tr!("Could not read the file: {}", e)))?;
            backup::open(&data, &password)
        })
        .await?;
        // Наявні акаунти не чіпаємо: у них може бути новіша сесія.
        let mut added = 0;
        for account in restored {
            if self.model.find(account.user_id).is_none() {
                self.model.accounts.borrow_mut().push(account);
                added += 1;
            }
        }
        self.save_accounts();
        self.show_accounts();
        log::write(tr!("Accounts restored: {}.", added));
        self.load_faces();
        Ok(())
    }

    // ---------- Сайт ----------

    /// Відкриває сторінку Roblox під вибраним акаунтом.
    pub fn browse(self: &Rc<Self>, url: &str) {
        let url = url.to_owned();
        self.run(|app| async move {
            let account = app.selected_one().ok_or(lang::tr(NOTHING_CHOSEN))?;
            app.show_site(&account, &url).await
        });
    }

    async fn open_profile(self: &Rc<Self>) -> Result<()> {
        let account = self.selected_one().ok_or(lang::tr(NOTHING_CHOSEN))?;
        let Some(name) = self.prompt(tr!("Player username"), "").await.filter(|n| !n.is_empty()) else { return Ok(()) };
        let user = self.find_player(&name).await?;
        self.show_site(&account, &format!("https://www.roblox.com/users/{user}/profile")).await
    }

    /// Номер гравця за ніком.
    pub async fn find_player(&self, name: &str) -> Result<i64> {
        let wanted = name.to_owned();
        let user = self.net.with_cancel(&self.closing).ask(move |api| api.find_user(&wanted)).await?;
        Ok(user.ok_or_else(|| ApiError::from(tr!("Player “{}” was not found.", name)))?.id)
    }

    /// Стан акаунта, як його щойно повідомив Roblox.
    pub fn place_now(&self, id: i64) -> Option<rbx_core::api::PlayerStatus> {
        self.presence.borrow().get(&id).filter(|p| p.kind == rbx_core::api::PlayerStatus::IN_GAME).cloned()
    }
}

pub fn ids(accounts: &[Account]) -> Vec<i64> {
    accounts.iter().map(|a| a.user_id).collect()
}

/// Спільне значення всіх акаунтів або порожньо, якщо вони різні.
pub fn common(accounts: &[Account], read: impl Fn(&Account) -> &str) -> String {
    let values: HashMap<&str, ()> = accounts.iter().map(|a| (read(a), ())).collect();
    if values.len() == 1 { values.into_keys().next().unwrap_or_default().into() } else { String::new() }
}
