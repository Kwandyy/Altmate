//! Дрібні послуги Windows: шифрування, реєстр, монітори, пам'ять, повідомлення.

use rbx_core::tr;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr::{null, null_mut};

use rbx_core::storage::Protector;
use rbx_core::WindowPlace;
use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::Security::Cryptography::*;
use windows_sys::Win32::Storage::FileSystem::*;
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows_sys::Win32::System::Threading::{CreateMutexW, GetCurrentProcessId};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::clients::{handle, Window};
use super::{narrow, wide};

/// Пояснення для користувача, чому не вдалося.
#[derive(Debug)]
pub struct SystemError(pub &'static str);

// ---------- Шифрування ----------

/// Шифрування Windows: файл читається лише під тим самим користувачем на тому ж комп'ютері.
/// Так само шифрує версія на C#, тож обидві відкривають ті самі акаунти.
pub struct Dpapi;

impl Dpapi {
    fn run(data: &[u8], protect: bool) -> io::Result<Vec<u8>> {
        let blob = |bytes: &[u8]| CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_ptr().cast_mut() };
        let (input, entropy, mut output) = (blob(data), blob(b"RbxAccounts.v1"), blob(&[]));
        output.pbData = null_mut();
        let ok = unsafe {
            if protect {
                CryptProtectData(&input, null(), &entropy, null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut output)
            } else {
                CryptUnprotectData(&input, null_mut(), &entropy, null(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut output)
            }
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        if output.pbData.is_null() {
            return Ok(vec![]);
        }
        unsafe {
            let result = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
            LocalFree(output.pbData.cast());
            Ok(result)
        }
    }
}

impl Protector for Dpapi {
    fn protect(&self, data: &[u8]) -> io::Result<Vec<u8>> {
        Self::run(data, true)
    }
    fn unprotect(&self, data: &[u8]) -> io::Result<Vec<u8>> {
        Self::run(data, false)
    }
}

// ---------- Імена, спільні для всіх програм ----------

/// Зайняте ім'я. Звільняється, коли значення зникає.
pub struct Named(HANDLE);

impl Named {
    /// Займає ім'я, якщо його ще ніхто не зайняв.
    pub fn take(name: &str) -> Option<Self> {
        let name = wide(name);
        let (mutex, existed) = unsafe { (CreateMutexW(null(), 1, name.as_ptr()), GetLastError() == ERROR_ALREADY_EXISTS) };
        if mutex.is_null() {
            return None;
        }
        let named = Self(mutex);
        (!existed).then_some(named)
    }
}

impl Drop for Named {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

/// Дозволяє кілька клієнтів Roblox: займає імена, за якими клієнт перевіряє, чи він єдиний.
/// Сам Roblox не змінюється. Працює, лише якщо зайняти імена раніше за перший клієнт.
#[derive(Default)]
pub struct MultiClientGuard(Vec<Named>);

impl MultiClientGuard {
    // Старі клієнти перевіряють перше ім'я, нові також друге. Друге Roblox створює як Event, а не Mutex.
    const NAMES: [&'static str; 2] = [r"Local\ROBLOX_singletonMutex", r"Local\ROBLOX_singletonEvent"];

    pub fn is_held(&self) -> bool {
        !self.0.is_empty()
    }

    pub fn try_hold(&mut self) -> bool {
        if !self.is_held() {
            self.0 = Self::NAMES.iter().map(|n| Named::take(n)).collect::<Option<_>>().unwrap_or_default();
        }
        self.is_held()
    }

    pub fn release(&mut self) {
        self.0.clear();
    }
}

// ---------- Реєстр ----------

#[derive(Clone, Copy)]
pub enum Hive {
    User,
    Classes,
    Machine,
}

impl Hive {
    fn key(self) -> HKEY {
        match self {
            Hive::User => HKEY_CURRENT_USER,
            Hive::Classes => HKEY_CLASSES_ROOT,
            Hive::Machine => HKEY_LOCAL_MACHINE,
        }
    }
}

pub fn read_registry(hive: Hive, key: &str, name: &str) -> Option<String> {
    let (key, name) = (wide(key), wide(name));
    let mut buffer = vec![0u16; 4096];
    let mut size = (buffer.len() * 2) as u32;
    let status = unsafe { RegGetValueW(hive.key(), key.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, null_mut(), buffer.as_mut_ptr().cast(), &mut size) };
    (status == ERROR_SUCCESS).then(|| narrow(&buffer))
}

/// Запуск програми разом із Windows.
pub mod startup {
    use super::*;

    const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    /// Перша назва програми: запис спільний зі старішими версіями, інакше разом із Windows запускалися б обидві.
    const NAME: &str = "RbxAccounts";

    pub fn enabled() -> bool {
        // Запис міг лишитися від версії на C#: тоді разом із Windows запускається вона, а не ця програма.
        let own = std::env::current_exe().unwrap_or_default();
        read_registry(Hive::User, KEY, NAME).is_some_and(|v| Path::new(v.trim_matches('"')) == own)
    }

    pub fn set(on: bool) -> Result<(), SystemError> {
        let status = if on {
            let own = std::env::current_exe().map_err(|_| SystemError(tr!("Windows did not say where the app is located.")))?;
            let value = wide(&format!("\"{}\"", own.display()));
            unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, wide(KEY).as_ptr(), wide(NAME).as_ptr(), REG_SZ, value.as_ptr().cast(), (value.len() * 2) as u32) }
        } else {
            unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, wide(KEY).as_ptr(), wide(NAME).as_ptr()) }
        };
        if status == ERROR_SUCCESS || !on && status == ERROR_FILE_NOT_FOUND { Ok(()) } else { Err(SystemError(tr!("Windows did not let the app change autostart."))) }
    }
}

// ---------- Монітори ----------

#[derive(Clone, Copy, Debug)]
pub struct Screen {
    pub bounds: WindowPlace,
    /// Без панелі завдань.
    pub work: WindowPlace,
}

fn area(r: RECT) -> WindowPlace {
    WindowPlace::new(r.left, r.top, r.right - r.left, r.bottom - r.top)
}

fn screen(monitor: HMONITOR) -> Option<Screen> {
    let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    (unsafe { GetMonitorInfoW(monitor, &mut info) } != 0).then(|| Screen { bounds: area(info.rcMonitor), work: area(info.rcWork) })
}

pub fn screens() -> Vec<Screen> {
    unsafe extern "system" fn each(monitor: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> i32 {
        let found = &mut *(data as *mut Vec<Screen>);
        found.extend(screen(monitor));
        1
    }
    let mut found: Vec<Screen> = vec![];
    unsafe { EnumDisplayMonitors(null_mut(), null(), Some(each), &mut found as *mut _ as LPARAM) };
    found
}

fn or_desktop(monitor: HMONITOR) -> Screen {
    screen(monitor).unwrap_or(Screen { bounds: desktop(), work: desktop() })
}

pub fn screen_at(p: WindowPlace) -> Screen {
    let r = RECT { left: p.x, top: p.y, right: p.x + p.width, bottom: p.y + p.height };
    or_desktop(unsafe { MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST) })
}

pub fn screen_of(window: Window) -> Screen {
    or_desktop(unsafe { MonitorFromWindow(handle(window), MONITOR_DEFAULTTONEAREST) })
}

/// Назви відеокарт, без повторів.
pub fn video_cards() -> Vec<String> {
    let mut found: Vec<String> = vec![];
    for i in 0.. {
        let mut card = DISPLAY_DEVICEW { cb: size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
        if unsafe { EnumDisplayDevicesW(null(), i, &mut card, 0) } == 0 {
            break;
        }
        let name = narrow(&card.DeviceString);
        if !found.contains(&name) {
            found.push(name);
        }
    }
    found
}

/// Усі монітори разом.
pub fn desktop() -> WindowPlace {
    let of = |i| unsafe { GetSystemMetrics(i) };
    WindowPlace::new(of(SM_XVIRTUALSCREEN), of(SM_YVIRTUALSCREEN), of(SM_CXVIRTUALSCREEN), of(SM_CYVIRTUALSCREEN))
}

// ---------- Інше ----------

/// Сеанс Windows, у якому працює програма: процеси інших користувачів комп'ютера не чіпаємо.
pub fn session() -> u32 {
    let mut session = 0;
    unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) };
    session
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Memory {
    pub percent: i32,
    pub used_mb: i64,
    pub total_mb: i64,
}

pub fn memory() -> Memory {
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    if unsafe { GlobalMemoryStatusEx(&mut m) } == 0 {
        return Memory::default();
    }
    let mb = |bytes: u64| (bytes >> 20) as i64;
    Memory { percent: m.dwMemoryLoad as i32, used_mb: mb(m.ullTotalPhys - m.ullAvailPhys), total_mb: mb(m.ullTotalPhys) }
}

/// Відкриває адресу або файл так, ніби на них двічі клацнули.
pub fn open(what: &str) -> bool {
    let what = wide(what);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC,
        lpFile: what.as_ptr(),
        nShow: SW_SHOWNORMAL,
        ..Default::default()
    };
    with_com(|| unsafe { ShellExecuteExW(&mut info) != 0 })
}

/// Вікна вибору файлу й деякі програми Windows відкриває через COM, і він має бути готовий у цьому ж потоці.
pub fn with_com<T>(action: impl FnOnce() -> T) -> T {
    let ready = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) }.is_ok();
    let result = action();
    if ready {
        unsafe { CoUninitialize() };
    }
    result
}

/// Версія програми з її файлу. Нулі, якщо її не вказано.
pub fn file_version(exe: &Path) -> [u16; 4] {
    let path: Vec<u16> = exe.as_os_str().encode_wide().chain([0]).collect();
    unsafe {
        let size = GetFileVersionInfoSizeW(path.as_ptr(), null_mut());
        let mut data = vec![0u8; size as usize];
        let (mut info, mut length) = (null_mut(), 0);
        if size == 0 || GetFileVersionInfoW(path.as_ptr(), 0, size, data.as_mut_ptr().cast()) == 0 {
            return [0; 4];
        }
        if VerQueryValueW(data.as_ptr().cast(), wide("\\").as_ptr(), &mut info, &mut length) == 0 || (length as usize) < size_of::<VS_FIXEDFILEINFO>() {
            return [0; 4];
        }
        let v = info.cast::<VS_FIXEDFILEINFO>().read_unaligned();
        [(v.dwFileVersionMS >> 16) as u16, v.dwFileVersionMS as u16, (v.dwFileVersionLS >> 16) as u16, v.dwFileVersionLS as u16]
    }
}

/// Просте повідомлення Windows: лише для випадків, коли власного вікна ще немає.
pub fn message(title: &str, text: &str) {
    unsafe { MessageBoxW(null_mut(), wide(text).as_ptr(), wide(title).as_ptr(), MB_OK | MB_ICONINFORMATION | MB_SETFOREGROUND) };
}

/// Знаходить вікно за заголовком.
pub fn find_window(title: &str) -> Option<Window> {
    let window = unsafe { FindWindowW(null(), wide(title).as_ptr()) };
    (!window.is_null()).then_some(window as Window)
}
