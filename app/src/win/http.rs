//! Мережа через вбудований у Windows WinHTTP: він сам знає про проксі та сертифікати користувача.

use std::ffi::c_void;
use std::ptr::{null, null_mut};

use rbx_core::api::{Request, Response, Transport, TransportError};
use rbx_core::text::Url;
use windows_sys::Win32::Foundation::GetLastError;
use windows_sys::Win32::Networking::WinHttp::*;

use super::{narrow, wide};

const AGENT: &str = "Altmate/1.0";
const TIMEOUT_MS: i32 = 20_000;
/// Більших відповідей Roblox не надсилає.
const MAX_BODY: usize = 32 << 20;

struct Internet(*mut c_void);

// Дескриптори WinHTTP можна використовувати з кількох потоків одночасно.
unsafe impl Send for Internet {}
unsafe impl Sync for Internet {}

impl Internet {
    fn new(raw: *mut c_void) -> Result<Self, TransportError> {
        if raw.is_null() { Err(failure()) } else { Ok(Self(raw)) }
    }

    fn set(&self, option: u32, value: u32) -> bool {
        unsafe { WinHttpSetOption(self.0, option, (&raw const value).cast(), size_of::<u32>() as u32) != 0 }
    }
}

impl Drop for Internet {
    fn drop(&mut self) {
        unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn failure() -> TransportError {
    match unsafe { GetLastError() } {
        ERROR_WINHTTP_TIMEOUT => TransportError::Timeout,
        code => {
            crate::log::trace(&format!("Network: Windows error {code}."));
            TransportError::Offline
        }
    }
}

/// Один на всю програму: тримає відкриті з'єднання, щоб не починати кожен запит із нуля.
pub struct WinHttp(Option<Internet>);

impl WinHttp {
    pub fn new() -> Self {
        let agent = wide(AGENT);
        let open = |access, proxy: *const u16| Internet::new(unsafe { WinHttpOpen(agent.as_ptr(), access, proxy, null(), 0) });
        let mut session = open(WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, null()).or_else(|_| open(WINHTTP_ACCESS_TYPE_DEFAULT_PROXY, null()));
        if let Ok(session) = &mut session {
            unsafe { WinHttpSetTimeouts(session.0, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS, TIMEOUT_MS) };
            // Давня Windows не вміє розпаковувати сама: тоді просимо сервер не стискати.
            session.set(WINHTTP_OPTION_DECOMPRESSION, WINHTTP_DECOMPRESSION_FLAG_GZIP | WINHTTP_DECOMPRESSION_FLAG_DEFLATE);
        }
        Self(session.ok())
    }

    fn try_send(&self, request: &Request) -> Result<Response, TransportError> {
        let session = self.0.as_ref().ok_or(TransportError::Offline)?;
        // Сесії надсилаємо лише захищеним каналом.
        let url = Url::parse(&request.url).filter(Url::is_https).ok_or(TransportError::Offline)?;
        let clean = |text: &str| !text.contains(['\r', '\n', '\0']);
        if !clean(&request.url) || !request.headers.iter().all(|(_, value)| clean(value)) {
            return Err(TransportError::Offline);
        }
        let connection = Internet::new(unsafe { WinHttpConnect(session.0, wide(url.host).as_ptr(), INTERNET_DEFAULT_HTTPS_PORT, 0) })?;
        let flags = WINHTTP_FLAG_SECURE | WINHTTP_FLAG_ESCAPE_DISABLE | WINHTTP_FLAG_ESCAPE_DISABLE_QUERY;
        let handle = Internet::new(unsafe {
            WinHttpOpenRequest(connection.0, wide(request.method).as_ptr(), wide(path_and_query(&request.url)).as_ptr(), null(), null(), null(), flags)
        })?;
        // Сесію акаунта прикладаємо самі до кожного запиту: спільних cookie й переадресацій бути не може.
        if !handle.set(WINHTTP_OPTION_DISABLE_FEATURE, WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS) {
            return Err(failure());
        }
        let headers = wide(&request.headers.iter().map(|(name, value)| format!("{name}: {value}\r\n")).collect::<String>());
        let body = request.body.as_deref().unwrap_or_default();
        let headers_at = if headers.len() > 1 { headers.as_ptr() } else { null() };
        let sent = unsafe {
            WinHttpSendRequest(handle.0, headers_at, (headers.len() - 1) as u32, body.as_ptr().cast(), body.len() as u32, body.len() as u32, 0) != 0
                && WinHttpReceiveResponse(handle.0, null_mut()) != 0
        };
        if !sent {
            return Err(failure());
        }
        Ok(Response { status: status(&handle)?, headers: read_headers(&handle), body: read_body(&handle)? })
    }
}

/// Усе, що в адресі стоїть після сервера.
fn path_and_query(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let rest = rest.split('#').next().unwrap_or_default();
    match rest.find(['/', '?']) {
        Some(at) => &rest[at..],
        None => "/",
    }
}

fn status(handle: &Internet) -> Result<u16, TransportError> {
    let (mut code, mut size) = (0u32, size_of::<u32>() as u32);
    let what = WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER;
    match unsafe { WinHttpQueryHeaders(handle.0, what, null(), (&raw mut code).cast(), &mut size, null_mut()) } {
        0 => Err(failure()),
        _ => Ok(code as u16),
    }
}

fn read_headers(handle: &Internet) -> Vec<(String, String)> {
    let mut size = 0u32;
    unsafe { WinHttpQueryHeaders(handle.0, WINHTTP_QUERY_RAW_HEADERS_CRLF, null(), null_mut(), &mut size, null_mut()) };
    let mut buffer = vec![0u16; size as usize / 2 + 1];
    if unsafe { WinHttpQueryHeaders(handle.0, WINHTTP_QUERY_RAW_HEADERS_CRLF, null(), buffer.as_mut_ptr().cast(), &mut size, null_mut()) } == 0 {
        return vec![];
    }
    let pair = |line: &str| line.split_once(':').map(|(n, v)| (n.trim().to_owned(), v.trim().to_owned()));
    narrow(&buffer).lines().skip(1).filter_map(pair).collect()
}

fn read_body(handle: &Internet) -> Result<Vec<u8>, TransportError> {
    let (mut body, mut part) = (vec![], vec![0u8; 16 << 10]);
    loop {
        let mut read = 0;
        if unsafe { WinHttpReadData(handle.0, part.as_mut_ptr().cast(), part.len() as u32, &mut read) } == 0 {
            return Err(failure());
        }
        if read == 0 {
            return Ok(body);
        }
        body.extend_from_slice(&part[..read as usize]);
        if body.len() > MAX_BODY {
            return Err(TransportError::Offline);
        }
    }
}

impl Transport for WinHttp {
    fn send(&self, request: &Request) -> Result<Response, TransportError> {
        self.try_send(request)
    }
}
