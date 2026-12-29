//! Сайт Roblox у вікнах програми: вхід в акаунт і сторінки під вибраним акаунтом.
//! Пароль бачить лише сайт Roblox, програма забирає тільки сесію.

use rbx_core::tr;
use std::rc::Rc;
use std::time::Duration;

use rbx_core::api::{ApiError, Result, RobloxUser};
use rbx_core::{Account, Session};

use crate::app::App;
use crate::log;
use crate::look::Theme;
use crate::win::frame;
use crate::win::web::{Host, Look, Page};

/// Скільки разів поспіль Roblox може не відповісти, перш ніж програма про це скаже.
const TRIES: usize = 5;

impl App {
    async fn open_site(&self, title: String, size: (i32, i32), modal: bool, url: &str, cookie: Option<&str>) -> Result<Option<Page>> {
        let theme = Theme::from(&*self.model.settings.borrow());
        let host = Host::new(self.handle(), Look { title, size, modal, colors: theme.caption() })?;
        frame::set_icon(host.window());
        let (back, text) = theme.caption();
        frame::set_caption(host.window(), !theme.is_light(), back, text);
        host.open(url, cookie).await
    }

    async fn who(&self, cookie: &str) -> Result<RobloxUser> {
        let visitor = Account { cookie: Session::new(cookie), ..Account::default() };
        self.net.with_cancel(&self.closing).ask(move |api| api.user(&visitor)).await
    }

    /// Хто увійшов і яка в нього сесія. Нічого, якщо вікно просто закрили.
    pub async fn login(&self) -> Result<Option<(RobloxUser, String)>> {
        let page = self.open_site(tr!("Sign in to Roblox").into(), (900, 720), true, "https://www.roblox.com/login", None).await?;
        let Some(page) = page else { return Ok(None) };
        let mut failed = 0;
        while page.wait(Duration::from_secs(1)).await {
            let Some(cookie) = page.session().await? else { continue };
            match self.who(&cookie).await {
                Ok(user) => return Ok(Some((user, cookie))),
                // Вхід ще не завершено, наприклад Roblox чекає код.
                Err(ApiError::SessionExpired) => failed = 0,
                Err(e) => {
                    failed += 1;
                    if failed == TRIES {
                        return Err(e);
                    }
                }
            }
        }
        Ok(None)
    }

    /// Показує сторінку під акаунтом, доки її не закриють: пароль, пошта, приватність, друзі.
    pub async fn show_site(self: &Rc<Self>, account: &Account, url: &str) -> Result<()> {
        let title = format!("Roblox: {}", self.model.shown(account));
        let page = self.open_site(title, (1100, 760), false, url, Some(&account.cookie.get())).await?;
        let Some(page) = page else { return Ok(()) };
        while page.loaded().await {
            // Після зміни пароля Roblox видає нову сесію, а стара перестає діяти.
            let Some(cookie) = page.session().await? else { continue };
            if cookie == account.cookie.get() {
                continue;
            }
            match self.who(&cookie).await {
                Err(ApiError::SessionExpired) => continue,
                Ok(user) if user.id != account.user_id => {
                    log::write(tr!("{}: another account signed in in the website window, so the saved session stays the same.", self.model.shown(account)));
                    continue;
                }
                _ => (),
            }
            account.cookie.set(cookie);
            self.save_accounts();
        }
        Ok(())
    }
}
