//! Більші вікна поверх програми: зміна акаунтів, один акаунт, порівняння, кольори.

use rbx_core::{lang, mark, tr};
use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::rc::Rc;

use chrono::{DateTime, FixedOffset, Local, Utc};
use rbx_core::api::{PrivacySetting, Result, RobloxApi};
use rbx_core::text::{date_format, number};
use rbx_core::{Account, ApiError, LaunchTarget};
use rbx_ui::{Live, AccountDo, Form, Forms, PrivacyRow, TableRow};
use slint::{Color, ComponentHandle, ModelRc, SharedString, VecModel};

use crate::accounts::{common, ids, NOTHING_CHOSEN, SITES};
use crate::app::{with, App};
use crate::list::{sync, table_row};
use crate::look::{Rgb, Theme};
use crate::tasks::Busy;
use crate::win::{clipboard, dialogs};
use crate::{guard, images, log};

const FACE_SIDE: f32 = 120.0;

/// Слова, якими Roblox називає налаштування приватності та їхні значення.
const WORDS: [(&str, &str); 15] = [
    ("whoCanJoinMeInExperiences", mark!("Who can join me in games")),
    ("whoCanChatWithMeInApp", mark!("Who can chat with me in the app")),
    ("whoCanChatWithMeInExperiences", mark!("Who can chat with me in games")),
    ("whoCanMessageMe", mark!("Who can send me messages")),
    ("whoCanSeeMyInventory", mark!("Who can see my inventory")),
    ("whoCanTradeWithMe", mark!("Who can trade with me")),
    ("privateServerPrivacy", mark!("Who can add me to private servers")),
    ("AllUsers", mark!("everyone")),
    ("All", mark!("everyone")),
    ("Everyone", mark!("everyone")),
    ("AllAuthenticatedUsers", mark!("everyone who is signed in")),
    ("Friends", mark!("friends")),
    ("NoOne", mark!("no one")),
    ("FriendsAndFollowing", mark!("friends and people I follow")),
    ("FriendsFollowingAndFollowers", mark!("friends, following and followers")),
];

fn word(name: &str) -> &str {
    WORDS.iter().find(|(key, _)| *key == name).map_or(name, |(_, text)| lang::tr(text))
}

#[derive(Default)]
pub struct State {
    /// Номер відкритої форми: відповідь, яка запізнилася, не має потрапити в іншу.
    form: Cell<u64>,
    busy: Cell<bool>,
    /// Акаунти, які змінюють, або той один, чиє вікно відкрите.
    accounts: RefCell<Vec<Account>>,
    /// Група, гра та сервер, з якими форма відкрилася.
    before: RefCell<[String; 3]>,
    privacy: RefCell<Vec<PrivacySetting>>,
    rows: Rc<VecModel<TableRow>>,
    theme_before: Cell<Option<Theme>>,
}

fn strings<'a>(items: impl IntoIterator<Item = &'a str>) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from_iter(items.into_iter().map(SharedString::from)))
}

fn date(at: DateTime<FixedOffset>) -> String {
    at.with_timezone(&Local).format(date_format()).to_string()
}

fn days(at: DateTime<FixedOffset>) -> String {
    number((Utc::now() - at.to_utc()).num_days())
}

impl App {
    pub fn wire_forms(&self, forms: Forms) {
        forms.on_close(|| guard(|| with(|app| app.cancel_form())));
        forms.on_save(|| guard(|| with(|app| app.save_form())));
        forms.on_act(|what| guard(|| with(|app| app.account_action(what))));
        forms.on_set_privacy(|row, option| guard(|| with(|app| app.set_privacy(row, option))));
        forms.on_site(|index| {
            guard(|| {
                with(|app| {
                    if let Some((_, url)) = usize::try_from(index).ok().and_then(|i| SITES.get(i)) {
                        app.browse_form(url);
                    }
                });
            });
        });
        forms.on_pick_color(|index| guard(|| with(|app| app.pick_color(index))));
        forms.set_rows(self.forms.rows.clone().into());
        self.name_forms();
    }

    /// Списки, назви в яких залежать від мови.
    pub fn name_forms(&self) {
        let forms = self.ui.global::<Forms>();
        forms.set_sites(strings(SITES.map(|(title, _)| lang::tr(title))));
    }

    fn open_form(&self, kind: Form, title: &str) -> u64 {
        let form = self.forms.form.get() + 1;
        self.forms.form.set(form);
        let ui = self.ui.global::<Forms>();
        ui.set_title(title.into());
        ui.set_open(kind);
        form
    }

    fn close_form(&self) {
        self.forms.form.set(self.forms.form.get() + 1);
        self.forms.accounts.take();
        self.forms.privacy.take();
        let ui = self.ui.global::<Forms>();
        ui.set_open(Form::None);
        // Паролі не мають лишатися в пам'яті довше, ніж потрібно.
        ui.set_password(Default::default());
        ui.set_next_password(Default::default());
        ui.set_again(Default::default());
        ui.set_email_password(Default::default());
        ui.set_face(Default::default());
    }

    fn cancel_form(&self) {
        if let Some(theme) = self.forms.theme_before.take() {
            self.show_colors(&theme);
        }
        self.close_form();
    }

    fn save_form(self: &Rc<Self>) {
        match self.ui.global::<Forms>().get_open() {
            Form::Edit => self.run(|app| async move { app.save_edit() }),
            Form::Theme => self.save_theme(),
            _ => {}
        }
    }

    // ---------- Зміна акаунтів ----------

    pub fn edit_accounts(self: &Rc<Self>, accounts: Vec<Account>) {
        let Some(first) = accounts.first() else {
            self.run(|_| async { Err(lang::tr(NOTHING_CHOSEN).into()) });
            return;
        };
        let one = accounts.len() == 1;
        let title = if one { tr!("Edit: {}", self.model.shown(first)) } else { tr!("Edit accounts: {}", accounts.len()) };
        let before = [common(&accounts, |a| &a.group), common(&accounts, |a| &a.pinned_place), common(&accounts, |a| &a.pinned_job)];
        let ui = self.ui.global::<Forms>();
        ui.set_one(one);
        ui.set_alias(if one { first.alias.as_str().into() } else { Default::default() });
        ui.set_about(if one { first.description.as_str().into() } else { Default::default() });
        ui.set_group(before[0].as_str().into());
        ui.set_place(before[1].as_str().into());
        ui.set_job(before[2].as_str().into());
        ui.set_watch(!first.no_relaunch);
        ui.set_watch_partial(accounts.iter().any(|a| a.no_relaunch != first.no_relaunch));
        let groups: BTreeSet<String> = self.model.accounts.borrow().iter().map(|a| a.group.clone()).filter(|g| !g.is_empty()).collect();
        ui.set_groups(strings(groups.iter().map(String::as_str)));
        self.forms.before.replace(before);
        self.forms.accounts.replace(accounts);
        self.open_form(Form::Edit, &title);
    }

    fn save_edit(&self) -> Result<()> {
        let ui = self.ui.global::<Forms>();
        let text = |s: SharedString| s.trim().to_owned();
        let (group, place, job) = (text(ui.get_group()), text(ui.get_place()), text(ui.get_job()));
        if !place.is_empty() && LaunchTarget::parse(&place, &job).is_none() {
            return Err(tr!("I can't tell which game this is. Paste a link or a Place ID.").into());
        }
        let accounts = self.forms.accounts.borrow().clone();
        let before = self.forms.before.borrow().clone();
        let one = accounts.len() == 1;
        let job = if place.is_empty() { String::new() } else { job };
        self.change(&ids(&accounts), |a| {
            // Для кількох акаунтів змінюємо лише те, що справді змінили.
            if one || group != before[0] {
                a.group = group.clone();
            }
            if one || place != before[1] || job != before[2] {
                (a.pinned_place, a.pinned_job) = (place.clone(), job.clone());
            }
            if !ui.get_watch_partial() {
                a.no_relaunch = !ui.get_watch();
            }
            if one {
                (a.alias, a.description) = (text(ui.get_alias()), ui.get_about().into());
            }
        });
        self.show_presets();
        self.close_form();
        log::write(tr!("Changed: {}.", self.names(&accounts.iter().filter_map(|a| self.model.find(a.user_id)).collect::<Vec<_>>())));
        Ok(())
    }

    // ---------- Один акаунт ----------

    pub fn open_account(self: &Rc<Self>) {
        let Some(account) = self.selected_one() else {
            self.run(|_| async { Err(lang::tr(NOTHING_CHOSEN).into()) });
            return;
        };
        let ui = self.ui.global::<Forms>();
        ui.set_tab(0);
        ui.set_facts(tr!("Loading…").into());
        for clear in [Forms::set_new_name, Forms::set_email, Forms::set_player] {
            clear(&ui, Default::default());
        }
        ui.set_privacy(ModelRc::default());
        let form = self.open_form(Form::Account, &tr!("Account: {}", self.model.shown(&account)));
        self.forms.accounts.replace(vec![account.clone()]);
        self.run(|app| async move {
            app.show_facts(&account, form).await;
            app.show_portrait(account.user_id, form).await;
            Ok(())
        });
    }

    /// Чи відкрита ще та сама форма.
    fn is_form(&self, form: u64) -> bool {
        self.forms.form.get() == form
    }

    async fn show_facts(&self, account: &Account, form: u64) {
        let ui = self.ui.global::<Forms>();
        ui.set_facts(tr!("Loading…").into());
        let asked = account.clone();
        let answer = self.net.with_cancel(&self.closing).ask(move |api| {
            let profile = api.profile(&asked)?;
            let status = api.statuses(&asked, &[asked.user_id])?.remove(&asked.user_id);
            Ok::<_, ApiError>((profile, status))
        });
        let facts = match answer.await {
            Ok((p, status)) => {
                let created = p.created.map_or(tr!("not known").into(), |at| tr!("{} ({} days)", date(at), days(at)));
                tr!("Username: {}\nDisplay name: {}\nID: {}\nCreated: {}\nFriends: {}\nRobux: {}\nNow: {}", account.username, p.display_name, account.user_id, created, number(p.friends), number(p.robux), status.map_or(tr!("not known"), |s| s.text()))
            }
            Err(e) => e.to_string(),
        };
        if self.is_form(form) {
            ui.set_facts(facts.into());
        }
        self.save_accounts(); // Roblox міг видати нову сесію
    }

    async fn show_portrait(&self, id: i64, form: u64) {
        let net = self.net.with_cancel(&self.closing);
        let side = (FACE_SIDE * self.ui.window().scale_factor()).round() as u32;
        images::load(&net, vec![id], RobloxApi::avatars, &[side], false, |_, mut images| {
            if let Some(image) = images.pop().filter(|_| self.is_form(form)) {
                self.ui.global::<Forms>().set_face(image);
            }
        })
        .await;
    }

    fn account_action(self: &Rc<Self>, what: AccountDo) {
        let Some(account) = self.forms.accounts.borrow().first().cloned() else { return };
        let form = self.forms.form.get();
        self.run(|app| async move {
            // Подвійний клік не має надіслати запит двічі.
            let Some(_busy) = Busy::take(&app.forms.busy) else { return Ok(()) };
            app.ui.global::<Forms>().set_busy(true);
            let done = app.do_with_account(what, &account, form).await;
            app.ui.global::<Forms>().set_busy(false);
            app.save_accounts();
            let done = done?;
            if !done.is_empty() {
                app.tell(done).await;
            }
            Ok(())
        });
    }

    /// Повертає, що сказати людині, коли все вийшло.
    async fn do_with_account(&self, what: AccountDo, account: &Account, form: u64) -> Result<String> {
        let ui = self.ui.global::<Forms>();
        let net = self.net.with_cancel(&self.closing);
        let a = account.clone();
        let done = match what {
            AccountDo::Refresh => {
                self.show_facts(account, form).await;
                return Ok(String::new());
            }
            AccountDo::CopyId => {
                clipboard::set(self.handle(), &account.user_id.to_string())?;
                return Ok(String::new());
            }
            AccountDo::Rename => {
                let name = ui.get_new_name().trim().to_owned();
                if name.is_empty() {
                    return Err(tr!("Enter a new name.").into());
                }
                net.ask(move |api| api.set_display_name(&a, &name)).await?;
                ui.set_new_name(Default::default());
                self.show_facts(account, form).await;
                tr!("Name changed.")
            }
            AccountDo::Password => {
                let (now, next) = (ui.get_password(), ui.get_next_password());
                if now.is_empty() || next.chars().count() < 8 {
                    return Err(tr!("Enter the current password and a new one of at least 8 characters.").into());
                }
                if next != ui.get_again() {
                    return Err(tr!("The new passwords do not match.").into());
                }
                net.ask(move |api| api.change_password(&a, &now, &next)).await?;
                for clear in [Forms::set_password, Forms::set_next_password, Forms::set_again] {
                    clear(&ui, Default::default());
                }
                tr!("Password changed. The app does not store it, so write it down.")
            }
            AccountDo::Email => {
                let (email, password) = (ui.get_email().trim().to_owned(), ui.get_email_password());
                if !email.contains('@') || password.is_empty() {
                    return Err(tr!("Enter a new email and the current password.").into());
                }
                net.ask(move |api| api.change_email(&a, &password, &email)).await?;
                ui.set_email_password(Default::default());
                tr!("Roblox sent you an email. Confirm the address with the link in it.")
            }
            AccountDo::SignOut => {
                if !self.confirm(tr!("The account will be signed out of Roblox on phones, in browsers and everywhere else except this app. Continue?")).await {
                    return Ok(String::new());
                }
                net.ask(move |api| api.sign_out_others(&a)).await?;
                tr!("Done.")
            }
            AccountDo::Privacy => {
                let settings = net.ask(move |api| api.privacy(&a)).await?;
                if settings.is_empty() {
                    return Err(tr!("Roblox did not return these settings. Open them on the “Website” tab.").into());
                }
                if self.is_form(form) {
                    self.forms.privacy.replace(settings);
                    self.show_privacy();
                }
                return Ok(String::new());
            }
            AccountDo::Friend => return self.with_player(account, tr!("request sent."), RobloxApi::request_friend).await,
            AccountDo::Accept => return self.with_player(account, tr!("is a friend now."), RobloxApi::accept_friend).await,
            AccountDo::Block => return self.with_player(account, tr!("blocked."), |api, a, user| api.set_blocked(a, user, true)).await,
            AccountDo::Unblock => return self.with_player(account, tr!("unblocked."), |api, a, user| api.set_blocked(a, user, false)).await,
        };
        Ok(done.into())
    }

    async fn with_player(&self, account: &Account, done: &str, action: fn(&RobloxApi, &Account, i64) -> Result<()>) -> Result<String> {
        let name = self.ui.global::<Forms>().get_player().trim().to_owned();
        if name.is_empty() {
            return Err(tr!("Enter a player username.").into());
        }
        let account = account.clone();
        let user = self.net.with_cancel(&self.closing).ask(move |api| {
            let user = api.find_user(&name)?.ok_or(tr!("Player not found."))?;
            action(api, &account, user.id)?;
            Ok::<_, ApiError>(user)
        });
        Ok(format!("{}: {done}", user.await?.name))
    }

    // ---------- Приватність ----------

    fn show_privacy(&self) {
        let rows = self.forms.privacy.borrow().iter().map(privacy_row).collect::<Vec<_>>();
        self.ui.global::<Forms>().set_privacy(ModelRc::new(VecModel::from(rows)));
    }

    fn set_privacy(self: &Rc<Self>, row: i32, option: i32) {
        let Some(account) = self.forms.accounts.borrow().first().cloned() else { return };
        let form = self.forms.form.get();
        self.run(|app| async move {
            let found = usize::try_from(row).ok().and_then(|r| Some((r, app.forms.privacy.borrow().get(r)?.clone())));
            let Some((at, setting)) = found else { return Ok(()) };
            let Some(value) = usize::try_from(option).ok().and_then(|o| setting.options.get(o).cloned()) else { return Ok(()) };
            let (name, wanted) = (setting.name, value.clone());
            let result = app.net.with_cancel(&app.closing).ask(move |api| api.set_privacy(&account, &name, &wanted)).await;
            app.save_accounts();
            if app.is_form(form) {
                if result.is_ok() {
                    if let Some(s) = app.forms.privacy.borrow_mut().get_mut(at) {
                        s.current = value;
                    }
                }
                app.show_privacy(); // показуємо те, що справді діє
            }
            result
        });
    }

    fn browse_form(self: &Rc<Self>, url: &'static str) {
        let Some(account) = self.forms.accounts.borrow().first().cloned() else { return };
        self.run(|app| async move { app.show_site(&account, url).await });
    }

    // ---------- Порівняння ----------

    pub fn open_compare(self: &Rc<Self>) {
        let checked = self.with_checks();
        let accounts = if checked.is_empty() { self.model.accounts.borrow().clone() } else { checked };
        if accounts.is_empty() {
            self.run(|_| async { Err(tr!("Add an account first.").into()) });
            return;
        }
        let ui = self.ui.global::<Forms>();
        ui.set_total(tr!("Loading…").into());
        sync(&self.forms.rows, vec![]);
        let form = self.open_form(Form::Compare, "");
        self.run(|app| async move {
            let mut robux = 0;
            for (i, account) in accounts.iter().enumerate() {
                let name = app.model.shown(account);
                app.forms.rows.push(table_row([name.clone(), "…".into()]));
                let asked = account.clone();
                let answer = app.net.with_cancel(&app.closing).ask(move |api| {
                    let profile = api.profile(&asked)?;
                    let status = api.statuses(&asked, &[asked.user_id])?.remove(&asked.user_id);
                    Ok::<_, ApiError>((profile, status))
                });
                let row = match answer.await {
                    Ok((p, status)) => {
                        robux += p.robux;
                        let status = status.map_or("—", |s| s.text());
                        table_row([name, status.into(), p.created.map_or("—".into(), date), p.created.map_or("—".into(), days), number(p.friends), number(p.robux)])
                    }
                    Err(ApiError::SessionExpired) => table_row([name, tr!("sign in again").into()]),
                    Err(e) => table_row([name, e.to_string()]),
                };
                if !app.is_form(form) {
                    return Ok(());
                }
                slint::Model::set_row_data(&*app.forms.rows, i, row);
            }
            app.save_accounts();
            app.ui.global::<Forms>().set_total(tr!("Accounts: {}   •   Robux in total: {}", accounts.len(), number(robux)).into());
            Ok(())
        });
    }

    // ---------- Кольори ----------

    /// Зміни видно одразу. «Скасувати» повертає попередні.
    pub fn open_theme(&self) {
        let theme = Theme::from(&self.model.settings.borrow());
        self.forms.theme_before.set(Some(theme));
        self.try_theme(theme);
        self.open_form(Form::Theme, "");
    }

    fn try_theme(&self, theme: Theme) {
        self.show_colors(&theme);
        self.ui.global::<Forms>().set_colors(ModelRc::new(VecModel::from_iter(theme.colors())));
    }

    /// Кольори, які зараз показує форма.
    fn tried_theme(&self) -> Theme {
        let colors = self.ui.global::<Forms>().get_colors();
        let rgb = |c: Color| [c.red(), c.green(), c.blue()];
        Theme {
            shades: std::array::from_fn(|i| slint::Model::row_data(&colors, i).map(rgb).unwrap_or_default()),
            plain: self.forms.theme_before.get().is_some_and(|t| t.plain),
        }
    }

    /// Квадратик на сторінці налаштувань.
    pub fn pick_theme(&self) {
        let index = self.ui.global::<Live>().get_theme();
        let (themes, _) = Theme::choice(&self.model.settings.borrow());
        if let Some((_, theme)) = usize::try_from(index).ok().and_then(|i| themes.get(i)) {
            theme.write(&mut self.model.settings.borrow_mut());
            self.save_settings();
            self.show_theme();
        }
    }

    fn pick_color(self: &Rc<Self>, index: i32) {
        let form = self.forms.form.get();
        self.run(|app| async move {
            let slot = index.max(0) as usize;
            let Some(before) = app.tried_theme().shades.get(slot).copied() else { return Ok(()) };
            let Some(color) = dialogs::pick_color(app.handle(), before).await else { return Ok(()) };
            if app.is_form(form) {
                app.try_color(slot, color);
            }
            Ok(())
        });
    }

    pub fn try_color(&self, slot: usize, color: Rgb) {
        let mut theme = self.tried_theme();
        theme.shades[slot] = color;
        self.try_theme(theme);
    }

    fn save_theme(&self) {
        let theme = self.tried_theme();
        self.forms.theme_before.take();
        theme.write(&mut self.model.settings.borrow_mut());
        self.save_settings();
        self.show_theme();
        self.close_form();
    }
}

fn privacy_row(s: &PrivacySetting) -> PrivacyRow {
    PrivacyRow {
        title: word(&s.name).into(),
        options: strings(s.options.iter().map(|o| word(o))),
        index: s.options.iter().position(|o| *o == s.current).map_or(-1, |i| i as i32),
    }
}
