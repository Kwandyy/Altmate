//! Значок біля годинника: показує меню й повідомлення, навіть коли вікно програми сховане.
//! Працює у власному потоці, бо меню Windows зупиняє потік, у якому відкрите.

use std::cell::RefCell;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::clients::{handle, Window};
use super::wide;
use crate::guard;

const TOUCHED: u32 = WM_APP + 1;
const COMMAND: u32 = WM_APP + 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// Клацнули по значку або по повідомленню.
    Open,
    /// Людина хоче побачити меню.
    Menu,
    /// Вибрала в ньому пункт із таким номером.
    Chosen(usize),
}

/// Пункт меню. Без номера це лінія, пояснення або пункт із ще одним меню.
pub struct Item {
    pub text: String,
    pub id: Option<usize>,
    pub enabled: bool,
    pub more: Vec<Item>,
}

enum Command {
    Tip(String),
    Balloon(String, String),
    Menu(Vec<Item>),
}

type OnEvent = Box<dyn Fn(Event) + Send>;

struct Icon {
    window: HWND,
    tip: String,
    on_event: OnEvent,
    shown: Arc<AtomicBool>,
    /// Повідомлення про те, що панель завдань з'явилася знову.
    restarted: u32,
}

thread_local! {
    static ICON: RefCell<Option<Icon>> = const { RefCell::new(None) };
}

pub struct Tray {
    window: Window,
    shown: Arc<AtomicBool>,
    gone: Receiver<()>,
}

impl Tray {
    pub fn new(tip: String, on_event: impl Fn(Event) + Send + 'static) -> Option<Self> {
        let (ready, opened) = channel();
        let (left, gone) = channel();
        let shown = Arc::new(AtomicBool::new(false));
        let visible = shown.clone();
        std::thread::spawn(move || run(tip, Box::new(on_event), visible, &ready, left));
        let window = opened.recv_timeout(Duration::from_secs(5)).ok().filter(|w| *w != 0)?;
        Some(Self { window, shown, gone })
    }

    /// Чи справді значок видно. Поки його немає, ховати програму не можна: її було б не знайти.
    pub fn is_shown(&self) -> bool {
        self.shown.load(Ordering::Relaxed)
    }

    pub fn set_tip(&self, text: String) {
        self.send(Command::Tip(text));
    }

    pub fn balloon(&self, title: &str, text: String) {
        self.send(Command::Balloon(title.into(), text));
    }

    pub fn menu(&self, items: Vec<Item>) {
        self.send(Command::Menu(items));
    }

    fn send(&self, command: Command) {
        let command = Box::into_raw(Box::new(command));
        if unsafe { PostMessageW(handle(self.window), COMMAND, 0, command as LPARAM) } == 0 {
            drop(unsafe { Box::from_raw(command) });
        }
    }

}

impl Drop for Tray {
    /// Без цього значок лишився б, доки над ним не проведуть мишею.
    fn drop(&mut self) {
        unsafe { PostMessageW(handle(self.window), WM_CLOSE, 0, 0) };
        let _ = self.gone.recv_timeout(Duration::from_secs(1));
    }
}

fn run(tip: String, on_event: OnEvent, shown: Arc<AtomicBool>, ready: &Sender<Window>, left: Sender<()>) {
    unsafe {
        let (class, module) = (wide("RbxAccountsTray"), GetModuleHandleW(null()));
        let info = WNDCLASSW { lpfnWndProc: Some(receive), hInstance: module, lpszClassName: class.as_ptr(), ..Default::default() };
        RegisterClassW(&info);
        // Звичайне приховане вікно: вікно «лише для повідомлень» не дізналося б, що панель завдань перезапустилася.
        let window = CreateWindowExW(WS_EX_TOOLWINDOW, class.as_ptr(), null(), WS_POPUP, 0, 0, 0, 0, null_mut(), null_mut(), module, null());
        if window.is_null() {
            return;
        }
        let restarted = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
        ICON.set(Some(Icon { window, tip, on_event, shown, restarted }));
        ICON.with_borrow(|icon| icon.as_ref().map(Icon::add));
        let _ = ready.send(window as Window);
        let mut message = MSG::default();
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        ICON.set(None);
    }
    drop(left); // потік завершується, і на це чекає Tray::drop
}

fn copy(text: &str, to: &mut [u16]) {
    let end = to.len() - 1;
    for (slot, letter) in to[..end].iter_mut().zip(text.encode_utf16()) {
        *slot = letter;
    }
}

impl Icon {
    fn data(&self, flags: NOTIFY_ICON_DATA_FLAGS) -> NOTIFYICONDATAW {
        const OWN: *const u16 = 1 as *const u16;
        let mut data = NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: self.window, uID: 1, uFlags: flags, uCallbackMessage: TOUCHED, ..Default::default() };
        copy(&self.tip, &mut data.szTip);
        if flags & NIF_ICON != 0 {
            let of = |i| unsafe { GetSystemMetrics(i) };
            data.hIcon = unsafe { LoadImageW(GetModuleHandleW(null()), OWN, IMAGE_ICON, of(SM_CXSMICON), of(SM_CYSMICON), LR_DEFAULTCOLOR | LR_SHARED) };
        }
        data
    }

    fn add(&self) {
        let data = self.data(NIF_MESSAGE | NIF_ICON | NIF_TIP);
        let added = unsafe { Shell_NotifyIconW(NIM_ADD, &data) != 0 || Shell_NotifyIconW(NIM_MODIFY, &data) != 0 };
        self.shown.store(added, Ordering::Relaxed);
    }

    fn remove(&self) {
        self.shown.store(false, Ordering::Relaxed);
        unsafe { Shell_NotifyIconW(NIM_DELETE, &self.data(0)) };
    }

    fn balloon(&self, title: &str, text: &str) {
        let mut data = self.data(NIF_INFO);
        copy(title, &mut data.szInfoTitle);
        copy(text, &mut data.szInfo);
        data.dwInfoFlags = NIIF_NONE;
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
    }
}

fn tell(event: Event) {
    ICON.with_borrow(|icon| {
        if let Some(icon) = icon {
            (icon.on_event)(event);
        }
    });
}

unsafe extern "system" fn receive(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match message {
        TOUCHED => guard(|| match l as u32 {
            WM_LBUTTONUP | NIN_BALLOONUSERCLICK => tell(Event::Open),
            WM_RBUTTONUP => tell(Event::Menu),
            _ => {}
        }),
        COMMAND => {
            let command = *Box::from_raw(l as *mut Command);
            guard(|| obey(window, command));
        }
        WM_CLOSE => {
            ICON.with_borrow(|icon| icon.as_ref().map(Icon::remove));
            DestroyWindow(window);
        }
        WM_DESTROY => PostQuitMessage(0),
        _ => {
            let again = ICON.with_borrow(|icon| icon.as_ref().filter(|i| i.restarted != 0 && i.restarted == message).map(Icon::add));
            if again.is_none() {
                return DefWindowProcW(window, message, w, l);
            }
        }
    }
    0
}

fn obey(window: HWND, command: Command) {
    match command {
        Command::Tip(text) => ICON.with_borrow_mut(|icon| {
            if let Some(icon) = icon {
                icon.tip = text;
                unsafe { Shell_NotifyIconW(NIM_MODIFY, &icon.data(NIF_TIP)) };
            }
        }),
        Command::Balloon(title, text) => ICON.with_borrow(|icon| {
            if let Some(icon) = icon {
                icon.balloon(&title, &text);
            }
        }),
        Command::Menu(items) => {
            if let Some(chosen) = unsafe { show_menu(window, &items) } {
                tell(Event::Chosen(chosen));
            }
        }
    }
}

/// Чекає, доки людина щось вибере або закриє меню.
unsafe fn show_menu(window: HWND, items: &[Item]) -> Option<usize> {
    let mut at = POINT::default();
    GetCursorPos(&mut at);
    let menu = build(items);
    // Без цього меню не закрилося б, коли клацнути повз нього.
    SetForegroundWindow(window);
    let chosen = TrackPopupMenu(menu, TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY, at.x, at.y, 0, window, null());
    PostMessageW(window, WM_NULL, 0, 0);
    DestroyMenu(menu); // разом із вкладеними
    usize::try_from(chosen).ok()?.checked_sub(1)
}

unsafe fn build(items: &[Item]) -> HMENU {
    let menu = CreatePopupMenu();
    for item in items {
        // Знак «&» у меню Windows підкреслює наступну літеру.
        let text = wide(&item.text.replace('&', "&&"));
        let grayed = if item.enabled { 0 } else { MF_GRAYED };
        if !item.more.is_empty() {
            AppendMenuW(menu, MF_POPUP | grayed, build(&item.more) as usize, text.as_ptr());
        } else if item.text.is_empty() {
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
        } else {
            AppendMenuW(menu, MF_STRING | grayed, item.id.map_or(0, |id| id + 1), text.as_ptr());
        }
    }
    menu
}
