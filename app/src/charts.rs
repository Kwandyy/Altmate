//! Графіки пам'яті й процесора за останню годину.

use rbx_core::tr;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::time::{Duration, Instant};

use rbx_core::history::{History, Load, Measure};
use rbx_core::text::{gigabytes, number, span, tenth};
use rbx_ui::{Live, Series};
use slint::{ComponentHandle, ModelRc, VecModel};

use crate::app::App;
use crate::supervisor::limits;

const HOUR: Duration = Duration::from_secs(60 * 60);
/// Стільки різних кольорів має графік. Решта ліній сірі.
const COLORS: usize = 8;
/// Вікна, акаунт яких невідомий.
const UNKNOWN: i64 = 0;
/// Щойно відкрите вікно ще не встигли впізнати.
const NEW: Duration = Duration::from_secs(20);

pub struct State {
    history: RefCell<History<i64>>,
    start: Instant,
    /// Місце на графіку, на яке показує миша, у частках ширини. Від'ємне, якщо не показує.
    at: Cell<f32>,
    version: Cell<i32>,
    /// Що зараз намальовано: точка, місце миші, чи сховані ніки.
    shown: Cell<Option<(i32, f32, bool)>>,
}

impl Default for State {
    fn default() -> Self {
        Self { history: RefCell::new(History::new(limits().point, HOUR)), start: Instant::now(), at: Cell::new(-1.0), version: Cell::new(0), shown: Cell::new(None) }
    }
}

fn memory(mb: f32) -> String {
    if mb >= 1000.0 { tr!("{} GB", gigabytes(mb as i64)) } else { tr!("{} MB", number(mb as i64)) }
}

fn back(time: Duration) -> String {
    // Секунди важливі, лише поки часу минуло небагато.
    let whole = if time.as_secs() >= 120 { (time.as_secs() + 30) / 60 * 60 } else { time.as_secs() };
    tr!("{} ago", span(Duration::from_secs(whole)))
}

impl App {
    /// Додає щойно виміряне навантаження.
    pub fn note_load(&self) {
        let mut loads: HashMap<i64, Load> = HashMap::new();
        for u in self.usage.borrow().iter() {
            let owner = self.supervisor.owner(u.pid).map(|a| a.user_id);
            if owner.is_none() && u.age() < NEW {
                continue;
            }
            let load = loads.entry(owner.unwrap_or(UNKNOWN)).or_default();
            load.memory_mb += u.memory_mb as f32;
            load.cpu += self.cpu.borrow().get(&u.pid).copied().unwrap_or_default() as f32;
        }
        if self.charts.history.borrow_mut().add(self.charts.start.elapsed(), loads) {
            self.charts.version.set(self.charts.version.get() + 1);
        }
    }

    pub fn show_charts(&self) {
        let history = self.charts.history.borrow();
        let live = self.ui.global::<Live>();
        if live.get_chart_ready() != history.is_ready() {
            live.set_chart_ready(history.is_ready());
        }
        if !history.is_ready() {
            return;
        }
        let at = self.charts.at.get();
        let now = Some((self.charts.version.get(), at, self.model.settings.borrow().hide_usernames));
        if self.charts.shown.replace(now) == now {
            return;
        }
        let Some((place, past, loads)) = history.at(if at < 0.0 { 1.0 } else { at }) else { return };
        let loads: HashMap<i64, Load> = loads.into_iter().map(|(_, id, load)| (id, load)).collect();
        let name = |id: i64| self.model.find(id).map_or(tr!("unknown").into(), |a| self.model.shown(&a));
        let series = history.who().map(|(slot, id)| Series {
            id: id.to_string().into(),
            slot: if slot < COLORS { slot as i32 } else { -1 },
            name: name(id).into(),
            now: loads.get(&id).map_or(tr!("closed").into(), |l| format!("{}, {}%", memory(l.memory_mb), tenth(l.cpu.into()))).into(),
        });
        live.set_series(ModelRc::new(VecModel::from_iter(series)));
        live.set_chart_at(if at < 0.0 { -1.0 } else { place });
        live.set_chart_when(if at < 0.0 || past.is_zero() { tr!("Now").into() } else { back(past).into() });
        live.set_chart_from(back(history.span()).into());
        live.set_chart_memory(memory(history.top(Measure::Memory)).into());
        live.set_chart_cpu(format!("{}%", history.top(Measure::Cpu)).into());
        live.set_chart_version(self.charts.version.get());
    }

    /// Малює графіки заново, навіть якщо числа ті самі: змінилася мова.
    pub fn redraw_charts(&self) {
        self.charts.shown.take();
        self.show_charts();
    }

    pub fn point_at_chart(&self, part: f32) {
        self.charts.at.set(part);
        self.show_charts();
    }

    pub fn chart_line(&self, id: &str, cpu: bool, width: f32, height: f32) -> String {
        let what = if cpu { Measure::Cpu } else { Measure::Memory };
        id.parse().map_or(String::new(), |id| self.charts.history.borrow().line(id, what, width, height))
    }
}
