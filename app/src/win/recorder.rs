//! Запис і відтворення макросів.
//!
//! Записує клавіші й кліки, але лише поки активне вікно Roblox: набране в інших програмах у запис не потрапляє.

use rbx_core::tr;
use std::cell::RefCell;
use std::collections::HashSet;
use std::ptr::null_mut;
use std::sync::mpsc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rbx_core::api::Result;
use rbx_core::macros::{Macro, MacroStep, StepKind};
use rbx_core::Cancel;
use windows_sys::Win32::Foundation::{LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{ClientToScreen, ScreenToClient};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::clients::{self, handle, Window};
use super::input;

/// F8 зупиняє і запис, і відтворення.
const STOP: u16 = VK_F8;

/// Що зараз затиснуто: клавіша або кнопка миші (0 ліва, 1 права, 2 середня).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Held {
    Key(i32),
    Button(i32),
}

struct State {
    steps: Vec<MacroStep>,
    down: HashSet<Held>,
    last: Instant,
    windows: Vec<Window>,
    windows_at: Option<Instant>,
    moves: bool,
    /// Поворот камери, ще не записаний.
    turn: (i32, i32),
    moved_at: Option<Instant>,
    stop: Box<dyn Fn()>,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

/// Запис триває в окремому потоці: навіть коли вікно програми зайняте, мишка не пригальмовує.
pub struct Recorder {
    thread: u32,
    join: JoinHandle<Vec<MacroStep>>,
}

impl Recorder {
    /// `stop` викликається з потоку запису, коли натиснуто F8.
    pub fn start(moves: bool, stop: impl Fn() + Send + 'static) -> Result<Self> {
        let (ready, started) = mpsc::channel();
        let join = std::thread::spawn(move || {
            let state = State {
                steps: vec![],
                down: HashSet::new(),
                last: Instant::now(),
                windows: vec![],
                windows_at: None,
                moves,
                turn: (0, 0),
                moved_at: None,
                stop: Box::new(stop),
            };
            STATE.set(Some(state));
            unsafe {
                let module = GetModuleHandleW(std::ptr::null());
                let keyboard = SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_keyboard), module, 0);
                let mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), module, 0);
                let ok = !keyboard.is_null() && !mouse.is_null();
                let mut message = MSG::default();
                PeekMessageW(&mut message, null_mut(), 0, 0, PM_NOREMOVE); // створює чергу повідомлень потоку
                let _ = ready.send(ok.then(|| GetCurrentThreadId()));
                while ok && GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
                    DispatchMessageW(&message);
                }
                UnhookWindowsHookEx(keyboard);
                UnhookWindowsHookEx(mouse);
            }
            STATE.take().map(|s| s.steps).unwrap_or_default()
        });
        match started.recv() {
            Ok(Some(thread)) => Ok(Self { thread, join }),
            _ => Err(tr!("Windows did not allow recording keys.").into()),
        }
    }

    pub fn finish(self) -> Vec<MacroStep> {
        unsafe { PostThreadMessageW(self.thread, WM_QUIT, 0, 0) };
        self.join.join().unwrap_or_default()
    }
}

impl State {
    /// Активне вікно, якщо це Roblox.
    fn roblox(&mut self) -> Option<Window> {
        if self.windows_at.is_none_or(|t| t.elapsed() > Duration::from_secs(1)) {
            self.windows = clients::all().iter().map(|c| c.window).filter(|w| *w != 0).collect();
            self.windows_at = Some(Instant::now());
        }
        let active = input::active();
        self.windows.contains(&active).then_some(active)
    }

    fn add(&mut self, kind: StepKind, code: i32, x: f64, y: f64) {
        let delay = if self.steps.is_empty() { 0 } else { self.last.elapsed().as_millis().min(60_000) as i32 };
        self.steps.push(MacroStep { x, y, ..MacroStep::new(delay, kind, code) });
        self.last = Instant::now();
    }

    fn keyboard(&mut self, key: u16, up: bool) {
        let code = i32::from(key);
        if key == STOP {
            if !up {
                (self.stop)();
            }
        } else if up {
            // Відпускання пишемо завжди, якщо натискання записане: інакше клавіша «залипне».
            if self.down.remove(&Held::Key(code)) {
                self.add(StepKind::KeyUp, code, 0.0, 0.0);
            }
        } else if !self.down.contains(&Held::Key(code)) && self.roblox().is_some() {
            self.down.insert(Held::Key(code));
            self.add(StepKind::KeyDown, code, 0.0, 0.0);
        }
    }

    fn button(&mut self, kind: StepKind, code: i32, at: POINT) {
        let Some(window) = self.roblox() else { return };
        let held = Held::Button(code);
        if kind == StepKind::MouseUp && !self.down.contains(&held) {
            return;
        }
        let Some((x, y)) = inside(window, at, kind == StepKind::MouseUp) else { return };
        self.flush_turn();
        match kind {
            StepKind::MouseDown => drop(self.down.insert(held)),
            StepKind::MouseUp => drop(self.down.remove(&held)),
            _ => {}
        }
        self.add(kind, code, x, y);
    }

    fn moved(&mut self, at: POINT) {
        const EVERY: Duration = Duration::from_millis(15);
        let Some(window) = self.roblox() else { return };
        let due = self.moved_at.is_none_or(|t| t.elapsed() >= EVERY);
        // Коли Roblox обертає камеру, він тримає курсор на місці, тож важить лише зсув.
        let mut cursor = CURSORINFO { cbSize: size_of::<CURSORINFO>() as u32, ..Default::default() };
        let known = unsafe { GetCursorInfo(&mut cursor) } != 0;
        if known && (cursor.flags == 0 || self.down.contains(&Held::Button(1))) {
            self.turn = (self.turn.0 + at.x - cursor.ptScreenPos.x, self.turn.1 + at.y - cursor.ptScreenPos.y);
            if due {
                self.flush_turn();
            }
            return;
        }
        if !due {
            return;
        }
        if let Some((x, y)) = inside(window, at, false) {
            self.moved_at = Some(Instant::now());
            self.add(StepKind::MoveTo, 0, x, y);
        }
    }

    fn flush_turn(&mut self) {
        let (x, y) = std::mem::take(&mut self.turn);
        if (x, y) != (0, 0) {
            self.moved_at = Some(Instant::now());
            self.add(StepKind::MoveBy, 0, x.into(), y.into());
        }
    }
}

/// Місце у вікні частками від 0 до 1: макрос працює і у вікні іншого розміру.
fn inside(window: Window, mut p: POINT, anywhere: bool) -> Option<(f64, f64)> {
    let mut r = RECT::default();
    unsafe {
        ScreenToClient(handle(window), &mut p);
        GetClientRect(handle(window), &mut r);
    }
    let within = p.x >= 0 && p.y >= 0 && p.x < r.right && p.y < r.bottom;
    (r.right > 0 && r.bottom > 0 && (anywhere || within)).then(|| (f64::from(p.x) / f64::from(r.right), f64::from(p.y) / f64::from(r.bottom)))
}

fn with_state(action: impl FnOnce(&mut State)) {
    STATE.with_borrow_mut(|s| {
        if let Some(state) = s {
            crate::guard(|| action(state));
        }
    });
}

unsafe extern "system" fn on_keyboard(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code >= 0 {
        let key = (*(data as *const KBDLLHOOKSTRUCT)).vkCode as u16;
        let up = matches!(message as u32, WM_KEYUP | WM_SYSKEYUP);
        with_state(|s| s.keyboard(key, up));
    }
    CallNextHookEx(null_mut(), code, message, data)
}

unsafe extern "system" fn on_mouse(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code >= 0 {
        let info = *(data as *const MSLLHOOKSTRUCT);
        let at = info.pt;
        with_state(|s| match message as u32 {
            WM_MOUSEMOVE if s.moves => s.moved(at),
            WM_LBUTTONDOWN => s.button(StepKind::MouseDown, 0, at),
            WM_LBUTTONUP => s.button(StepKind::MouseUp, 0, at),
            WM_RBUTTONDOWN => s.button(StepKind::MouseDown, 1, at),
            WM_RBUTTONUP => s.button(StepKind::MouseUp, 1, at),
            WM_MBUTTONDOWN => s.button(StepKind::MouseDown, 2, at),
            WM_MBUTTONUP => s.button(StepKind::MouseUp, 2, at),
            WM_MOUSEWHEEL => s.button(StepKind::Wheel, (info.mouseData as i32) >> 16, at),
            _ => {}
        });
    }
    CallNextHookEx(null_mut(), code, message, data)
}

// ---------- Відтворення ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Played {
    Done,
    /// Активним стало інше вікно: далі натискання потрапили б у чужу програму.
    LostWindow,
    Stopped,
}

/// Викликають перед відтворенням: натиснуте раніше F8 його не стосується.
pub fn forget_stop() {
    input::was_pressed(STOP);
}

/// Чекає до потрібної миті. Повертає false, якщо попросили зупинитися: кнопкою або F8.
pub fn wait(until: Instant, cancel: &Cancel) -> bool {
    loop {
        if cancel.is_cancelled() || input::was_pressed(STOP) {
            return false;
        }
        let rest = until.saturating_duration_since(Instant::now());
        if rest.is_zero() {
            return true;
        }
        std::thread::sleep(rest.min(Duration::from_millis(20)));
    }
}

/// Відтворює макрос у вікні. Працює довго, тому викликають її поза потоком вікна програми.
pub fn play(what: &Macro, window: Window, speed: f64, cancel: &Cancel) -> Played {
    let wait = |until| wait(until, cancel);
    input::activate(window);
    if !wait(Instant::now() + Duration::from_millis(300)) {
        return Played::Stopped;
    }
    let mut held = HashSet::new();
    let start = Instant::now();
    let mut due = 0.0;
    let mut result = Played::Done;
    for step in &what.steps {
        // Час рахуємо від початку: інакше похибки сотень коротких пауз накопичуються.
        due += f64::from(step.delay_ms) / speed;
        if !wait(start + Duration::from_secs_f64((due / 1000.0).max(0.0))) {
            result = Played::Stopped;
            break;
        }
        if !input::is_active(window) {
            result = Played::LostWindow;
            break;
        }
        match step.kind {
            StepKind::KeyDown => {
                input::key(false, step.code);
                held.insert(Held::Key(step.code));
            }
            StepKind::KeyUp => {
                input::key(true, step.code);
                held.remove(&Held::Key(step.code));
            }
            StepKind::MoveBy => input::mouse(MOUSEEVENTF_MOVE, 0, step.x as i32, step.y as i32),
            kind => {
                // Кнопка, яку відпускаємо після повороту камери, має лишитися на місці.
                if kind != StepKind::MouseUp || !held.contains(&Held::Button(1)) {
                    point_at(window, step.x, step.y);
                }
                input::mouse(MOUSEEVENTF_MOVE, 0, 1, 0); // Roblox помічає курсор лише після руху
                if kind == StepKind::MoveTo {
                    continue;
                }
                std::thread::sleep(Duration::from_millis(20));
                match kind {
                    StepKind::MouseDown => {
                        input::mouse(button_flag(step.code, false), 0, 0, 0);
                        held.insert(Held::Button(step.code));
                    }
                    StepKind::MouseUp => {
                        input::mouse(button_flag(step.code, true), 0, 0, 0);
                        held.remove(&Held::Button(step.code));
                    }
                    _ => input::mouse(MOUSEEVENTF_WHEEL, step.code, 0, 0),
                }
            }
        }
    }
    // Хоч би чим закінчилося, затиснутих клавіш лишатися не має.
    for h in held {
        match h {
            Held::Key(code) => input::key(true, code),
            Held::Button(code) => input::mouse(button_flag(code, true), 0, 0, 0),
        }
    }
    result
}

fn point_at(window: Window, x: f64, y: f64) {
    let mut r = RECT::default();
    unsafe {
        GetClientRect(handle(window), &mut r);
        let mut p = POINT { x: (x * f64::from(r.right)) as i32, y: (y * f64::from(r.bottom)) as i32 };
        ClientToScreen(handle(window), &mut p);
        SetCursorPos(p.x, p.y);
    }
}

fn button_flag(button: i32, up: bool) -> MOUSE_EVENT_FLAGS {
    match (button, up) {
        (0, false) => MOUSEEVENTF_LEFTDOWN,
        (0, true) => MOUSEEVENTF_LEFTUP,
        (1, false) => MOUSEEVENTF_RIGHTDOWN,
        (1, true) => MOUSEEVENTF_RIGHTUP,
        (_, false) => MOUSEEVENTF_MIDDLEDOWN,
        (_, true) => MOUSEEVENTF_MIDDLEUP,
    }
}
