use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use crate::models::{now, Account, AppSettings};

/// Шифрування, яке прив'язує файл до користувача Windows.
pub trait Protector {
    fn protect(&self, data: &[u8]) -> io::Result<Vec<u8>>;
    fn unprotect(&self, data: &[u8]) -> io::Result<Vec<u8>>;
}

/// Акаунти (зашифровані) та налаштування (звичайний JSON) в одній папці.
pub struct Storage<P> {
    pub accounts_path: PathBuf,
    pub settings_path: PathBuf,
    folder: PathBuf,
    protector: P,
    gate: Mutex<()>,
}

impl<P: Protector> Storage<P> {
    pub fn new(folder: impl Into<PathBuf>, protector: P) -> Self {
        let folder = folder.into();
        Self { accounts_path: folder.join("accounts.dat"), settings_path: folder.join("settings.json"), folder, protector, gate: Mutex::new(()) }
    }

    /// Разом з акаунтами повертає, куди перенесено файл, якщо його не вдалося прочитати.
    pub fn load_accounts(&self) -> io::Result<(Vec<Account>, Option<PathBuf>)> {
        let data = match fs::read(&self.accounts_path) {
            Ok(data) => data,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((vec![], None)),
            Err(e) => return Err(e),
        };
        let accounts = self.protector.unprotect(&data).ok().and_then(|plain| serde_json::from_slice::<Option<Vec<Account>>>(&plain).ok());
        if let Some(accounts) = accounts {
            return Ok((accounts.unwrap_or_default(), None));
        }
        // Нечитабельний файл зберігаємо, інакше наступне збереження стерло б його.
        let backup = PathBuf::from(format!("{}.{}.bak", self.accounts_path.display(), now().format("%Y%m%d-%H%M%S")));
        fs::rename(&self.accounts_path, &backup)?;
        Ok((vec![], Some(backup)))
    }

    pub fn save_accounts(&self, accounts: &[Account]) -> io::Result<()> {
        self.write(&self.accounts_path, &self.protector.protect(&serde_json::to_vec(accounts)?)?)
    }

    pub fn load_settings(&self) -> AppSettings {
        let read = |path: &Path| serde_json::from_slice::<AppSettings>(&fs::read(path).ok()?).ok();
        let mut settings = read(&self.settings_path).unwrap_or_default();
        settings.normalize();
        settings
    }

    pub fn save_settings(&self, settings: &AppSettings) -> io::Result<()> {
        self.write(&self.settings_path, &serde_json::to_vec_pretty(settings)?)
    }

    fn write(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        let _one = self.gate.lock().unwrap_or_else(PoisonError::into_inner);
        fs::create_dir_all(&self.folder)?;
        replace(path, data)
    }
}

/// Спершу тимчасовий файл: збій під час запису не зіпсує наявні дані.
pub fn replace(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut temp = path.as_os_str().to_owned();
    temp.push(".tmp");
    let mut file = fs::File::create(&temp)?;
    file.write_all(data)?;
    file.sync_all()?;
    drop(file);
    fs::rename(temp, path)
}
