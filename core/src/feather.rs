//! «Пір'їнка»: легкий режим для слабких комп'ютерів, який вмикає все потрібне одразу й уміє все повернути.

use serde::{Deserialize, Serialize};

use crate::graphics::GraphicsOptions;
use crate::memory;
use crate::models::{or_default, AppSettings};

macro_rules! light {
    ($($mine:ident: $kind:ty = $($theirs:ident).+;)*) => {
        /// Налаштування, якими керує «Пір'їнка».
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(rename_all = "PascalCase", default)]
        pub struct Light { $(pub $mine: $kind),* }

        impl Light {
            fn of(s: &AppSettings) -> Self {
                Self { $($mine: s.$($theirs).+),* }
            }

            fn put(self, s: &mut AppSettings) {
                $(s.$($theirs).+ = self.$mine;)*
            }

            /// Повертає `before` там, де досі стоїть те, що поставила «Пір'їнка».
            fn undo(self, Feather { before, set }: Feather) -> Self {
                Self { $($mine: if self.$mine == set.$mine { before.$mine } else { self.$mine }),* }
            }
        }
    };
}

light! {
    quality: i32 = graphics.quality;
    textures: i32 = graphics.textures;
    smoothing: i32 = graphics.smoothing;
    no_grass: bool = graphics.no_grass;
    simple_shapes: bool = graphics.simple_shapes;
    pause_light: bool = graphics.pause_light;
    gray_sky: bool = graphics.gray_sky;
    fps_cap: i32 = fps_cap;
    background_fps: i32 = background_fps;
    width: i32 = layout.width;
    height: i32 = layout.height;
    max_clients: i32 = max_clients;
    economy: bool = economy;
    max_alts: bool = max_alts;
    slow_background: bool = slow_background;
    trim_background: bool = trim_background;
}

/// Увімкнена «Пір'їнка»: що було до неї і що вона поставила.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Feather {
    #[serde(deserialize_with = "or_default")]
    pub before: Light,
    #[serde(deserialize_with = "or_default")]
    pub set: Light,
}

impl Light {
    /// Найлегші налаштування для комп'ютера з такою пам'яттю.
    pub fn lightest(total_mb: i64) -> Self {
        let g = GraphicsOptions::ready()[2].1;
        Self {
            quality: g.quality,
            textures: g.textures,
            smoothing: g.smoothing,
            no_grass: g.no_grass,
            simple_shapes: g.simple_shapes,
            pause_light: g.pause_light,
            gray_sky: g.gray_sky,
            fps_cap: 20,
            background_fps: 15,
            width: 480,
            height: 320,
            max_clients: memory::reasonable_clients(total_mb) as i32,
            economy: true,
            max_alts: true,
            slow_background: true,
            trim_background: true,
        }
    }
}

impl AppSettings {
    pub fn turn_feather_on(&mut self, total_mb: i64) {
        if self.feather.is_none() {
            let (before, set) = (Light::of(self), Light::lightest(total_mb));
            set.put(self);
            self.feather = Some(Feather { before, set });
        }
    }

    /// Повертає все, як було. Те, що людина змінила вже після ввімкнення, лишається.
    pub fn turn_feather_off(&mut self) {
        let Some(feather) = self.feather.take() else { return };
        let now = Light::of(self);
        let mut back = now.undo(feather);
        // Ширина й висота змінюються лише разом.
        if (now.width, now.height) != (feather.set.width, feather.set.height) {
            (back.width, back.height) = (now.width, now.height);
        }
        back.put(self);
    }

    /// Виконує зміну так, ніби «Пір'їнки» немає, а потім кладе її зверху.
    pub fn under_feather(&mut self, change: impl FnOnce(&mut Self)) {
        let Some(feather) = self.feather else { return change(self) };
        self.turn_feather_off();
        change(self);
        let before = Light::of(self);
        feather.set.put(self);
        self.feather = Some(Feather { before, ..feather });
    }
}
