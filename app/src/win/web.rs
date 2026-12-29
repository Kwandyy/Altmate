//! Вікно зі сторінкою сайту. Показує її компонент Windows «WebView2», тобто справжній Edge.
//! У кожного вікна свій приватний браузер: після закриття від нього нічого не лишається.

use rbx_core::{lang, mark, tr};
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::future::poll_fn;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::rc::Rc;
use std::task::{Poll, Waker};
use std::time::Duration;

use futures_lite::future::or;
use rbx_core::api::Result;
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::{
    take_pwstr, CreateCoreWebView2ControllerCompletedHandler, CreateCoreWebView2EnvironmentCompletedHandler, GetCookiesCompletedHandler,
    NavigationCompletedEventHandler,
};
use windows::core::{Interface, HRESULT, PCWSTR, PWSTR};
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_APARTMENTTHREADED};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress, LoadLibraryW};
use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::clients::{handle, Window};
use super::{frame, system, wide};
use crate::guard;
use crate::tasks::{reply, sleep, work};

const COOKIE: &str = ".ROBLOSECURITY";
const SITE: &str = "https://www.roblox.com";
const MISSING: &str = mark!("Microsoft Edge WebView2 is missing. Install the “Evergreen Runtime” from the Microsoft website and try again.");
const SILENT: &str = mark!("The Edge browser does not respond. The computer may be out of memory: close what you don't need and try again.");
/// Скільки чекати на браузер. Якщо він упав одразу після старту, WebView2 нічого про це не каже.
const ANSWER: Duration = Duration::from_secs(60);
/// Чимось зайнятий файл Windows віддає не одразу після закриття браузера. На повільному комп'ютері це триває
/// довше, а в папці лежить сесія, тому після частих спроб ідуть рідкі: разом близько п'яти хвилин.
const CLEAN_OFTEN: usize = 20;
const CLEAN_TRIES: usize = 120;

// ---------- Тимчасові папки ----------

/// Тут лежать папки браузерів. Їх спільно прибирають обидві версії програми.
fn root() -> PathBuf {
    std::env::temp_dir().join("RbxAccountsWeb")
}

fn new_folder() -> PathBuf {
    root().join(format!("{:032x}", fastrand::u128(..)))
}

/// Прибирає те, що лишилося від минулого запуску програми.
pub fn clean_leftovers() {
    // Список беремо одразу, щоб не зачепити папку вікна, яке відкриють за мить.
    let old: Vec<_> = std::fs::read_dir(root()).into_iter().flatten().flatten().map(|e| e.path()).collect();
    if !old.is_empty() {
        drop(work(move || old.iter().for_each(|folder| drop(std::fs::remove_dir_all(folder)))));
    }
}

// ---------- WebView2 ----------

type Create = unsafe extern "system" fn(PCWSTR, PCWSTR, *mut c_void, *mut c_void) -> HRESULT;
type FindVersion = unsafe extern "system" fn(PCWSTR, *mut PWSTR) -> HRESULT;

/// Маленька бібліотека Microsoft, яка знаходить на комп'ютері браузер Edge. Їде всередині програми.
#[derive(Clone, Copy)]
struct Engine {
    create: Create,
    find_version: FindVersion,
}

impl Engine {
    fn get() -> Result<Self> {
        thread_local! { static LOADED: Cell<Option<Engine>> = const { Cell::new(None) }; }
        if let Some(engine) = LOADED.get() {
            return Ok(engine);
        }
        let engine = Self::load().ok_or(tr!("Could not prepare the website window: Windows does not let the app write or open a temporary file."))?;
        LOADED.set(Some(engine));
        Ok(engine)
    }

    fn load() -> Option<Self> {
        let folder = new_folder();
        std::fs::create_dir_all(&folder).ok()?;
        let file = folder.join("WebView2Loader.dll");
        std::fs::write(&file, include_bytes!("../../webview2/WebView2Loader.dll")).ok()?;
        unsafe {
            let module = LoadLibraryW(wide(file.to_str()?).as_ptr());
            if module.is_null() {
                return None;
            }
            let create = GetProcAddress(module, c"CreateCoreWebView2EnvironmentWithOptions".as_ptr().cast())?;
            let find_version = GetProcAddress(module, c"GetAvailableCoreWebView2BrowserVersionString".as_ptr().cast())?;
            // Так ці дві функції описано в документації Microsoft.
            Some(Self { create: std::mem::transmute::<_, Create>(create), find_version: std::mem::transmute::<_, FindVersion>(find_version) })
        }
    }

    /// Чи є на комп'ютері браузер, який може показати сторінку.
    fn is_ready(self) -> bool {
        let mut version = PWSTR::null();
        unsafe {
            let found = (self.find_version)(PCWSTR::null(), &mut version).is_ok() && !version.is_null();
            CoTaskMemFree(Some(version.0.cast()));
            found
        }
    }
}

fn failed(e: windows::core::Error) -> String {
    tr!("Could not open the Roblox page: {} (0x{}).", e.message(), format!("{:08X}", e.code().0))
}

// ---------- Вікно ----------

/// Спільне для вікна Windows і для того, хто на нього чекає.
#[derive(Default)]
struct State {
    /// Вікно програми, яке не можна чіпати, поки відкрите це.
    owner: Cell<Window>,
    closed: Cell<bool>,
    loaded: Cell<bool>,
    waiting: RefCell<Vec<Waker>>,
    browser: RefCell<Option<ICoreWebView2Controller>>,
    /// Котрий раз запускаємо браузер.
    attempt: Cell<u32>,
    colors: Cell<([u8; 3], [u8; 3])>,
}

impl State {
    fn wake(&self) {
        self.waiting.take().into_iter().for_each(Waker::wake);
    }

    /// Чекає, доки щось станеться.
    async fn until<T>(&self, ready: impl Fn(&Self) -> Option<T>) -> T {
        poll_fn(|cx| match ready(self) {
            Some(value) => Poll::Ready(value),
            None => {
                self.waiting.borrow_mut().push(cx.waker().clone());
                Poll::Pending
            }
        })
        .await
    }

    async fn closing(&self) {
        self.until(|s| s.closed.get().then_some(())).await;
    }
}

/// Порожнє вікно, у якому потім з'явиться сторінка. Закривається разом із цим значенням.
pub struct Host {
    window: HWND,
    state: Rc<State>,
}

pub struct Look {
    pub title: String,
    /// Розмір сторінки без збільшення Windows.
    pub size: (i32, i32),
    /// Поки це вікно відкрите, головне не відповідає.
    pub modal: bool,
    /// Кольори тла й тексту, поки сторінка завантажується.
    pub colors: ([u8; 3], [u8; 3]),
}

thread_local! {
    static OPEN: RefCell<Vec<HWND>> = const { RefCell::new(vec![]) };
}

/// Закриває всі вікна сайту.
pub fn close_all() {
    for window in OPEN.take() {
        close(window);
    }
}

fn close(window: HWND) {
    unsafe {
        if let Some(state) = state_of(window) {
            // Спершу повертаємо до роботи головне вікно, інакше Windows покаже замість нього чуже.
            if state.owner.get() != 0 {
                EnableWindow(handle(state.owner.replace(0)), 1);
            }
        }
        // Браузер закривається не миттєво, а людина вже не має бачити порожнього вікна.
        ShowWindow(window, SW_HIDE);
        DestroyWindow(window);
    }
}

impl Host {
    /// Створює ще не видиме вікно поруч із вікном програми.
    pub fn new(near: Window, look: Look) -> Result<Self> {
        if !Engine::get()?.is_ready() {
            return Err(lang::tr(MISSING).into());
        }
        let scale = unsafe { GetDpiForWindow(handle(near)) }.max(96) as f32 / 96.0;
        let (border, area) = (frame::border(scale), system::screen_of(near).work);
        let width = ((look.size.0 as f32 * scale) as i32 + border.width).min(area.width);
        let height = ((look.size.1 as f32 * scale) as i32 + border.height).min(area.height);
        let state = Rc::new(State { colors: Cell::new(look.colors), ..State::default() });
        unsafe {
            let (class, title, module) = (wide("RbxAccountsSite"), wide(&look.title), GetModuleHandleW(null()));
            let info = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(receive),
                hInstance: module,
                hCursor: LoadCursorW(null_mut(), IDC_ARROW),
                lpszClassName: class.as_ptr(),
                ..Default::default()
            };
            RegisterClassW(&info);
            let owner = if look.modal { handle(near) } else { null_mut() };
            let (x, y) = (area.x + (area.width - width) / 2, area.y + (area.height - height) / 2);
            let window = CreateWindowExW(0, class.as_ptr(), title.as_ptr(), WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN, x, y, width, height, owner, null_mut(), module, null());
            if window.is_null() {
                return Err(tr!("Windows did not let the website window open. Try again.").into());
            }
            SetWindowLongPtrW(window, GWLP_USERDATA, Rc::into_raw(state.clone()) as isize);
            OPEN.with_borrow_mut(|open| open.push(window));
            if look.modal {
                state.owner.set(near);
                EnableWindow(owner, 0);
            }
            Ok(Self { window, state })
        }
    }

    pub fn window(&self) -> Window {
        self.window as Window
    }

    /// Показує вікно й відкриває в ньому сторінку. Нічого, якщо людина закрила вікно раніше.
    pub async fn open(self, url: &str, cookie: Option<&str>) -> Result<Option<Page>> {
        unsafe { ShowWindow(self.window, SW_SHOWNORMAL) };
        let state = self.state.clone();
        or(
            async {
                state.closing().await;
                Ok(None)
            },
            async { self.load(url, cookie).await.map(Some) },
        )
        .await
    }

    async fn load(self, url: &str, cookie: Option<&str>) -> Result<Page> {
        let started = match self.start_browser().await {
            None => self.start_browser().await,
            started => started,
        };
        let (controller, left) = started.ok_or(lang::tr(SILENT))?.map_err(failed)?;
        let cookies = self.go(&controller, url, cookie).map_err(failed)?;
        Ok(Page { host: self, cookies, _left: left })
    }

    /// Нічого, якщо браузер так і не відгукнувся.
    async fn start_browser(&self) -> Option<windows::core::Result<(ICoreWebView2Controller, Leftover)>> {
        let start = async {
            let folder = new_folder();
            let left = Leftover(folder.clone());
            let environment = create_environment(&folder).await?;
            Ok((self.create_controller(&environment).await?, left))
        };
        let silence = async {
            sleep(ANSWER).await;
            None
        };
        or(async { Some(start.await) }, silence).await
    }

    fn go(&self, controller: &ICoreWebView2Controller, url: &str, cookie: Option<&str>) -> windows::core::Result<ICoreWebView2CookieManager> {
        unsafe {
            let view = controller.CoreWebView2()?;
            view.Settings()?.cast::<ICoreWebView2Settings4>()?.SetIsPasswordAutosaveEnabled(false)?;
            let cookies = view.cast::<ICoreWebView2_2>()?.CookieManager()?;
            if let Some(value) = cookie {
                let [name, value, domain, path] = [COOKIE, value, ".roblox.com", "/"].map(wide);
                let new = cookies.CreateCookie(PCWSTR(name.as_ptr()), PCWSTR(value.as_ptr()), PCWSTR(domain.as_ptr()), PCWSTR(path.as_ptr()))?;
                new.SetIsSecure(true)?;
                new.SetIsHttpOnly(true)?;
                cookies.AddOrUpdateCookie(&new)?;
            }
            let state = self.state.clone();
            let loaded = NavigationCompletedEventHandler::create(Box::new(move |_, _| {
                state.loaded.set(true);
                state.wake();
                Ok(())
            }));
            view.add_NavigationCompleted(&loaded, &mut 0)?;
            view.Navigate(PCWSTR(wide(url).as_ptr()))?;
            Ok(cookies)
        }
    }

    async fn create_controller(&self, environment: &ICoreWebView2Environment) -> windows::core::Result<ICoreWebView2Controller> {
        let (done, wait) = reply();
        let attempt = self.state.attempt.get() + 1;
        self.state.attempt.set(attempt);
        unsafe {
            let environment: ICoreWebView2Environment10 = environment.cast()?;
            let options = environment.CreateCoreWebView2ControllerOptions()?;
            options.SetIsInPrivateModeEnabled(true)?;
            let state = self.state.clone();
            let handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(move |result, controller| {
                let created = result.and_then(|()| controller.ok_or_else(windows::core::Error::empty));
                if let Ok(controller) = &created {
                    if state.closed.get() || state.attempt.get() != attempt {
                        // Вікно вже закрили або в ньому вже інший браузер: цьому нема де жити.
                        let _ = controller.Close();
                    } else {
                        state.browser.replace(Some(controller.clone()));
                    }
                }
                done.give(created);
                Ok(())
            }));
            environment.CreateCoreWebView2ControllerWithOptions(windows::Win32::Foundation::HWND(self.window), &options, &handler)?;
        }
        let controller = wait.await?;
        fit(self.window, &controller);
        unsafe {
            controller.SetIsVisible(true)?;
            let _ = controller.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
        }
        Ok(controller)
    }
}

async fn create_environment(folder: &std::path::Path) -> windows::core::Result<ICoreWebView2Environment> {
    let (done, wait) = reply();
    let handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |result, environment| {
        done.give(result.and_then(|()| environment.ok_or_else(windows::core::Error::empty)));
        Ok(())
    }));
    let folder = wide(&folder.to_string_lossy());
    let engine = Engine::get().map_err(|_| windows::core::Error::empty())?;
    unsafe {
        // WebView2 працює лише в потоці, який обробляє події вікон. Повторний виклик нічого не змінює.
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        (engine.create)(PCWSTR::null(), PCWSTR(folder.as_ptr()), null_mut(), handler.as_raw()).ok()?;
    }
    wait.await
}

impl Drop for Host {
    fn drop(&mut self) {
        if !self.state.closed.get() {
            close(self.window);
        }
    }
}

/// Папка браузера. Зникає, щойно він звільнить свої файли.
struct Leftover(PathBuf);

impl Drop for Leftover {
    fn drop(&mut self) {
        let folder = std::mem::take(&mut self.0);
        drop(work(move || {
            for step in 0..CLEAN_TRIES {
                std::thread::sleep(Duration::from_millis(if step < CLEAN_OFTEN { 500 } else { 3000 }));
                if !folder.exists() || std::fs::remove_dir_all(&folder).is_ok() {
                    break;
                }
            }
        }));
    }
}

/// Відкрита сторінка.
pub struct Page {
    // Порядок важливий: спершу закривається вікно з браузером, а вже потім зникає його папка.
    host: Host,
    cookies: ICoreWebView2CookieManager,
    _left: Leftover,
}

impl Page {
    /// Чекає вказаний час. «Ні» означає, що вікно закрили.
    pub async fn wait(&self, time: Duration) -> bool {
        let closed = async {
            self.host.state.closing().await;
            false
        };
        let passed = async {
            sleep(time).await;
            true
        };
        or(closed, passed).await
    }

    /// Чекає, доки завантажиться ще якась сторінка. «Ні» означає, що вікно закрили.
    pub async fn loaded(&self) -> bool {
        let ready = |s: &State| if s.closed.get() { Some(false) } else { s.loaded.take().then_some(true) };
        self.host.state.until(ready).await
    }

    /// Сесія людини, яка увійшла на сайт у цьому вікні.
    pub async fn session(&self) -> Result<Option<String>> {
        let closed = async {
            self.host.state.closing().await;
            Ok(None)
        };
        or(closed, async { self.read_session().await.map_err(|e| failed(e).into()) }).await
    }

    async fn read_session(&self) -> windows::core::Result<Option<String>> {
        let (done, wait) = reply();
        let handler = GetCookiesCompletedHandler::create(Box::new(move |result, list| {
            done.give(result.and_then(|()| find_session(list)));
            Ok(())
        }));
        unsafe { self.cookies.GetCookies(PCWSTR(wide(SITE).as_ptr()), &handler)? };
        wait.await
    }
}

fn find_session(list: Option<ICoreWebView2CookieList>) -> windows::core::Result<Option<String>> {
    let Some(list) = list else { return Ok(None) };
    unsafe {
        let mut count = 0;
        list.Count(&mut count)?;
        for i in 0..count {
            let cookie = list.GetValueAtIndex(i)?;
            let (mut name, mut value) = (PWSTR::null(), PWSTR::null());
            cookie.Name(&mut name)?;
            if take_pwstr(name) == COOKIE {
                cookie.Value(&mut value)?;
                return Ok(Some(take_pwstr(value)).filter(|v| !v.is_empty()));
            }
        }
    }
    Ok(None)
}

// ---------- Події вікна ----------

/// Копія, а не позика: поки обробляємо подію, вікно може зникнути.
unsafe fn state_of(window: HWND) -> Option<Rc<State>> {
    let state = GetWindowLongPtrW(window, GWLP_USERDATA) as *const State;
    if state.is_null() {
        return None;
    }
    Rc::increment_strong_count(state);
    Some(Rc::from_raw(state))
}

/// Сторінка займає все вікно.
fn fit(window: HWND, controller: &ICoreWebView2Controller) {
    let mut r = RECT::default();
    unsafe {
        GetClientRect(window, &mut r);
        let _ = controller.SetBounds(windows::Win32::Foundation::RECT { left: r.left, top: r.top, right: r.right, bottom: r.bottom });
    }
}

unsafe fn paint(window: HWND, state: &State) {
    let color = |[r, g, b]: [u8; 3]| u32::from_le_bytes([r, g, b, 0]);
    let (back, text) = state.colors.get();
    let (mut paint, mut area) = (PAINTSTRUCT::default(), RECT::default());
    let canvas = BeginPaint(window, &mut paint);
    GetClientRect(window, &mut area);
    let brush = CreateSolidBrush(color(back));
    FillRect(canvas, &area, brush);
    DeleteObject(brush);
    let height = -(12 * GetDpiForWindow(window).max(96) as i32 / 72);
    let font = CreateFontW(height, 0, 0, 0, FW_NORMAL as i32, 0, 0, 0, DEFAULT_CHARSET.into(), 0, 0, CLEARTYPE_QUALITY.into(), 0, wide("Segoe UI").as_ptr());
    let old = SelectObject(canvas, font);
    SetBkMode(canvas, TRANSPARENT as i32);
    SetTextColor(canvas, color(text));
    let words = wide(tr!("Opening the Roblox website…"));
    DrawTextW(canvas, words.as_ptr(), -1, &mut area, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
    SelectObject(canvas, old);
    DeleteObject(font);
    EndPaint(window, &paint);
}

unsafe extern "system" fn receive(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let Some(state) = state_of(window) else { return DefWindowProcW(window, message, w, l) };
    let browser = state.browser.borrow().clone();
    let mut done = false;
    guard(|| match message {
        WM_CLOSE => {
            close(window);
            done = true;
        }
        WM_SIZE => {
            if let Some(browser) = &browser {
                let _ = browser.SetIsVisible(w != SIZE_MINIMIZED as usize);
                if w != SIZE_MINIMIZED as usize {
                    fit(window, browser);
                }
            }
        }
        WM_MOVE => {
            if let Some(browser) = &browser {
                let _ = browser.NotifyParentWindowPositionChanged();
            }
        }
        WM_SETFOCUS => {
            if let Some(browser) = &browser {
                let _ = browser.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC);
            }
        }
        WM_DPICHANGED => {
            let r = &*(l as *const RECT);
            SetWindowPos(window, null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            done = true;
        }
        WM_ERASEBKGND => done = true,
        WM_PAINT => {
            paint(window, &state);
            done = true;
        }
        WM_DESTROY => {
            OPEN.with_borrow_mut(|open| open.retain(|w| *w != window));
            if let Some(browser) = state.browser.take() {
                let _ = browser.Close();
            }
            state.closed.set(true);
            state.wake();
        }
        WM_NCDESTROY => {
            SetWindowLongPtrW(window, GWLP_USERDATA, 0);
            Rc::decrement_strong_count(Rc::as_ptr(&state));
        }
        _ => (),
    });
    if done {
        return LRESULT::from(message == WM_ERASEBKGND);
    }
    DefWindowProcW(window, message, w, l)
}
