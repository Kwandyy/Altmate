//! Вибрані рядки списку: клік, Ctrl, Shift, стрілки.

#[derive(Clone, Debug)]
pub struct Selection<K> {
    chosen: Vec<K>,
    /// Рядок, від якого рахує Shift.
    anchor: Option<K>,
    /// Рядок, від якого рухаються стрілки.
    last: Option<K>,
    many: bool,
}

impl<K: Clone + PartialEq> Selection<K> {
    /// `many`: можна вибрати кілька рядків.
    pub fn new(many: bool) -> Self {
        Self { chosen: vec![], anchor: None, last: None, many }
    }

    pub fn has(&self, key: &K) -> bool {
        self.chosen.contains(key)
    }

    /// Вибрані рядки в тому порядку, у якому вони йдуть у списку.
    pub fn chosen(&self, keys: &[K]) -> Vec<K> {
        keys.iter().filter(|k| self.has(k)).cloned().collect()
    }

    pub fn select(&mut self, key: Option<K>) {
        self.chosen = key.iter().cloned().collect();
        self.anchor = key.clone();
        self.last = key;
    }

    /// Забуває рядки, яких у списку вже немає.
    pub fn keep(&mut self, keys: &[K]) {
        self.chosen.retain(|k| keys.contains(k));
        for mark in [&mut self.anchor, &mut self.last] {
            if mark.as_ref().is_some_and(|k| !keys.contains(k)) {
                *mark = None;
            }
        }
    }

    pub fn press(&mut self, keys: &[K], row: usize, control: bool, shift: bool) {
        let Some(key) = keys.get(row) else { return };
        let from = self.anchor.as_ref().and_then(|a| keys.iter().position(|k| k == a));
        match from {
            Some(from) if self.many && shift => {
                self.chosen = keys[from.min(row)..=from.max(row)].to_vec();
                self.last = Some(key.clone());
            }
            _ if self.many && control => {
                match self.chosen.iter().position(|k| k == key) {
                    Some(at) => drop(self.chosen.remove(at)),
                    None => self.chosen.push(key.clone()),
                }
                (self.anchor, self.last) = (Some(key.clone()), Some(key.clone()));
            }
            _ => self.select(Some(key.clone())),
        }
    }

    /// Стрілки: крок угору або вниз. Нуль вибирає все. Повертає рядок, який треба показати.
    pub fn step(&mut self, keys: &[K], step: i32) -> Option<usize> {
        if step == 0 {
            if self.many {
                self.chosen = keys.to_vec();
            }
            return None;
        }
        let end = keys.len().checked_sub(1)?;
        let row = match self.last.as_ref().and_then(|l| keys.iter().position(|k| k == l)) {
            Some(at) => at.saturating_add_signed(step as isize).min(end),
            None if step > 0 => 0,
            None => end,
        };
        self.select(Some(keys[row].clone()));
        Some(row)
    }
}
