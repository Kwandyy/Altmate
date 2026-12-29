use serde::{Deserialize, Serialize};

use crate::models::WindowPlace;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Size {
    pub width: i32,
    pub height: i32,
}

impl Size {
    pub const fn new(width: i32, height: i32) -> Self {
        Self { width, height }
    }
    fn same(self, other: Self) -> bool {
        (self.width - other.width).abs() <= 2 && (self.height - other.height).abs() <= 2
    }
}

/// Як розкладати вікна. 0 стовпців або рядків означає «підібрати автоматично».
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct LayoutOptions {
    /// Розмір гри у вікні, без рамки. 0 означає «як у Roblox».
    pub width: i32,
    pub height: i32,
    pub columns: i32,
    pub rows: i32,
    pub gap: i32,
    pub monitor: i32,
    pub borderless: bool,
    #[serde(rename = "TopMost")]
    pub topmost: bool,
}

fn up(a: i32, b: i32) -> i32 {
    (a + b - 1) / b
}

impl LayoutOptions {
    pub const MIN: Size = Size::new(200, 150);
    pub const MAX: Size = Size::new(7680, 4320);

    pub fn has_size(&self) -> bool {
        self.width > 0 && self.height > 0
    }

    pub fn size(&self) -> Size {
        Size::new(self.width, self.height)
    }

    pub fn normalized(self) -> Self {
        if !self.has_size() {
            return Self { width: 0, height: 0, ..self };
        }
        Self { width: self.width.clamp(Self::MIN.width, Self::MAX.width), height: self.height.clamp(Self::MIN.height, Self::MAX.height), ..self }
    }

    pub fn grid(&self, count: usize) -> (i32, i32) {
        let count = count.max(1) as i32;
        let columns = if self.columns > 0 {
            self.columns
        } else if self.rows > 0 {
            up(count, self.rows)
        } else {
            f64::from(count).sqrt().ceil() as i32
        };
        (columns, self.rows.max(up(count, columns)))
    }

    /// `frame`: скільки рамка вікна додає до розміру гри.
    pub fn cells(&self, count: usize, area: WindowPlace, frame: Size) -> Vec<WindowPlace> {
        let gap = self.gap;
        let (mut columns, mut rows) = self.grid(count);
        // Коли місця мало, вікна заданого розміру перекривають одне одного, але лишаються на екрані.
        let step = |size: i32, space: i32, n: i32| if n < 2 { 0 } else { ((space - 2 * gap - size) / (n - 1)).clamp(0, (size + gap).max(0)) };
        let (w, h) = if self.has_size() {
            (self.width + frame.width, self.height + frame.height)
        } else {
            ((area.width - gap * (columns + 1)) / columns, (area.height - gap * (rows + 1)) / rows)
        };
        // Сітка, у якій вікна найменше перекривають одне одного; з рівних та, що ближча до квадрата.
        if self.has_size() && self.columns == 0 && self.rows == 0 {
            let seen = |size: i32, space: i32, n: i32| if n < 2 { 1.0 } else { (f64::from(step(size, space, n)) / f64::from(size)).min(1.0) };
            let (square, all) = (columns, count.max(1) as i32);
            let mut best = -1.0;
            for c in 1..=all {
                let score = seen(w, area.width, c) * seen(h, area.height, up(all, c));
                if score > best || (score == best && (c - square).abs() < (columns - square).abs()) {
                    (best, columns) = (score, c);
                }
            }
            rows = up(all, columns);
        }
        // Від'ємний крок неможливий: у вузькій зоні клітинка не може бути ширшою за неї саму.
        let (w, h) = (w.max(1), h.max(1));
        let (right, down) = (step(w, area.width, columns), step(h, area.height, rows));
        (0..count as i32).map(|i| WindowPlace::new(area.x + gap + i % columns * right, area.y + gap + i / columns * down, w, h)).collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SizeStep {
    Fine,
    Resize,
    DropFrame,
    GiveUp,
}

/// Вирішує, чи повертати вікну розмір. Замале вікно Roblox сам збільшує до свого найменшого,
/// а гравець має право змінити розмір руками.
#[derive(Clone, Debug)]
pub struct SizeKeeper {
    wanted: Size,
    grown: Size,
    /// Що Roblox ставив під час завантаження: найменший розмір може залежати від масштабу екрана.
    seen: Size,
    misses: i32,
    done: bool,
}

impl SizeKeeper {
    pub const ROBLOX_MINIMUM: Size = Size::new(800, 600);
    const PATIENCE: i32 = 4;

    pub fn new(wanted: Size) -> Self {
        let grown = Size::new(wanted.width.max(Self::ROBLOX_MINIMUM.width), wanted.height.max(Self::ROBLOX_MINIMUM.height));
        Self { wanted, grown, seen: Size::default(), misses: 0, done: false }
    }

    pub fn wanted(&self) -> Size {
        self.wanted
    }

    /// `loading`: гра ще завантажується, тож будь-який інший розмір поставив Roblox, а не гравець.
    pub fn check(&mut self, now: Size, loading: bool) -> SizeStep {
        if self.done {
            return SizeStep::Fine;
        }
        if now.same(self.wanted) {
            self.misses = 0;
            return SizeStep::Fine;
        }
        if loading {
            self.seen = now;
        } else if !now.same(self.grown) && !now.same(self.seen) {
            self.done = true;
            return SizeStep::Fine;
        }
        self.misses += 1;
        if self.misses <= Self::PATIENCE {
            return SizeStep::Resize;
        }
        // Вікно без рамки Windows не питає про найменший розмір.
        if self.misses <= 2 * Self::PATIENCE {
            return SizeStep::DropFrame;
        }
        self.done = true;
        SizeStep::GiveUp
    }
}
