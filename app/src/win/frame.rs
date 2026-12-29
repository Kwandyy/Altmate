//! Рамка вікон самої програми: кольори заголовка, значок, прозорість.

use std::ptr::null_mut;

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use rbx_core::layout::Size;
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForSystem};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::clients::{handle, Window};

/// Вікно Windows. Воно з'являється не одразу, а коли програма почала обробляти події.
pub fn of(window: &slint::Window) -> Option<Window> {
    match window.window_handle().window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get() as Window),
        _ => None,
    }
}

/// Наскільки Windows збільшує все на головному екрані: 1, 1,25, 1,5…
pub fn system_scale() -> f32 {
    unsafe { GetDpiForSystem() }.max(96) as f32 / 96.0
}

/// Скільки додає рамка звичайного вікна.
pub fn border(scale: f32) -> Size {
    let mut r = RECT::default();
    unsafe { AdjustWindowRectExForDpi(&mut r, WS_OVERLAPPEDWINDOW, 0, 0, (96.0 * scale).round() as u32) };
    Size::new(r.right - r.left, r.bottom - r.top)
}

/// Колір смуги із заголовком. Windows 10 розуміє лише «темна» чи «світла».
pub fn set_caption(window: Window, dark: bool, back: [u8; 3], text: [u8; 3]) {
    const DARK_MODE: u32 = 20;
    const CAPTION: u32 = 35;
    const TEXT: u32 = 36;
    let color = |[r, g, b]: [u8; 3]| u32::from_le_bytes([r, g, b, 0]);
    for (attribute, value) in [(DARK_MODE, dark.into()), (CAPTION, color(back)), (TEXT, color(text))] {
        unsafe { DwmSetWindowAttribute(handle(window), attribute, (&raw const value).cast(), size_of::<u32>() as u32) };
    }
}

/// Значок програми з її ж файлу.
pub fn set_icon(window: Window) {
    const OWN: *const u16 = 1 as *const u16;
    unsafe {
        let module = GetModuleHandleW(null_mut());
        for (kind, width, height) in [(ICON_SMALL, SM_CXSMICON, SM_CYSMICON), (ICON_BIG, SM_CXICON, SM_CYICON)] {
            let icon = LoadImageW(module, OWN, IMAGE_ICON, GetSystemMetrics(width), GetSystemMetrics(height), LR_DEFAULTCOLOR);
            if !icon.is_null() {
                SendMessageW(handle(window), WM_SETICON, kind as usize, icon as isize);
            }
        }
    }
}

/// Прозорість усього вікна. Суцільному вікну вона не потрібна: так Windows малює його швидше.
/// Викликати можна скільки завгодно: якщо все вже так, нічого не відбувається.
pub fn set_opacity(window: Window, percent: i32) {
    let window: HWND = handle(window);
    unsafe {
        let style = GetWindowLongPtrW(window, GWL_EXSTYLE);
        let layered = style | WS_EX_LAYERED as isize;
        if percent >= 100 {
            if style == layered {
                SetWindowLongPtrW(window, GWL_EXSTYLE, style & !(WS_EX_LAYERED as isize));
            }
            return;
        }
        let wanted = (percent.max(0) * 255 / 100) as u8;
        let (mut now, mut flags) = (0, 0);
        if style == layered && GetLayeredWindowAttributes(window, null_mut(), &mut now, &mut flags) != 0 && now == wanted {
            return;
        }
        SetWindowLongPtrW(window, GWL_EXSTYLE, layered);
        SetLayeredWindowAttributes(window, 0, wanted, LWA_ALPHA);
    }
}

/// Показує згорнуте або сховане вікно. Якщо його й так видно, нічого не змінює.
pub fn reveal(window: Window) {
    let window: HWND = handle(window);
    unsafe {
        if IsIconic(window) != 0 {
            ShowWindowAsync(window, SW_RESTORE);
        } else if IsWindowVisible(window) == 0 {
            ShowWindowAsync(window, SW_SHOW);
        }
    }
}

pub fn is_hidden(window: Window) -> bool {
    window != 0 && unsafe { IsWindowVisible(handle(window)) } == 0
}

/// Прибирає вікно з екрана й з панелі завдань. Програма працює далі.
pub fn hide(window: Window) {
    unsafe { ShowWindow(handle(window), SW_HIDE) };
}

/// Показує вікно програми, яка вже працює.
pub fn bring_to_front(window: Window) {
    reveal(window);
    unsafe { SetForegroundWindow(handle(window)) };
}
