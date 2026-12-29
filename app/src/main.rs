//! Менеджер акаунтів Roblox: кілька акаунтів, одна гра, один сервер.
#![windows_subsystem = "windows"]

mod accounts;
mod app;
mod ask;
mod cfg;
mod charts;
mod forms;
mod games;
mod images;
mod launch;
mod list;
mod log;
mod look;
mod macros;
mod menu;
mod net;
mod pages;
mod presets;
mod progress;
mod report;
mod saver;
mod site;
mod supervisor;
mod tasks;
mod tray;
mod updates;
mod win;

use rbx_core::{lang, tr};
use std::path::PathBuf;
use std::sync::Arc;

use rbx_core::storage::Storage;

use crate::win::http::WinHttp;
use crate::win::system::{self, Dpapi, Named};
use crate::win::frame;

const TITLE: &str = "Altmate";

/// Помилка в одній дії не має закривати всю програму. Подробиці потрапляють у файл журналу.
pub fn guard(action: impl FnOnce()) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(action));
}

fn main() {
    // Те саме ім'я, що й у версії на C# і в старіших, ще з назвою RbxAccounts: разом вони затирали б дані одна одної.
    let Some(_single) = Named::take(r"Local\RbxAccounts.SingleInstance") else {
        match system::find_window(TITLE) {
            Some(window) => frame::bring_to_front(window),
            None => {
                lang::set(&folder().map(|f| Storage::new(f, Dpapi).load_settings().language).unwrap_or_default());
                system::message(TITLE, tr!("An older version of the app is already open. Close it and try again: together they would overwrite each other's data."));
            }
        }
        return;
    };
    std::panic::set_hook(Box::new(|info| log::trace(&format!("ERROR: {info}"))));
    if let Err(text) = start() {
        log::trace(&text);
        system::message(TITLE, &text);
    }
}

/// Де лежать акаунти, налаштування й журнал. Тека зберегла першу назву програми, щоб акаунти не загубилися.
fn folder() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("RbxAccounts"))
}

fn start() -> Result<(), String> {
    let folder = folder().ok_or(tr!("Windows did not say where to keep the data."))?;
    log::set_file(folder.join("log.txt"));
    app::start(TITLE, Storage::new(folder, Dpapi), Arc::new(WinHttp::new()))
}
