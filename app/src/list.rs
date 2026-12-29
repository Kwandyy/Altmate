//! Списки вікна: що в них показано і які рядки вибрані.

use std::cell::RefCell;
use std::rc::Rc;

use rbx_core::selection::Selection;
use rbx_ui::{AccountRow, TableRow, Tile};
use slint::{Model as _, ModelRc, VecModel};

/// Рядок, який уміє показати, що його вибрано.
pub trait Row: Clone + PartialEq + 'static {
    fn mark(&mut self, on: bool);
}

impl Row for AccountRow {
    fn mark(&mut self, on: bool) {
        self.on = on;
    }
}
impl Row for TableRow {
    fn mark(&mut self, on: bool) {
        self.on = on;
    }
}
impl Row for Tile {
    fn mark(&mut self, on: bool) {
        self.on = on;
    }
}

/// `K`: за чим упізнати рядок, коли список оновився.
pub struct List<K, R> {
    keys: RefCell<Vec<K>>,
    picked: RefCell<Selection<K>>,
    rows: Rc<VecModel<R>>,
}

impl<K: Clone + PartialEq, R: Row> List<K, R> {
    fn new(many: bool) -> Self {
        Self { keys: RefCell::default(), picked: RefCell::new(Selection::new(many)), rows: Rc::default() }
    }

    /// Список, у якому можна вибрати кілька рядків.
    pub fn many() -> Self {
        Self::new(true)
    }

    pub fn single() -> Self {
        Self::new(false)
    }

    pub fn model(&self) -> ModelRc<R> {
        self.rows.clone().into()
    }

    /// Показує рядки. Вибір лишається, а те, що не змінилося, не перемальовується.
    pub fn show(&self, rows: impl IntoIterator<Item = (K, R)>) {
        let (keys, mut rows): (Vec<K>, Vec<R>) = rows.into_iter().unzip();
        let mut picked = self.picked.borrow_mut();
        picked.keep(&keys);
        keys.iter().zip(&mut rows).for_each(|(k, r)| r.mark(picked.has(k)));
        drop(picked);
        self.keys.replace(keys);
        sync(&self.rows, rows);
    }

    /// Змінює один рядок, наприклад коли завантажилася його картинка.
    pub fn update(&self, key: &K, change: impl FnOnce(&mut R)) {
        let at = self.keys.borrow().iter().position(|k| k == key);
        if let Some((at, mut row)) = at.and_then(|i| Some((i, self.rows.row_data(i)?))) {
            change(&mut row);
            self.rows.set_row_data(at, row);
        }
    }

    /// Рядок, показаний зараз.
    pub fn row(&self, key: &K) -> Option<R> {
        self.rows.row_data(self.keys.borrow().iter().position(|k| k == key)?)
    }

    pub fn key(&self, row: i32) -> Option<K> {
        self.keys.borrow().get(usize::try_from(row).ok()?).cloned()
    }

    pub fn keys(&self) -> Vec<K> {
        self.keys.borrow().clone()
    }

    pub fn chosen(&self) -> Vec<K> {
        self.picked.borrow().chosen(&self.keys.borrow())
    }

    pub fn first(&self) -> Option<K> {
        self.chosen().into_iter().next()
    }

    pub fn select(&self, key: Option<K>) {
        self.picked.borrow_mut().select(key);
        self.mark();
    }

    pub fn press(&self, row: i32, control: bool, shift: bool) {
        if let Ok(row) = usize::try_from(row) {
            self.picked.borrow_mut().press(&self.keys.borrow(), row, control, shift);
            self.mark();
        }
    }

    /// Повертає рядок, який треба показати, або -1.
    pub fn step(&self, step: i32) -> i32 {
        let row = self.picked.borrow_mut().step(&self.keys.borrow(), step);
        self.mark();
        row.map_or(-1, |r| r as i32)
    }

    fn mark(&self) {
        let picked = self.picked.borrow();
        for (i, key) in self.keys.borrow().iter().enumerate() {
            let Some(old) = self.rows.row_data(i) else { return };
            let mut row = old.clone();
            row.mark(picked.has(key));
            if row != old {
                self.rows.set_row_data(i, row);
            }
        }
    }
}

/// Вносить у список лише відмінності.
pub fn sync<T: Clone + PartialEq + 'static>(model: &VecModel<T>, rows: Vec<T>) {
    let count = rows.len();
    for (i, row) in rows.into_iter().enumerate() {
        match model.row_data(i) {
            Some(old) if old == row => {}
            Some(_) => model.set_row_data(i, row),
            None => model.push(row),
        }
    }
    while model.row_count() > count {
        model.remove(model.row_count() - 1);
    }
}

/// Рядок таблиці з клітинок зліва направо.
pub fn table_row<const N: usize>(cells: [String; N]) -> TableRow {
    let mut cells = cells.into_iter().map(slint::SharedString::from);
    let mut next = || cells.next().unwrap_or_default();
    TableRow { a: next(), b: next(), c: next(), d: next(), e: next(), f: next(), on: false }
}
