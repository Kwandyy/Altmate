use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::text::digits;

/// Читає журнал клієнта Roblox і відрізняє власний вихід у меню від вильоту.
#[derive(Clone, Debug, Default)]
pub struct ClientLog {
    kicked: bool,
    teleport: bool,
    joined: bool,
    /// Сервер прийняв гравця, далі гра лише довантажується.
    pub connected: bool,
    /// Чий це журнал; 0, якщо ще невідомо.
    pub user_id: i64,
    /// Гравець сам вийшов з гри й тепер у меню Roblox.
    pub in_menu: bool,
    /// Гра, яку гравець вибрав уже в меню; 0, якщо він там нічого не запускав.
    pub place_from_menu: i64,
}

impl ClientLog {
    // Причина «вийти попросив сам клієнт». Решта кодів означає, що від'єднав сервер, гра або зв'язок.
    const ASKED_BY_CLIENT: i64 = 285;

    pub fn read(&mut self, line: &str) {
        let user = line.contains("[FLog::GameJoinLoadTime]").then(|| number_after(line, "userid:", 18)).flatten();
        if let Some(user) = user {
            self.user_id = user;
        } else if let Some(place) = joining(line) {
            if self.in_menu {
                self.place_from_menu = place;
            }
            (self.in_menu, self.kicked, self.teleport, self.joined, self.connected) = (false, false, false, true, false);
        } else if line.contains("[FLog::Network] Replicator created:") || line.contains("[FLog::Network] serverId:") {
            self.connected = true;
        } else if line.contains("doTeleport") {
            self.teleport = true;
        } else if let Some(reason) = number_after(&line.to_ascii_lowercase(), "disconnect with reason: ", 6) {
            if reason == Self::ASKED_BY_CLIENT {
                self.leave();
            } else {
                (self.kicked, self.in_menu) = (true, false);
            }
        } else if line.contains("leaveUGCGameInternal") {
            self.leave();
        }
    }

    /// Після вильоту людина може закрити повідомлення кнопкою «Вийти», а перехід між місцями теж починається з виходу.
    fn leave(&mut self) {
        if self.joined && !self.kicked && !self.teleport {
            self.in_menu = true;
        }
    }
}

fn number_after(line: &str, word: &str, max: usize) -> Option<i64> {
    line.match_indices(word).find_map(|(at, _)| digits(&line[at + word.len()..], max))
}

/// Номер місця з рядка `! Joining game '…' place 5 at …`.
fn joining(line: &str) -> Option<i64> {
    line.match_indices("! Joining game '").find_map(|(at, word)| {
        let (_, rest) = line[at + word.len()..].split_once('\'')?;
        digits(rest.strip_prefix(" place ")?, 18)
    })
}

/// Журнал на диску: щоразу дочитує лише нове.
#[derive(Debug)]
pub struct ClientLogFile {
    path: PathBuf,
    position: u64,
    pub log: ClientLog,
}

impl ClientLogFile {
    pub fn new(path: PathBuf) -> Self {
        Self { path, position: 0, log: ClientLog::default() }
    }

    pub fn update(&mut self) {
        // Roblox тримає файл відкритим і продовжує писати: невдале читання просто повторимо пізніше.
        let _ = self.try_update();
    }

    fn try_update(&mut self) -> io::Result<()> {
        let mut file = File::open(&self.path)?;
        let length = file.metadata()?.len();
        if length <= self.position {
            return Ok(());
        }
        file.seek(SeekFrom::Start(self.position))?;
        let mut data = Vec::with_capacity((length - self.position) as usize);
        file.take(length - self.position).read_to_end(&mut data)?;
        // Останній рядок може бути записаний лише наполовину: прочитаємо його наступного разу.
        let end = data.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        self.position += end as u64;
        for line in String::from_utf8_lossy(&data[..end]).lines() {
            self.log.read(line);
        }
        Ok(())
    }

    /// Знаходить журнал клієнта, запущеного у вказаний час, за номером гравця.
    /// Повертає нічого, якщо впевненості немає: тоді працюємо без журналу.
    pub fn find(folder: &Path, user_id: i64, started: SystemTime) -> Option<Self> {
        let (from, to) = (started - Duration::from_secs(10), started + Duration::from_secs(120));
        let mut found: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(folder)
            .ok()?
            .flatten()
            .filter(|f| {
                let name = f.file_name().to_string_lossy().to_ascii_lowercase();
                name.contains("_player_") && name.ends_with(".log")
            })
            .filter_map(|f| Some((f.metadata().and_then(|m| m.created()).ok()?, f.path())))
            .filter(|(created, _)| *created > from && *created < to)
            .collect();
        // Найновіший першим: щойно перезапущений акаунт має поруч і журнал попереднього клієнта.
        found.sort_by(|a, b| b.cmp(a));
        let mut near: Vec<Self> = found.into_iter().map(|(_, path)| Self::new(path)).collect();
        near.iter_mut().for_each(Self::update);
        let own = near.iter().position(|f| f.log.user_id == user_id);
        let index = own.or_else(|| (near.len() == 1 && near[0].log.user_id == 0).then_some(0))?;
        Some(near.swap_remove(index))
    }
}
