//! Натискання клавіш і мишка у вікнах Roblox: анти-АФК та відтворення макросів.

use std::time::Duration;

use rbx_core::AfkAction;
use windows_sys::Win32::Foundation::{POINT, RECT};
use windows_sys::Win32::System::SystemInformation::GetTickCount;
use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::clients::{handle, Window};

/// Скільки користувач не чіпає мишу й клавіатуру.
pub fn user_idle() -> Duration {
    let mut info = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    let known = unsafe { GetLastInputInfo(&mut info) } != 0;
    if known { Duration::from_millis(unsafe { GetTickCount() }.wrapping_sub(info.dwTime).into()) } else { Duration::ZERO }
}

/// Коротко активує кожне вікно Roblox і натискає пробіл або рухає мишею. Повертає, скільки вікон це отримали.
/// Лише для робочого потоку: зависла гра могла б затримати того, хто її активує.
pub fn tap(windows: &[Window], action: AfkAction) -> usize {
    let pause = |ms| std::thread::sleep(Duration::from_millis(ms));
    let previous = active();
    let mut cursor = POINT::default();
    unsafe { GetCursorPos(&mut cursor) };
    let mut sent = 0;
    for &window in windows {
        let minimized = unsafe { IsIconic(handle(window)) } != 0;
        if minimized {
            unsafe { ShowWindowAsync(handle(window), SW_RESTORE) };
        }
        activate(window);
        pause(250);
        // Перевірка обов'язкова: інакше пробіл потрапив би в чужу програму.
        if is_active(window) {
            if action == AfkAction::MouseNudge {
                let mut r = RECT::default();
                unsafe {
                    GetWindowRect(handle(window), &mut r);
                    SetCursorPos((r.left + r.right) / 2, (r.top + r.bottom) / 2);
                }
                for step in [6, -6, 4, -4] {
                    mouse(MOUSEEVENTF_MOVE, 0, step, 0);
                    pause(40);
                }
            } else {
                key(false, VK_SPACE.into());
                pause(80);
                key(true, VK_SPACE.into());
                pause(120);
            }
            sent += 1;
        }
        if minimized {
            unsafe { ShowWindowAsync(handle(window), SW_MINIMIZE) };
        }
    }
    if action == AfkAction::MouseNudge {
        unsafe { SetCursorPos(cursor.x, cursor.y) };
    }
    if previous != 0 {
        activate(previous);
    }
    sent
}

pub fn active() -> Window {
    unsafe { GetForegroundWindow() as Window }
}

pub fn is_active(window: Window) -> bool {
    active() == window
}

pub fn is_down(key: u16) -> bool {
    unsafe { GetAsyncKeyState(key.into()) < 0 }
}

/// Клавішу натиснуто зараз або натискали після попереднього такого запитання.
pub fn was_pressed(key: u16) -> bool {
    unsafe { GetAsyncKeyState(key.into()) != 0 }
}

pub fn is_dragging(window: Window) -> bool {
    is_active(window) && is_down(VK_LBUTTON)
}

/// Windows дозволяє змінити активне вікно лише потоку, пов'язаному з поточним активним.
/// До завислого вікна не прив'язуємося: воно затримало б і нас.
pub fn activate(window: Window) {
    unsafe {
        let (mine, now) = (GetCurrentThreadId(), GetForegroundWindow());
        let other = if IsHungAppWindow(now) != 0 { 0 } else { GetWindowThreadProcessId(now, std::ptr::null_mut()) };
        let attached = other != 0 && other != mine && AttachThreadInput(mine, other, 1) != 0;
        SetForegroundWindow(handle(window));
        if attached {
            AttachThreadInput(mine, other, 0);
        }
    }
}

pub fn key(up: bool, code: i32) {
    // Стрілки та сусідні клавіші мають окремий прапорець, без нього це цифровий блок.
    let extended = matches!(code, 0x21..=0x28 | 0x2D | 0x2E | 0xA3 | 0xA5);
    let flags = if up { KEYEVENTF_KEYUP } else { 0 } | if extended { KEYEVENTF_EXTENDEDKEY } else { 0 };
    let scan = unsafe { MapVirtualKeyW(code as u32, MAPVK_VK_TO_VSC) } as u16;
    let ki = KEYBDINPUT { wVk: code as u16, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 };
    send(INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } });
}

pub fn mouse(flags: MOUSE_EVENT_FLAGS, data: i32, dx: i32, dy: i32) {
    let mi = MOUSEINPUT { dx, dy, mouseData: data as u32, dwFlags: flags, time: 0, dwExtraInfo: 0 };
    send(INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi } });
}

fn send(input: INPUT) {
    unsafe { SendInput(1, &input, size_of::<INPUT>() as i32) };
}
