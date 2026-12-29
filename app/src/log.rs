//! Журнал дій: у вікні та у файлі. Сесій, паролів і квитків входу сюди не пишемо.

use std::cell::RefCell;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

const MAX_SIZE: u64 = 1_000_000;
static FILE: Mutex<Option<PathBuf>> = Mutex::new(None);

type Listener = Box<dyn Fn(&str)>;

thread_local! {
    static SHOWN: RefCell<Option<Listener>> = const { RefCell::new(None) };
}

pub fn set_file(path: PathBuf) {
    *FILE.lock().unwrap_or_else(PoisonError::into_inner) = Some(path);
}

pub fn file() -> Option<PathBuf> {
    FILE.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// Хто показує журнал у вікні.
pub fn listen(listener: Option<Listener>) {
    SHOWN.set(listener);
}

/// Запис для людини: видно у вікні та у файлі.
pub fn write(text: impl AsRef<str>) {
    let (text, now) = (text.as_ref(), chrono::Local::now());
    save(&format!("{}  {text}", now.format("%Y-%m-%d %H:%M:%S")));
    SHOWN.with_borrow(|s| {
        if let Some(show) = s {
            show(&format!("{}  {text}", now.format("%H:%M:%S")));
        }
    });
}

/// Подробиці для розбору помилок: лише у файл. Можна викликати з будь-якого потоку.
pub fn trace(text: &str) {
    save(&format!("{}  {text}", chrono::Local::now().format("%Y-%m-%d %H:%M:%S")));
}

fn save(line: &str) {
    let guard = FILE.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(file) = guard.as_ref() else { return };
    // Журнал не має ламати програму, тож невдалий запис просто пропускаємо.
    if let Some(folder) = file.parent() {
        let _ = std::fs::create_dir_all(folder);
    }
    if file.metadata().is_ok_and(|m| m.len() > MAX_SIZE) {
        let _ = std::fs::rename(file, file.with_extension("txt.old"));
    }
    if let Ok(mut out) = OpenOptions::new().create(true).append(true).open(file) {
        let _ = out.write_all(format!("{line}\r\n").as_bytes());
    }
}
