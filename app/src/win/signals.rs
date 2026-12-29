//! Приховане вікно, яке отримує від Windows гарячі клавіші та звістку, що користувач відпустив вікно.

use std::cell::RefCell;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::clients::Window;
use super::wide;
use crate::guard;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hotkey {
    Arrange,
    Previous,
    Next,
    Record,
    Play,
}

impl Hotkey {
    const ALL: [Self; 5] = [Self::Arrange, Self::Previous, Self::Next, Self::Record, Self::Play];

    fn keys(self) -> (HOT_KEY_MODIFIERS, VIRTUAL_KEY, &'static str) {
        const TWO: HOT_KEY_MODIFIERS = MOD_CONTROL | MOD_ALT;
        const THREE: HOT_KEY_MODIFIERS = TWO | MOD_SHIFT;
        match self {
            Self::Arrange => (TWO, VK_F9, "F9"),
            Self::Previous => (TWO, VK_F10, "F10"),
            Self::Next => (TWO, VK_F11, "F11"),
            Self::Record => (THREE, VK_R, "R"),
            Self::Play => (THREE, VK_P, "P"),
        }
    }
}

type OnKey = Box<dyn Fn(Hotkey)>;
type OnDrag = Box<dyn Fn(Window)>;

thread_local! {
    static ON_KEY: RefCell<Option<OnKey>> = const { RefCell::new(None) };
    static ON_DRAG: RefCell<Option<OnDrag>> = const { RefCell::new(None) };
}

/// Живе в потоці вікна програми: саме він забирає повідомлення Windows.
pub struct Signals {
    window: HWND,
    hook: HWINEVENTHOOK,
}

impl Signals {
    pub fn new(on_key: OnKey, on_drag: OnDrag) -> Self {
        ON_KEY.set(Some(on_key));
        ON_DRAG.set(Some(on_drag));
        const DRAG_END: u32 = EVENT_SYSTEM_MOVESIZEEND;
        unsafe {
            let (class, module) = (wide("RbxAccountsSignals"), GetModuleHandleW(null()));
            let info = WNDCLASSW { lpfnWndProc: Some(receive), hInstance: module, lpszClassName: class.as_ptr(), ..Default::default() };
            RegisterClassW(&info);
            let window = CreateWindowExW(0, class.as_ptr(), null(), 0, 0, 0, 0, 0, HWND_MESSAGE, null_mut(), module, null());
            let hook = SetWinEventHook(DRAG_END, DRAG_END, null_mut(), Some(dragged), 0, 0, WINEVENT_OUTOFCONTEXT);
            Self { window, hook }
        }
    }

    /// Вмикає або вимикає гарячі клавіші. Повертає ті, які вже зайняла інша програма.
    pub fn set_hotkeys(&self, on: bool) -> Vec<&'static str> {
        let mut busy = vec![];
        for key in Hotkey::ALL {
            let (modifiers, code, name) = key.keys();
            unsafe {
                UnregisterHotKey(self.window, key as i32);
                if on && RegisterHotKey(self.window, key as i32, modifiers | MOD_NOREPEAT, code.into()) == 0 {
                    busy.push(name);
                }
            }
        }
        busy
    }
}

impl Drop for Signals {
    fn drop(&mut self) {
        self.set_hotkeys(false);
        unsafe {
            UnhookWinEvent(self.hook);
            DestroyWindow(self.window);
        }
        ON_KEY.set(None);
        ON_DRAG.set(None);
    }
}

unsafe extern "system" fn receive(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if message == WM_HOTKEY {
        if let Some(key) = Hotkey::ALL.get(w) {
            ON_KEY.with_borrow(|f| {
                if let Some(f) = f {
                    guard(|| f(*key));
                }
            });
        }
        return 0;
    }
    DefWindowProcW(window, message, w, l)
}

unsafe extern "system" fn dragged(_: HWINEVENTHOOK, _: u32, window: HWND, _: i32, _: i32, _: u32, _: u32) {
    ON_DRAG.with_borrow(|f| {
        if let Some(f) = f {
            guard(|| f(window as Window));
        }
    });
}
