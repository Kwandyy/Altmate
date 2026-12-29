use std::time::Duration;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::models::or_default;

/// MoveTo: частка вікна. MoveBy: зсув у пікселях, так Roblox обертає камеру.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepKind {
    KeyDown,
    KeyUp,
    MouseDown,
    MouseUp,
    Wheel,
    MoveTo,
    MoveBy,
}

impl StepKind {
    const ALL: [StepKind; 7] = [Self::KeyDown, Self::KeyUp, Self::MouseDown, Self::MouseUp, Self::Wheel, Self::MoveTo, Self::MoveBy];
}

impl Serialize for StepKind {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_u8(*self as u8)
    }
}
impl<'de> Deserialize<'de> for StepKind {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let i = u64::deserialize(d)?;
        Self::ALL.get(i as usize).copied().ok_or_else(|| serde::de::Error::custom("unknown macro step"))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct MacroStep {
    #[serde(default)]
    pub delay_ms: i32,
    pub kind: StepKind,
    /// Клавіша, кнопка миші (0 ліва, 1 права, 2 середня) або прокрутка.
    #[serde(default)]
    pub code: i32,
    /// Місце миші як частка ширини вікна, тому макрос працює у вікні будь-якого розміру.
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
}

impl MacroStep {
    pub fn new(delay_ms: i32, kind: StepKind, code: i32) -> Self {
        Self { delay_ms, kind, code, x: 0.0, y: 0.0 }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Macro {
    #[serde(deserialize_with = "or_default")]
    pub name: String,
    #[serde(deserialize_with = "or_default")]
    pub steps: Vec<MacroStep>,
}

impl Macro {
    /// Читає макрос із файлу. Неможливі значення відкидає.
    pub fn parse(json: &str) -> Option<Self> {
        let mut m: Self = serde_json::from_str(json.trim_start_matches('\u{feff}')).ok()?;
        if m.steps.is_empty() || m.steps.iter().any(|s| !s.x.is_finite() || !s.y.is_finite()) {
            return None;
        }
        for s in &mut m.steps {
            s.delay_ms = s.delay_ms.clamp(0, 60_000);
        }
        Some(m)
    }

    pub fn length(&self) -> Duration {
        Duration::from_millis(self.steps.iter().map(|s| s.delay_ms.max(0) as u64).sum())
    }
}
