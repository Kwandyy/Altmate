//! Значок біля годинника: що в його меню і коли програма ховається туди.

use rbx_core::tr;
use std::cell::RefCell;
use std::rc::Rc;

use rbx_core::{Account, TrayMode};
use rbx_ui::Do;
use slint::ComponentHandle;

use crate::app::{from_thread, App};
use crate::menu::{Action, Entry};
use crate::win::frame;
use crate::win::tray::{Event, Item, Tray};

const TITLE: &str = "Altmate";

#[derive(Default)]
pub struct State {
    icon: RefCell<Option<Tray>>,
    /// Дії пунктів меню, яке зараз відкрите.
    actions: RefCell<Vec<Option<Action>>>,
    tip: RefCell<String>,
}

fn plain(entry: Entry, actions: &mut Vec<Option<Action>>) -> Item {
    let id = entry.action.map(|action| {
        actions.push(Some(action));
        actions.len() - 1
    });
    let more = entry.more.into_iter().map(|e| plain(e, actions)).collect();
    Item { text: entry.item.text.into(), id, enabled: entry.item.enabled, more }
}

impl App {
    fn tray_mode(&self) -> TrayMode {
        self.model.settings.borrow().tray
    }

    /// Ставить або прибирає значок, як сказано в налаштуваннях.
    pub fn set_tray(&self) {
        let on = self.tray_mode() != TrayMode::Off;
        if on == self.tray.icon.borrow().is_some() {
            return;
        }
        let icon = if on { Tray::new(self.tray_tip(), |event| from_thread(move |app| app.tray_event(event))) } else { None };
        self.tray.icon.replace(icon);
        if !on {
            self.show_window(true);
        }
    }

    /// Прибирає значок, коли програма закривається.
    pub fn remove_tray(&self) {
        self.tray.icon.take();
    }

    fn tray_tip(&self) -> String {
        let open = self.model.accounts.borrow().iter().filter(|a| self.supervisor.is_open(a.user_id)).count();
        if open > 0 { format!("{TITLE}\n{}", tr!("Running: {}", open)) } else { TITLE.into() }
    }

    pub fn show_tray_tip(&self) {
        let tip = self.tray_tip();
        if let Some(icon) = self.tray.icon.borrow().as_ref().filter(|_| *self.tray.tip.borrow() != tip) {
            icon.set_tip(tip.clone());
            self.tray.tip.replace(tip);
        }
    }

    fn tray_event(self: &Rc<Self>, event: Event) {
        if self.closing.is_cancelled() {
            return;
        }
        match event {
            Event::Open => frame::bring_to_front(self.handle()),
            Event::Menu => {
                let mut actions = vec![];
                let items = self.tray_menu().into_iter().map(|e| plain(e, &mut actions)).collect();
                self.tray.actions.replace(actions);
                if let Some(icon) = self.tray.icon.borrow().as_ref() {
                    icon.menu(items);
                }
            }
            Event::Chosen(id) => {
                let action = self.tray.actions.borrow_mut().get_mut(id).and_then(Option::take);
                if let Some(action) = action {
                    action(self);
                }
            }
        }
    }

    fn tray_menu(&self) -> Vec<Entry> {
        let accounts = self.visible_everywhere();
        let running = self.is_running();
        let one = |a: &Account, action: fn(&Rc<App>, Account)| {
            let account = a.clone();
            Entry::new(self.model.shown(a), move |app| action(app, account))
        };
        let submenu = |text: &str, entries: Vec<Entry>, empty: &str| {
            let on = !entries.is_empty();
            Entry::more(text, if on { entries } else { vec![Entry::note(empty)] }).enabled(on)
        };
        let checked = self.with_checks().len();
        let launch = if running {
            Entry::new(tr!("Stop launching"), |app| app.launch(vec![]))
        } else {
            Entry::new(tr!("Launch selected: {}", checked), |app| app.launch(app.with_checks())).enabled(checked > 0)
        };
        // Поки триває запуск, другий не почнеться.
        let closed = accounts.iter().filter(|a| !running && !self.supervisor.is_open(a.user_id));
        let start = closed.map(|a| one(a, |app, a| app.launch(vec![a]))).collect();
        let mut stop: Vec<Entry> = accounts.iter().filter(|a| self.can_close(a)).map(|a| one(a, |app, a| app.close_from_tray(vec![a]))).collect();
        if stop.len() > 1 {
            stop.push(Entry::line());
            stop.push(Entry::new(tr!("All"), |app| app.run(|app| async move { app.close_everything().await })));
        }
        let presets = self.model.settings.borrow().presets.clone();
        let presets = presets.into_iter().map(|p| Entry::new(&p.name.clone(), move |app| app.run_preset(p)).enabled(!running)).collect();
        vec![
            Entry::new(tr!("Open Altmate"), |app| app.tray_event(Event::Open)),
            Entry::line(),
            launch,
            submenu(tr!("Launch"), start, tr!("Nothing to launch")),
            submenu(tr!("Close"), stop, tr!("Nothing is open")),
            submenu(tr!("Preset"), presets, tr!("No presets")),
            Entry::line(),
            Entry::new(tr!("Arrange windows"), |app| app.act(Do::Arrange)),
            Entry::new(tr!("Free up memory"), |app| app.act(Do::CleanMemory)),
            Entry::line(),
            Entry::new(tr!("Exit"), App::close),
        ]
    }

    fn close_from_tray(self: &Rc<Self>, accounts: Vec<Account>) {
        self.run(|app| async move {
            app.close_accounts(accounts).await;
            Ok(())
        });
    }

    // ---------- Сховане вікно ----------

    fn can_hide(&self) -> bool {
        self.tray.icon.borrow().as_ref().is_some_and(Tray::is_shown)
    }

    pub fn is_hidden(&self) -> bool {
        frame::is_hidden(self.handle())
    }

    /// Вікно щойно згорнули.
    pub fn minimized(&self) {
        if self.tray_mode() == TrayMode::Minimize && self.ui.window().is_minimized() {
            self.hide();
        }
    }

    /// Хрестик на вікні: закрити програму чи лише сховати її.
    pub fn close_or_hide(self: &Rc<Self>) {
        if self.tray_mode() != TrayMode::Close || !self.hide() {
            self.close();
        }
    }

    fn hide(&self) -> bool {
        if !self.can_hide() || self.closing.is_cancelled() {
            return false;
        }
        frame::hide(self.handle());
        let told = std::mem::replace(&mut self.model.settings.borrow_mut().tray_told, true);
        if !told {
            self.save_settings();
            self.tell_in_tray(tr!("The app keeps running. Click the icon to open it, or right-click to launch or close accounts."));
        }
        true
    }

    /// Показує вікно, якщо воно сховане чи згорнуте, або згортає його.
    pub fn show_window(&self, on: bool) {
        if on {
            frame::reveal(self.handle());
        } else if !self.ui.window().is_minimized() {
            self.ui.window().set_minimized(true);
        }
    }

    /// Важлива звістка, поки вікна не видно.
    pub fn tell_in_tray(&self, text: impl Into<String>) {
        if self.is_hidden() {
            if let Some(icon) = self.tray.icon.borrow().as_ref() {
                icon.balloon(TITLE, text.into());
            }
        }
    }

}
