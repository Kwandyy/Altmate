//! Перевірка, чи є новіша версія. Сама програма нічого не завантажує й не встановлює.

use rbx_core::tr;
use std::rc::Rc;
use std::time::{Duration, Instant};

use rbx_core::api::{Request, Result};
use rbx_core::updates;
use rbx_ui::Live;
use slint::ComponentHandle;

use crate::app::App;
use crate::log;
use crate::tasks::work;
use crate::win::system;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

impl App {
    /// Раз на добу, якщо вказано, де шукати.
    pub fn check_updates_daily(self: &Rc<Self>) {
        let due = self.next_update_check.get();
        if Instant::now() < due || self.model.settings.borrow().update_from.is_empty() {
            return;
        }
        self.next_update_check.set(Instant::now() + DAY);
        self.run(|app| async move {
            // Немає інтернету чи сховища: спробуємо завтра, а людину не турбуємо.
            if let Err(e) = app.check_updates().await {
                log::trace(&format!("Updates: {e}"));
            }
            Ok(())
        });
    }

    /// Кнопка «Перевірити зараз».
    pub async fn check_updates_now(&self) -> Result<()> {
        if !self.check_updates().await? {
            log::write(tr!("Updates: version {} is the newest.", VERSION));
            self.tell(tr!("You have the newest version: {}.", VERSION)).await;
        }
        Ok(())
    }

    /// Повертає true, якщо є новіша версія.
    async fn check_updates(&self) -> Result<bool> {
        let from = self.model.settings.borrow().update_from.clone();
        if from.is_empty() {
            return Err(tr!("First enter where to look for new versions: a link to a GitHub repository.").into());
        }
        let repository = updates::repository(&from).ok_or(tr!("This does not look like a GitHub repository. Example: https://github.com/owner/name"))?;
        let (http, url) = (self.http.clone(), updates::question(&repository));
        let request = Request { method: "GET", url, headers: vec![("Accept", "application/vnd.github+json".into())], body: None };
        let answer = work(move || http.send(&request)).await.map_err(|_| tr!("Could not connect to GitHub. Check your internet connection."))?;
        match answer.status {
            200 => {}
            404 => return Err(tr!("There is no such repository, or it has no releases yet.").into()),
            code => return Err(tr!("GitHub did not answer about a new version (code {}). Try later.", code).into()),
        }
        let newer = updates::newer(&answer.body, VERSION);
        let text = newer.as_ref().map(|v| tr!("There is a new version {}. You have {}.", v, VERSION)).unwrap_or_default();
        let live = self.ui.global::<Live>();
        if newer.is_some() && live.get_update().as_str() != text {
            log::write(&text);
            self.tell_in_tray(text.as_str());
        }
        live.set_update(text.into());
        Ok(newer.is_some())
    }

    /// Відкриває сторінку, з якої людина сама завантажить нову версію.
    pub fn open_update(&self) {
        if let Some(repository) = updates::repository(&self.model.settings.borrow().update_from) {
            system::open(&updates::page(&repository));
        }
    }
}
