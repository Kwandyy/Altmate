//! Хто відповідає у Windows за запуск Roblox і де лежить сам клієнт.

use std::path::{Path, PathBuf};

pub const CLIENT_EXE: &str = "RobloxPlayerBeta.exe";

/// Програма з команди протоколу, наприклад `"C:\Voidstrap\Voidstrap.exe" -player "%1"`.
pub fn handler_path(command: &str) -> Option<&str> {
    let command = command.trim();
    if let Some(quoted) = command.strip_prefix('"') {
        return quoted.split_once('"').map(|(path, _)| path).filter(|p| !p.is_empty());
    }
    let exe = command.to_ascii_lowercase().find(".exe").filter(|at| *at > 0)?;
    Some(&command[..exe + 4])
}

/// Назва лаунчера (Voidstrap, Bloxstrap…) або нічого, якщо Roblox запускається сам.
pub fn launcher(handler: &str) -> Option<&str> {
    let file = handler.rsplit(['\\', '/']).next().unwrap_or(handler);
    if file.get(..12).is_some_and(|s| s.eq_ignore_ascii_case("RobloxPlayer")) {
        return None;
    }
    Some(file.rsplit_once('.').map_or(file, |(name, _)| name))
}

/// Теки встановлених версій клієнта.
pub fn client_folders<'a>(roblox_folders: impl IntoIterator<Item = &'a Path>) -> Vec<PathBuf> {
    let versions = |folder: &Path| -> Vec<PathBuf> {
        let mut found: Vec<PathBuf> = std::fs::read_dir(folder.join("Versions")).into_iter().flatten().flatten().map(|d| d.path()).collect();
        found.retain(|d| d.join(CLIENT_EXE).is_file());
        found.sort();
        found
    };
    roblox_folders.into_iter().flat_map(versions).collect()
}

/// Найновіший клієнт. За однакової версії перевагу має тека, вказана раніше.
pub fn newest<'a, V: Ord>(roblox_folders: impl IntoIterator<Item = &'a Path>, version: impl Fn(&Path) -> V) -> Option<PathBuf> {
    let mut best: Option<(V, PathBuf)> = None;
    for exe in client_folders(roblox_folders).into_iter().map(|d| d.join(CLIENT_EXE)) {
        let v = version(&exe);
        if best.as_ref().is_none_or(|(b, _)| v > *b) {
            best = Some((v, exe));
        }
    }
    best.map(|(_, exe)| exe)
}
