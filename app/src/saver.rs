//! Зберігає файли у фоні: повільний диск не має зупиняти вікно.

use rbx_core::tr;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use rbx_core::storage::Storage;
use rbx_core::{Account, AppSettings};

use crate::tasks::work;
use crate::win::system::Dpapi;
use crate::{app, log};

#[derive(Default)]
struct Queue {
    accounts: Option<Vec<Account>>,
    settings: Option<AppSettings>,
    busy: bool,
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    done: Condvar,
}

impl Shared {
    fn queue(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub struct Saver {
    storage: Arc<Storage<Dpapi>>,
    shared: Arc<Shared>,
}

impl Saver {
    pub fn new(storage: Storage<Dpapi>) -> Self {
        Self { storage: Arc::new(storage), shared: Arc::default() }
    }

    pub fn accounts(&self, accounts: &[Account]) {
        self.add(|q| q.accounts = Some(accounts.to_vec()));
    }

    pub fn settings(&self, settings: &AppSettings) {
        self.add(|q| q.settings = Some(settings.clone()));
    }

    fn add(&self, change: impl FnOnce(&mut Queue)) {
        let mut queue = self.shared.queue();
        change(&mut queue);
        // Пише завжди хтось один: інакше старіші дані могли б лягти поверх новіших.
        if std::mem::replace(&mut queue.busy, true) {
            return;
        }
        drop(queue);
        let (storage, shared) = (self.storage.clone(), self.shared.clone());
        drop(work(move || write(&storage, &shared)));
    }

    /// Чекає, доки все збережеться: програма закривається.
    pub fn finish(&self) {
        drop(self.shared.done.wait_timeout_while(self.shared.queue(), Duration::from_secs(10), |q| q.busy));
    }
}

fn write(storage: &Storage<Dpapi>, shared: &Shared) {
    loop {
        let (accounts, settings) = {
            let mut queue = shared.queue();
            let next = (queue.accounts.take(), queue.settings.take());
            if next.0.is_none() && next.1.is_none() {
                queue.busy = false;
                shared.done.notify_all();
                return;
            }
            next
        };
        let accounts = accounts.map_or(Ok(()), |a| storage.save_accounts(&a));
        let settings = settings.map_or(Ok(()), |s| storage.save_settings(&s));
        if let Err(e) = accounts.and(settings) {
            log::trace(&format!("Not saved: {e}"));
            // Людина має знати, що після перезапуску програми зміни можуть зникнути.
            let _ = slint::invoke_from_event_loop(|| app::with(|_| log::write(tr!("Could not save the data to disk. Check that there is free space."))));
        }
    }
}
