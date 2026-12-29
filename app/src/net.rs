//! Запити до Roblox: кожен виконується в іншому потоці, тому вікно програми не завмирає.

use rbx_core::api::{Result, RobloxApi};
use rbx_core::squad::SquadApi;
use rbx_core::target::ServerRef;
use rbx_core::{Account, Cancel, LaunchTarget};

use crate::tasks::{work, Work};

#[derive(Clone)]
pub struct Net(RobloxApi);

impl Net {
    pub fn new(api: RobloxApi) -> Self {
        Self(api)
    }

    /// Ті самі запити, але вони припиняються разом із дією.
    pub fn with_cancel(&self, cancel: &Cancel) -> Self {
        Self(self.0.with_cancel(cancel))
    }

    pub fn ask<T: Send + 'static>(&self, question: impl FnOnce(&RobloxApi) -> T + Send + 'static) -> Work<T> {
        let api = self.0.clone();
        work(move || question(&api))
    }
}

impl SquadApi for Net {
    async fn ticket(&self, account: &Account) -> Result<String> {
        let account = account.clone();
        self.ask(move |api| api.ticket(&account)).await
    }
    async fn current_server(&self, account: &Account, place: i64) -> Result<Option<ServerRef>> {
        let account = account.clone();
        self.ask(move |api| api.current_server(&account, place)).await
    }
    async fn resolve_share(&self, account: &Account, code: &str) -> Result<LaunchTarget> {
        let (account, code) = (account.clone(), code.to_owned());
        self.ask(move |api| api.resolve_share(&account, &code)).await
    }
}
