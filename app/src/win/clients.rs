//! Процеси та вікна Roblox.

use rbx_core::tr;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use rbx_core::api::{ApiError, Result};
use rbx_core::client_finder;
use rbx_core::layout::{LayoutOptions, Size};
use rbx_core::WindowPlace;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, RECT, UNICODE_STRING};
use windows_sys::Win32::System::ProcessStatus::K32EmptyWorkingSet;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::{input, moment, system, ticks_to_duration, wide};
use crate::tasks::work;

/// Вікно у вигляді, який можна передавати між потоками.
pub type Window = isize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Client {
    pub pid: u32,
    /// 0, якщо вікна немає.
    pub window: Window,
}

#[derive(Clone, Copy, Debug)]
pub struct Usage {
    pub pid: u32,
    pub window: Window,
    pub memory_mb: i64,
    /// Найбільше, скільки він займав від запуску.
    pub peak_mb: i64,
    pub cpu: Duration,
    pub started: SystemTime,
    pub responding: bool,
}

impl Usage {
    pub fn has_window(&self) -> bool {
        self.window != 0
    }
    pub fn age(&self) -> Duration {
        self.started.elapsed().unwrap_or_default()
    }
}

pub fn handle(window: Window) -> HWND {
    window as HWND
}

// ---------- Запуск ----------

fn handler() -> Option<PathBuf> {
    // Запис користувача важливіший за спільний для комп'ютера.
    const COMMAND: &str = r"roblox-player\shell\open\command";
    let own = system::read_registry(system::Hive::User, &format!(r"Software\Classes\{COMMAND}"), "");
    let command = own.or_else(|| system::read_registry(system::Hive::Classes, COMMAND, ""))?;
    client_finder::handler_path(&command).map(PathBuf::from)
}

/// Лаунчер, якому Windows передає запуск Roblox.
pub fn launcher() -> Option<String> {
    let handler = handler()?;
    client_finder::launcher(handler.to_str()?).map(str::to_owned)
}

pub fn roblox_folders() -> Vec<PathBuf> {
    let known = [std::env::var_os("LOCALAPPDATA"), std::env::var_os("ProgramFiles(x86)")];
    let mut folders: Vec<_> = known.into_iter().flatten().map(|f| Path::new(&f).join("Roblox")).collect();
    // Лаунчери тримають власну копію клієнта поруч із собою.
    if let Some(handler) = handler().filter(|h| h.to_str().is_some_and(|h| client_finder::launcher(h).is_some())) {
        folders.extend(handler.parent().map(Path::to_owned));
    }
    folders
}

/// Лаунчери вважають кілька вікон помилкою: питають підтвердження або закривають попереднє вікно.
/// Тому клієнт запускаємо самі, з тією самою адресою, яку він отримав би від лаунчера.
pub fn open(uri: &str, use_launcher: bool) -> Result<()> {
    let folders = roblox_folders();
    let exe = if use_launcher || launcher().is_none() { None } else { client_finder::newest(folders.iter().map(PathBuf::as_path), system::file_version) };
    let started = match exe {
        Some(exe) => {
            let mut command = std::process::Command::new(&exe);
            command.arg(uri);
            if let Some(folder) = exe.parent() {
                command.current_dir(folder);
            }
            command.spawn().is_ok()
        }
        None => system::open(uri),
    };
    if started { Ok(()) } else { Err(tr!("Could not start Roblox. Check that it is installed.").into()) }
}

// ---------- Перелік ----------

/// Одна відповідь Windows про всі процеси: самі процеси Roblox для цього відкривати не треба.
#[repr(C)]
struct ProcessInfo {
    next: u32,
    threads: u32,
    _private: i64,
    _faults: u32,
    _threads_peak: u32,
    _cycles: u64,
    created: i64,
    user: i64,
    kernel: i64,
    name: UNICODE_STRING,
    _priority: i32,
    pid: usize,
    _parent: usize,
    _handles: u32,
    session: u32,
    _key: usize,
    _virtual_peak: usize,
    _virtual: usize,
    _page_faults: u32,
    working_peak: usize,
    working: usize,
}

#[link(name = "ntdll")]
extern "system" {
    fn NtQuerySystemInformation(kind: i32, buffer: *mut u8, size: u32, needed: *mut u32) -> i32;
    fn NtQueryInformationProcess(process: HANDLE, kind: i32, buffer: *mut u8, size: u32, needed: *mut u32) -> i32;
}

struct Process {
    pid: u32,
    created: i64,
    cpu: i64,
    working: usize,
    peak: usize,
}

/// Процеси з такою назвою файлу в сеансі цього користувача.
fn processes(exe: &str) -> Vec<Process> {
    const PROCESSES: i32 = 5;
    const TOO_SMALL: i32 = 0xC000_0004u32 as i32;
    let mut buffer: Vec<u64> = vec![0; 64 * 1024];
    loop {
        let mut needed = 0u32;
        let bytes = (buffer.len() * 8) as u32;
        let status = unsafe { NtQuerySystemInformation(PROCESSES, buffer.as_mut_ptr().cast(), bytes, &mut needed) };
        if status == 0 {
            break;
        }
        if status != TOO_SMALL || buffer.len() > 8 * 1024 * 1024 {
            return vec![];
        }
        // Поки питаємо вдруге, процесів могло стати більше.
        buffer = vec![0; (needed as usize / 8 + 16 * 1024).max(buffer.len() * 2)];
    }
    let session = system::session();
    let (start, end) = (buffer.as_ptr().cast::<u8>(), buffer.len() * 8);
    let (mut at, mut found) = (0, vec![]);
    while at + size_of::<ProcessInfo>() <= end {
        // Записи не завжди вирівняні: перед наступним стоїть назва файлу будь-якої довжини.
        let p = unsafe { start.add(at).cast::<ProcessInfo>().read_unaligned() };
        let name = if p.name.Buffer.is_null() { &[][..] } else { unsafe { std::slice::from_raw_parts(p.name.Buffer, p.name.Length as usize / 2) } };
        if p.session == session && String::from_utf16_lossy(name).eq_ignore_ascii_case(exe) {
            found.push(Process { pid: p.pid as u32, created: p.created, cpu: p.user + p.kernel, working: p.working, peak: p.working_peak });
        }
        if p.next == 0 {
            break;
        }
        at += p.next as usize;
    }
    found
}

/// Головне вікно кожного з процесів: перше видиме вікно без власника.
fn main_windows(pids: &[u32]) -> Vec<(u32, Window)> {
    struct Search<'a> {
        pids: &'a [u32],
        found: Vec<(u32, Window)>,
    }
    unsafe extern "system" fn each(window: HWND, data: LPARAM) -> i32 {
        let search = &mut *(data as *mut Search);
        let mut pid = 0;
        GetWindowThreadProcessId(window, &mut pid);
        let wanted = search.pids.contains(&pid) && !search.found.iter().any(|f| f.0 == pid);
        if wanted && GetWindow(window, GW_OWNER).is_null() && IsWindowVisible(window) != 0 {
            search.found.push((pid, window as Window));
        }
        1
    }
    let mut search = Search { pids, found: vec![] };
    if !pids.is_empty() {
        unsafe { EnumWindows(Some(each), &mut search as *mut Search as LPARAM) };
    }
    search.found
}

fn window_of(windows: &[(u32, Window)], pid: u32) -> Window {
    windows.iter().find(|w| w.0 == pid).map_or(0, |w| w.1)
}

/// Чи запущено програму з такою назвою.
pub fn is_running(name: &str) -> bool {
    !processes(&format!("{name}.exe")).is_empty()
}

pub fn all() -> Vec<Client> {
    let pids: Vec<_> = processes(client_finder::CLIENT_EXE).iter().map(|p| p.pid).collect();
    let windows = main_windows(&pids);
    pids.iter().map(|&pid| Client { pid, window: window_of(&windows, pid) }).collect()
}

pub fn usage() -> Vec<Usage> {
    let found = processes(client_finder::CLIENT_EXE);
    let windows = main_windows(&found.iter().map(|p| p.pid).collect::<Vec<_>>());
    let each = |p: &Process| {
        let window = window_of(&windows, p.pid);
        Usage {
            pid: p.pid,
            window,
            memory_mb: (p.working >> 20) as i64,
            peak_mb: (p.peak >> 20) as i64,
            cpu: ticks_to_duration(p.cpu as u64),
            started: moment(p.created),
            responding: window == 0 || !is_hung(window),
        }
    };
    found.iter().map(each).collect()
}

/// Коли запустили клієнт. Нічого, якщо його вже немає.
pub fn started(pid: u32) -> Option<SystemTime> {
    processes(client_finder::CLIENT_EXE).iter().find(|p| p.pid == pid).map(|p| moment(p.created))
}

/// Вікно відкрилося щойно, а не лишилося з минулого запуску програми.
pub fn just_opened(pid: u32) -> bool {
    started(pid).is_none_or(|t| t.elapsed().unwrap_or_default() < Duration::from_secs(120))
}

// ---------- Закриття ----------

/// Закриває клієнти, не блокуючи вікно програми.
pub async fn close(which: impl Fn(&Client) -> bool) {
    let targets: Vec<_> = all().into_iter().filter(which).collect();
    if targets.is_empty() {
        return;
    }
    for c in targets.iter().filter(|c| c.window != 0) {
        unsafe { PostMessageW(handle(c.window), WM_CLOSE, 0, 0) };
    }
    work(move || {
        std::thread::sleep(Duration::from_millis(1500)); // час вийти з сервера
        // Номер процесу міг дістатися іншій програмі, тож дивимося, хто це, ще раз.
        let alive: HashSet<_> = processes(client_finder::CLIENT_EXE).iter().map(|p| p.pid).collect();
        // Фоновий клієнт у треї не має вікна й сам не закриється.
        let left: Vec<_> = targets.iter().filter(|c| alive.contains(&c.pid)).filter_map(|c| Handle::open(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, c.pid)).collect();
        for p in &left {
            unsafe { TerminateProcess(p.0, 1) };
        }
        let until = Instant::now() + Duration::from_secs(3);
        for p in &left {
            let rest = until.saturating_duration_since(Instant::now()).as_millis() as u32;
            unsafe { WaitForSingleObject(p.0, rest) };
        }
    })
    .await;
}

// ---------- Процеси ----------

struct Handle(HANDLE);

impl Handle {
    fn open(access: PROCESS_ACCESS_RIGHTS, pid: u32) -> Option<Self> {
        let process = unsafe { OpenProcess(access, 0, pid) };
        (!process.is_null()).then_some(Self(process))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

/// Просить Windows забрати в клієнта пам'ять, якою він зараз не користується.
pub fn trim_memory(pid: u32) {
    if let Some(p) = Handle::open(PROCESS_QUERY_INFORMATION | PROCESS_SET_QUOTA, pid) {
        unsafe { K32EmptyWorkingSet(p.0) };
    }
}

/// Режим економії Windows: найнижчий пріоритет і ощадна робота процесора.
/// Диспетчер завдань Windows 11 позначає листочком процеси, у яких увімкнено і те, і друге.
/// Повертає false, якщо Windows не пускає до процесу.
pub fn set_slow(pid: u32, slow: bool) -> bool {
    let Some(p) = Handle::open(PROCESS_SET_INFORMATION, pid) else { return false };
    // Нулі означають, що швидкість знову вибирає сама Windows.
    let on = u32::from(slow);
    let state = PROCESS_POWER_THROTTLING_STATE { Version: 1, ControlMask: on, StateMask: on };
    // Найстаріші Windows 10 цього не вміють, тоді діє сам пріоритет.
    unsafe {
        SetProcessInformation(p.0, ProcessPowerThrottling, (&raw const state).cast(), size_of_val(&state) as u32);
        SetPriorityClass(p.0, if slow { IDLE_PRIORITY_CLASS } else { NORMAL_PRIORITY_CLASS }) != 0
    }
}

/// Командний рядок клієнта: у ньому є номер акаунта. Порожній, якщо Windows його не показує.
pub fn command_line(pid: u32) -> String {
    const COMMAND_LINE: i32 = 60;
    let Some(p) = Handle::open(PROCESS_QUERY_LIMITED_INFORMATION, pid) else { return String::new() };
    let mut buffer = vec![0u64; 8 * 1024];
    let size = (buffer.len() * 8) as u32;
    let mut needed = 0;
    if unsafe { NtQueryInformationProcess(p.0, COMMAND_LINE, buffer.as_mut_ptr().cast(), size, &mut needed) } != 0 {
        return String::new();
    }
    let text = unsafe { &*buffer.as_ptr().cast::<UNICODE_STRING>() };
    if text.Buffer.is_null() {
        return String::new();
    }
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text.Buffer, text.Length as usize / 2) })
}

// ---------- Вікна ----------

pub fn active_pid() -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut pid) };
    pid
}

pub fn is_hung(window: Window) -> bool {
    unsafe { IsHungAppWindow(handle(window)) != 0 }
}

pub fn is_minimized(window: Window) -> bool {
    unsafe { IsIconic(handle(window)) != 0 }
}

fn is_maximized(window: Window) -> bool {
    unsafe { IsZoomed(handle(window)) != 0 }
}

// Чужим вікнам лише лишаємо прохання й не чекаємо на них: гра, що зависла або завантажується, підвісила б і програму.

pub fn minimize(window: Window) {
    unsafe { ShowWindowAsync(handle(window), SW_MINIMIZE) };
}

pub fn minimize_all() {
    all().iter().filter(|c| c.window != 0).for_each(|c| minimize(c.window));
}

pub fn show(window: Window) {
    restore(window);
    drop(work(move || input::activate(window)));
}

pub fn set_title(window: Window, title: &str) {
    let title = wide(title);
    drop(work(move || ask(window, WM_SETTEXT, title.as_ptr() as LPARAM, 3000)));
}

/// Надсилає вікну повідомлення й чекає на відповідь, але недовго. Лише для робочих потоків.
fn ask(window: Window, message: u32, data: LPARAM, wait_ms: u32) -> bool {
    let mut answer = 0;
    unsafe { SendMessageTimeoutW(handle(window), message, 0, data, SMTO_ABORTIFHUNG, wait_ms, &mut answer) != 0 }
}

/// Вмикає або прибирає рамку вікон. Ті, що не відповідають, пропускає.
pub async fn set_frames(windows: Vec<Window>, borderless: bool, topmost: bool) {
    const FRAME: isize = 0x00CF_0000; // заголовок, рамка й кнопки
    work(move || {
        for window in windows.into_iter().filter(|w| ask(*w, WM_NULL, 0, 1000)) {
            unsafe {
                let now = GetWindowLongPtrW(handle(window), GWL_STYLE);
                let style = if borderless { now & !FRAME } else { now | FRAME };
                if style != now {
                    SetWindowLongPtrW(handle(window), GWL_STYLE, style);
                }
                let layer = if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
                SetWindowPos(handle(window), layer, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED);
            }
        }
    })
    .await;
}

/// Готує вікна до сітки й каже, куди їх ставити.
pub async fn grid(windows: Vec<Window>, options: LayoutOptions) -> Vec<WindowPlace> {
    windows.iter().for_each(|w| restore(*w));
    set_frames(windows.clone(), options.borderless, options.topmost).await;
    let screens = system::screens();
    let Some(screen) = screens.get(options.monitor.clamp(0, screens.len().max(1) as i32 - 1) as usize) else { return vec![] };
    options.cells(windows.len(), screen.work, windows.first().map_or(Size::default(), |w| frame(*w)))
}

/// Ставить вікно на місце. Повертає розмір гри, який має отримати вікно, або нічого, якщо воно лишилося, де було.
pub fn place(window: Window, p: WindowPlace) -> Option<Size> {
    if !is_visible(p) {
        return None;
    }
    restore(window);
    move_window(window, p, 0);
    let frame = frame(window);
    Some(Size::new(p.width - frame.width, p.height - frame.height))
}

/// Змінює розмір гри, рамка додається зовні. Без місця вікно лишається, де стояло.
pub fn resize(window: Window, game: Size, at: Option<WindowPlace>) {
    restore(window);
    let frame = frame(window);
    let (width, height) = (game.width + frame.width, game.height + frame.height);
    match at {
        // На цьому місці стояло вікно іншого розміру: нове може вилізти за край екрана.
        Some(at) => {
            let mut to = WindowPlace { width, height, ..at };
            if to != at || !is_visible(at) {
                to = to.inside(system::screen_at(to).work);
            }
            move_window(window, to, 0);
        }
        None => move_window(window, WindowPlace::new(0, 0, width, height), SWP_NOMOVE),
    }
}

/// Монітор могли від'єднати: не ставимо вікно туди, де його не видно.
fn is_visible(p: WindowPlace) -> bool {
    let desk = system::desktop();
    let shared = |a: i32, al: i32, b: i32, bl: i32| (a + al).min(b + bl) - a.max(b);
    shared(p.x, p.width, desk.x, desk.width) >= 100 && shared(p.y, p.height, desk.y, desk.height) >= 50
}

/// Перед зміною розміру Windows попереджає вікно, і Roblox у відповідь не дає йому стати меншим за 800×600.
/// Тому змінюємо без попередження. Відповіді не чекаємо: гра, що завантажується, підвісила б програму.
fn move_window(window: Window, p: WindowPlace, flags: SET_WINDOW_POS_FLAGS) {
    let quiet = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOSENDCHANGING | SWP_ASYNCWINDOWPOS;
    unsafe { SetWindowPos(handle(window), std::ptr::null_mut(), p.x, p.y, p.width, p.height, quiet | flags) };
}

fn restore(window: Window) {
    if is_minimized(window) || is_maximized(window) {
        unsafe { ShowWindowAsync(handle(window), SW_RESTORE) };
    }
}

fn rect(window: Window) -> Option<RECT> {
    let mut r = RECT::default();
    (unsafe { GetWindowRect(handle(window), &mut r) } != 0).then_some(r)
}

pub fn game_size(window: Window) -> Size {
    let mut r = RECT::default();
    unsafe { GetClientRect(handle(window), &mut r) };
    Size::new(r.right, r.bottom)
}

/// Скільки рамка додає до розміру гри.
fn frame(window: Window) -> Size {
    if is_minimized(window) {
        // Згорнуте вікно свого розміру не показує, тож рахуємо за його виглядом.
        let mut r = RECT::default();
        unsafe {
            let (style, extra) = (GetWindowLongPtrW(handle(window), GWL_STYLE) as u32, GetWindowLongPtrW(handle(window), GWL_EXSTYLE) as u32);
            AdjustWindowRectExForDpi(&mut r, style & !WS_MINIMIZE, 0, extra, GetDpiForWindow(handle(window)));
        }
        return Size::new(r.right - r.left, r.bottom - r.top);
    }
    let game = game_size(window);
    rect(window).map_or(Size::default(), |r| Size::new(r.right - r.left - game.width, r.bottom - r.top - game.height))
}

/// Розмір вікна зараз не чіпаємо: воно згорнуте, розгорнуте, на весь екран або зависло.
pub fn is_busy(window: Window) -> bool {
    let full = |r: RECT| system::screen_of(window).bounds == WindowPlace::new(r.left, r.top, r.right - r.left, r.bottom - r.top);
    is_minimized(window) || is_maximized(window) || is_hung(window) || rect(window).is_none_or(full)
}

pub fn read_place(window: Window) -> Option<WindowPlace> {
    if window == 0 || is_minimized(window) || is_maximized(window) {
        return None;
    }
    let r = rect(window)?;
    (r.right - r.left >= 100).then(|| WindowPlace::new(r.left, r.top, r.right - r.left, r.bottom - r.top))
}

impl From<super::system::SystemError> for ApiError {
    fn from(e: super::system::SystemError) -> Self {
        e.0.into()
    }
}
