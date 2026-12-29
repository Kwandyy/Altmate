//! Кольори програми: готові теми та власні.

use rbx_core::{lang, mark, tr, AppSettings};
use rbx_ui::{Look, Swatch};
use slint::Color;

pub type Rgb = [u8; 3];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    /// Фон, поля та списки, кнопки, текст, головна кнопка.
    pub shades: [Rgb; 5],
    /// Рівний фон, без скляного відблиску.
    pub plain: bool,
}

const fn rgb(hex: u32) -> Rgb {
    [(hex >> 16) as u8, (hex >> 8) as u8, hex as u8]
}

const fn glass(back: u32, field: u32, button: u32, text: u32, accent: u32) -> Theme {
    Theme { shades: [rgb(back), rgb(field), rgb(button), rgb(text), rgb(accent)], plain: false }
}

const fn plain(back: u32, field: u32, button: u32, text: u32, accent: u32) -> Theme {
    Theme { plain: true, ..glass(back, field, button, text, accent) }
}

pub const READY: [(&str, Theme); 9] = [
    (mark!("Glass"), glass(0x0A0A0B, 0x161618, 0x4C4C52, 0xF4F4F5, 0xF4F4F5)),
    (mark!("White glass"), glass(0xD9D9DD, 0xFFFFFF, 0xFFFFFF, 0x111113, 0x111113)),
    (mark!("Black"), plain(0x000000, 0x121214, 0x46464C, 0xF2F2F3, 0xF2F2F3)),
    (mark!("White"), plain(0xFFFFFF, 0xF3F3F5, 0xC9C9D0, 0x111113, 0x111113)),
    (mark!("Gray"), plain(0x3A3A3E, 0x48484D, 0x74747C, 0xF5F5F6, 0xF5F5F6)),
    (mark!("Purple"), glass(0x16132A, 0x221D3D, 0x3D356B, 0xF0EEF8, 0x6F5FE8)),
    (mark!("Blue"), glass(0x16213A, 0x1F2D4D, 0x2B3D66, 0xE6ECF8, 0x3FA7F5)),
    (mark!("Green"), glass(0x0F1C16, 0x182A21, 0x2F5040, 0xE9F5EE, 0x4FCB8A)),
    (mark!("Red"), glass(0x1D0F12, 0x2B181C, 0x55303A, 0xF7ECEE, 0xD23B4E)),
];

pub fn parse(hex: &str) -> Option<Rgb> {
    let digits = hex.strip_prefix('#').filter(|d| d.len() == 6)?;
    u32::from_str_radix(digits, 16).ok().map(rgb)
}

fn hex([r, g, b]: Rgb) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

fn color([r, g, b]: Rgb) -> Color {
    Color::from_rgb_u8(r, g, b)
}

fn mix(a: Rgb, b: Rgb, part: f32) -> Rgb {
    std::array::from_fn(|i| (f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * part).round() as u8)
}

/// Яскравість кольору для ока, від 0 до 1.
fn brightness(c: Rgb) -> f32 {
    let [r, g, b] = c.map(|v| {
        let v = f32::from(v) / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    });
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

fn contrast(a: Rgb, b: Rgb) -> f32 {
    let (a, b) = (brightness(a), brightness(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

impl Theme {
    /// Зіпсований колір у файлі налаштувань замінює колір звичайної теми.
    pub fn from(s: &AppSettings) -> Self {
        let own = [&s.back_color, &s.field_color, &s.button_color, &s.text_color, &s.accent_color];
        let shades = std::array::from_fn(|i| parse(own[i]).unwrap_or(READY[0].1.shades[i]));
        let known = READY.iter().map(|(_, t)| *t).chain(Self::own(s)).find(|t| t.shades == shades);
        known.unwrap_or(Self { shades, plain: false })
    }

    /// Кольори, які людина склала сама. Лишаються під рукою, навіть коли вибрано готову тему.
    fn own(s: &AppSettings) -> Option<Self> {
        let mut words = s.own_theme.split(' ');
        let mut shades = [[0; 3]; 5];
        for shade in &mut shades {
            *shade = parse(words.next()?)?;
        }
        Some(Self { shades, plain: words.next() == Some("plain") })
    }

    pub fn write(&self, s: &mut AppSettings) {
        for theme in [Self::from(s), *self] {
            if !theme.is_ready() {
                s.own_theme = theme.shades.map(hex).join(" ") + if theme.plain { " plain" } else { "" };
            }
        }
        [s.back_color, s.field_color, s.button_color, s.text_color, s.accent_color] = self.shades.map(hex);
    }

    fn is_ready(&self) -> bool {
        READY.iter().any(|(_, t)| t == self)
    }

    /// Усі теми, які можна вибрати, і номер теперішньої.
    pub fn choice(s: &AppSettings) -> (Vec<(String, Self)>, usize) {
        let now = Self::from(s);
        let mut all: Vec<_> = READY.iter().map(|(title, t)| (lang::tr(title).to_string(), *t)).collect();
        all.extend([now].into_iter().chain(Self::own(s)).find(|t| !t.is_ready()).map(|t| (tr!("theme" => "Custom").to_string(), t)));
        let at = all.iter().position(|(_, t)| *t == now).unwrap_or_default();
        (all, at)
    }

    pub fn swatch(&self, title: &str) -> Swatch {
        let [back, field, _, text, accent] = self.colors();
        Swatch { title: title.into(), back, field, text, accent, plain: self.plain }
    }

    pub fn colors(&self) -> [Color; 5] {
        self.shades.map(color)
    }

    pub fn is_light(&self) -> bool {
        let back = self.shades[0];
        let (low, high) = (back.iter().min(), back.iter().max());
        low.zip(high).is_some_and(|(l, h)| f32::from(*l) + f32::from(*h) > 0.6 * 2.0 * 255.0)
    }

    /// Смуга із заголовком вікна та напис на ній.
    pub fn caption(&self) -> (Rgb, Rgb) {
        let [back, _, _, text, _] = self.shades;
        (mix(back, text, if self.plain { 0.0 } else { 0.08 }), text)
    }

    pub fn show(&self, look: &Look) {
        let [back, field, button, text, accent] = self.colors();
        look.set_back(back);
        look.set_field(field);
        look.set_button(button);
        look.set_text(text);
        look.set_accent(accent);
        let (dark, white) = (rgb(0x141418), rgb(0xFFFFFF));
        let accent = self.shades[4];
        look.set_on_accent(color(if contrast(accent, dark) > contrast(accent, white) { dark } else { white }));
        look.set_light(self.is_light());
        look.set_plain(self.plain);
        look.set_version(env!("CARGO_PKG_VERSION").into());
    }
}
