//! Випадні меню.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use rbx_ui::{Live, MenuItem};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::app::App;

pub type Action = Box<dyn FnOnce(&Rc<App>)>;

/// Пункт меню разом із тим, що він робить.
pub struct Entry {
    pub item: MenuItem,
    pub action: Option<Action>,
    pub more: Vec<Entry>,
}

impl Entry {
    pub fn new(text: impl Into<SharedString>, action: impl FnOnce(&Rc<App>) + 'static) -> Self {
        let item = MenuItem { text: text.into(), enabled: true, ..Default::default() };
        Self { item, action: Some(Box::new(action)), more: vec![] }
    }

    pub fn line() -> Self {
        Self { item: MenuItem { line: true, ..Default::default() }, action: None, more: vec![] }
    }

    /// Пояснення замість порожнього меню.
    pub fn note(text: &str) -> Self {
        Self { item: MenuItem { text: text.into(), ..Default::default() }, action: None, more: vec![] }
    }

    /// Пункт, який відкриває ще одне меню.
    pub fn more(text: &str, more: Vec<Entry>) -> Self {
        Self { item: MenuItem { text: text.into(), enabled: true, more: true, ..Default::default() }, action: None, more }
    }

    pub fn enabled(mut self, on: bool) -> Self {
        self.item.enabled = on;
        self
    }

    pub fn danger(mut self) -> Self {
        self.item.danger = true;
        self
    }
}

#[derive(Default)]
pub struct State {
    entries: RefCell<Vec<Entry>>,
    /// Пункт, чиє друге меню відкрите.
    side: Cell<usize>,
}

fn items(entries: &[Entry]) -> ModelRc<MenuItem> {
    Rc::new(VecModel::from_iter(entries.iter().map(|e| e.item.clone()))).into()
}

impl App {
    pub fn open_menu(&self, entries: Vec<Entry>) {
        let live = self.ui.global::<Live>();
        live.set_menu(items(&entries));
        live.set_submenu(ModelRc::default());
        self.menu.entries.replace(entries);
        live.set_menu_open(true);
    }

    pub fn open_submenu(&self, item: i32) {
        let entries = self.menu.entries.borrow();
        if let Some((at, entry)) = usize::try_from(item).ok().and_then(|i| Some((i, entries.get(i)?))) {
            self.menu.side.set(at);
            self.ui.global::<Live>().set_submenu(items(&entry.more));
        }
    }

    /// Стрілки в меню: наступний пункт, який можна вибрати, а за останнім знову перший.
    pub fn step_in_menu(&self, from: i32, step: i32, side: bool) -> i32 {
        let entries = self.menu.entries.borrow();
        let list: &[Entry] = if side { entries.get(self.menu.side.get()).map_or(&[], |e| &e.more) } else { &entries };
        let count = list.len() as i32;
        let start = if from < 0 && step < 0 { count } else { from };
        (1..=count).map(|n| (start + n * step).rem_euclid(count)).find(|i| list[*i as usize].item.enabled).unwrap_or(-1)
    }

    /// Відступ пункту від верху меню: рядок має 28 точок, лінія 9, поле 5.
    pub fn menu_top(&self, item: i32) -> f32 {
        let entries = self.menu.entries.borrow();
        5.0 + entries.iter().take(item.max(0) as usize).map(|e| if e.item.line { 9.0 } else { 28.0 }).sum::<f32>()
    }

    /// `side`: пункт вибрано у другому меню.
    pub fn choose_in_menu(self: &Rc<Self>, item: i32, side: bool) {
        let mut entries = self.menu.entries.take();
        if side {
            entries = entries.into_iter().nth(self.menu.side.get()).map(|e| e.more).unwrap_or_default();
        }
        let chosen = usize::try_from(item).ok().and_then(|i| entries.into_iter().nth(i)).filter(|e| e.item.enabled);
        if let Some(action) = chosen.and_then(|e| e.action) {
            action(self);
        }
    }
}
