//! Пам'ять і процесор кожного акаунта за останню годину.

use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::time::Duration;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Load {
    pub memory_mb: f32,
    pub cpu: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Measure {
    Memory,
    Cpu,
}

impl Load {
    fn of(self, what: Measure) -> f32 {
        match what {
            Measure::Memory => self.memory_mb,
            Measure::Cpu => self.cpu,
        }
    }
}

struct Point<K> {
    /// Кінець проміжку, скільки часу минуло від запуску програми.
    at: Duration,
    loads: HashMap<K, Load>,
}

/// Тримає середні значення за короткі проміжки, тож пам'яті майже не займає.
pub struct History<K> {
    step: Duration,
    keep: Duration,
    points: VecDeque<Point<K>>,
    /// Сума вимірів теперішнього проміжку та їхня кількість.
    now: HashMap<K, (Load, f32)>,
    since: Duration,
    /// Хто який колір має. Місце звільняється, коли акаунт зникає з графіка.
    slots: Vec<Option<K>>,
}

impl<K: Copy + Eq + Hash> History<K> {
    pub fn new(step: Duration, keep: Duration) -> Self {
        Self { step, keep, points: VecDeque::new(), now: HashMap::new(), since: Duration::ZERO, slots: vec![] }
    }

    /// Додає вимір. Повертає true, коли на графіку з'явилася нова точка.
    pub fn add(&mut self, at: Duration, loads: impl IntoIterator<Item = (K, Load)>) -> bool {
        for (key, load) in loads {
            let (sum, count) = self.now.entry(key).or_default();
            sum.memory_mb += load.memory_mb;
            sum.cpu += load.cpu;
            *count += 1.0;
        }
        if at < self.since + self.step {
            return false;
        }
        self.since = at;
        let mean = |(key, (sum, n)): (K, (Load, f32))| (key, Load { memory_mb: sum.memory_mb / n, cpu: sum.cpu / n });
        let loads: HashMap<K, Load> = self.now.drain().map(mean).collect();
        self.points.push_back(Point { at, loads });
        while self.points.front().is_some_and(|p| p.at + self.keep < at) {
            self.points.pop_front();
        }
        self.recount();
        true
    }

    fn recount(&mut self) {
        let seen = |key: &K| self.points.iter().any(|p| p.loads.contains_key(key));
        self.slots.iter_mut().for_each(|slot| *slot = slot.take().filter(|k| seen(k)));
        let newest: Vec<K> = self.points.back().map(|p| p.loads.keys().copied().collect()).unwrap_or_default();
        for key in newest.into_iter().filter(|k| !self.slots.contains(&Some(*k))).collect::<Vec<_>>() {
            match self.slots.iter_mut().find(|s| s.is_none()) {
                Some(free) => *free = Some(key),
                None => self.slots.push(Some(key)),
            }
        }
        while self.slots.last().is_some_and(Option::is_none) {
            self.slots.pop();
        }
    }

    /// Хто є на графіку, разом із номером кольору.
    pub fn who(&self) -> impl Iterator<Item = (usize, K)> + '_ {
        self.slots.iter().enumerate().filter_map(|(i, k)| Some((i, (*k)?)))
    }

    /// Чи є що малювати: лінії потрібні принаймні дві точки.
    pub fn is_ready(&self) -> bool {
        self.points.len() > 1 && self.who().next().is_some()
    }

    fn ends(&self) -> (Duration, Duration) {
        (self.points.front().map_or(Duration::ZERO, |p| p.at), self.points.back().map_or(Duration::ZERO, |p| p.at))
    }

    /// Який час видно на графіку.
    pub fn span(&self) -> Duration {
        let (from, to) = self.ends();
        to - from
    }

    /// Верх шкали: кругле число, до якого вміщаються всі лінії.
    pub fn top(&self, what: Measure) -> f32 {
        let highest = self.points.iter().flat_map(|p| p.loads.values()).map(|l| l.of(what)).fold(0.0, f32::max);
        round_up(highest.max(if what == Measure::Cpu { 4.0 } else { 100.0 }))
    }

    /// Лінія одного акаунта в прямокутнику такого розміру, мовою SVG. Поки акаунт був закритий, у ній розрив.
    pub fn line(&self, key: K, what: Measure, width: f32, height: f32) -> String {
        let (top, span, (from, _)) = (self.top(what), self.span().as_secs_f32().max(0.001), self.ends());
        let (mut out, mut before) = (String::new(), None::<Duration>);
        for p in &self.points {
            let Some(load) = p.loads.get(&key) else {
                before = None;
                continue;
            };
            // Комп'ютер спав: того, чого не міряли, не домальовуємо.
            let joined = before.is_some_and(|b| p.at - b <= self.step * 3);
            before = Some(p.at);
            let (x, y) = ((p.at - from).as_secs_f32() / span * width, height - load.of(what) / top * height);
            out.push_str(&format!("{}{x:.1} {y:.1} ", if joined { 'L' } else { 'M' }));
        }
        out
    }

    /// Точка, найближча до цього місця графіка: де вона, коли це було та що показувала.
    pub fn at(&self, part: f32) -> Option<(f32, Duration, Vec<(usize, K, Load)>)> {
        let (from, to) = self.ends();
        let wanted = from.as_secs_f32() + self.span().as_secs_f32() * part.clamp(0.0, 1.0);
        let gap = |p: &&Point<K>| (p.at.as_secs_f32() - wanted).abs();
        let p = self.points.iter().min_by(|a, b| gap(a).total_cmp(&gap(b)))?;
        let loads = self.who().filter_map(|(i, k)| Some((i, k, *p.loads.get(&k)?))).collect();
        Some(((p.at - from).as_secs_f32() / self.span().as_secs_f32().max(0.001), to - p.at, loads))
    }
}

fn round_up(n: f32) -> f32 {
    let power = 10f32.powf(n.log10().floor());
    [1.0, 2.0, 4.0, 5.0, 8.0, 10.0].into_iter().map(|k| k * power).find(|v| *v >= n * 0.999).unwrap_or(10.0 * power)
}
