//! Звіт про несправність: один файл, який не соромно показати іншій людині.

use rbx_core::{lang, mark, tr};
use rbx_core::api::Result;
use rbx_core::client_finder;
use rbx_core::report;
use rbx_core::text::clock;

use crate::app::App;
use crate::log;
use crate::win::dialogs::{self, Kind};
use crate::win::{clients, frame, system};

/// Звіт завжди англійською, тож і числа в ньому однакові для всіх мов.
fn gigabytes(mb: i64) -> String {
    format!("{:.1}", mb.max(0) as f64 / 1024.0)
}

const TEXT: Kind = Kind { title: mark!("Text file"), extension: "txt" };

fn windows() -> String {
    let read = |name| system::read_registry(system::Hive::Machine, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", name).unwrap_or_default();
    let build = read("CurrentBuild");
    // У Windows 11 тут досі написано «Windows 10».
    let name = read("ProductName");
    let name = if build.parse().is_ok_and(|b: u32| b >= 22000) { name.replace("Windows 10", "Windows 11") } else { name };
    format!("{name} {} (build {build})", read("DisplayVersion"))
}

fn version(exe: Option<&std::path::Path>) -> String {
    exe.map_or("not found".into(), |e| system::file_version(e).map(|n| n.to_string()).join("."))
}

impl App {
    pub async fn save_report(&self) -> Result<()> {
        let name = format!("Altmate report {}", chrono::Local::now().format("%Y-%m-%d %H-%M"));
        let Some(file) = dialogs::save_file(self.handle(), TEXT, name).await else { return Ok(()) };
        std::fs::write(&file, self.report()).map_err(|e| tr!("Could not save the report: {}", e))?;
        log::write(tr!("Report saved: {}", file.display()));
        self.tell(tr!("Report saved:\n{}\n\nIt has no sessions, usernames or private links. You can send it to whoever is helping you.", file.display())).await;
        Ok(())
    }

    fn report(&self) -> String {
        let log = log::file().and_then(|f| std::fs::read(f).ok()).map(|bytes| String::from_utf8_lossy(&bytes).into_owned()).unwrap_or_default();
        let settings = serde_json::to_string_pretty(&report::settings(&self.model.settings.borrow())).unwrap_or_default();
        let all = format!("REPORT\n{}\n\nROBLOX\n{}\n\nSETTINGS\n{settings}\n\nLOG\n{log}", self.computer(), self.roblox());
        // Позначка на початку, щоб Блокнот не помилився з кодуванням.
        format!("\u{feff}{}", report::without_secrets(&report::hide(&all, &self.private_words())))
    }

    fn computer(&self) -> String {
        let m = system::memory();
        let room = self.supervisor.room(&self.usage.borrow());
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get());
        let cpu = system::read_registry(system::Hive::Machine, r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString").unwrap_or_default();
        let screens: Vec<String> = system::screens().iter().map(|s| format!("{}×{}", s.bounds.width, s.bounds.height)).collect();
        [
            format!("Altmate: {}, language {}", env!("CARGO_PKG_VERSION"), lang::code()),
            format!("Windows: {}", windows()),
            format!("CPU: {} (threads: {threads})", cpu.trim()),
            format!("Memory: {} GB, {}% in use", gigabytes(m.total_mb), m.percent),
            format!("Graphics card: {}", system::video_cards().join(", ")),
            format!("Screens: {}, scale {}%", screens.join(", "), (frame::system_scale() * 100.0).round()),
            format!("Free memory: about {} GB, one account takes about {} GB", gigabytes(room.free_mb()), gigabytes(room.each())),
        ]
        .join("\n")
    }

    fn roblox(&self) -> String {
        let folders = clients::roblox_folders();
        let newest = client_finder::newest(folders.iter().map(|f| f.as_path()), system::file_version);
        let mut lines = vec![
            format!("Version: {}", version(newest.as_deref())),
            format!("Launcher: {}", clients::launcher().unwrap_or("none".into())),
            format!("Several clients: {}", if self.multi.borrow().is_held() { "works" } else { "does not work" }),
            format!("Accounts in the app: {}", self.model.accounts.borrow().len()),
        ];
        let cpu = self.cpu.borrow();
        lines.extend(self.usage.borrow().iter().map(|u| {
            let who = self.supervisor.owner(u.pid).map_or("unknown".into(), |a| self.report_name(a.user_id));
            let state = if !u.responding { "not responding" } else if u.has_window() { "has a window" } else { "no window" };
            let load = cpu.get(&u.pid).copied().unwrap_or_default();
            format!("{who}: {state}, {} MB, CPU {load:.1}%, running for {}", u.memory_mb, clock(u.age(), true))
        }));
        lines.join("\n")
    }

    fn report_name(&self, id: i64) -> String {
        let at = self.model.accounts.borrow().iter().position(|a| a.user_id == id).unwrap_or_default();
        format!("Account {}", at + 1)
    }

    /// Що й на що замінити, щоб за звітом не впізнали гравця.
    fn private_words(&self) -> Vec<(String, String)> {
        let mut words = vec![];
        for a in self.model.accounts.borrow().iter() {
            let instead = self.report_name(a.user_id);
            words.extend([a.username.clone(), a.alias.clone(), a.user_id.to_string()].map(|word| (word, instead.clone())));
        }
        words.push((self.model.settings.borrow().last_follow.clone(), "(player)".into()));
        for (name, instead) in [("USERPROFILE", "%USERPROFILE%"), ("USERNAME", "(user)"), ("COMPUTERNAME", "(computer)")] {
            words.extend(std::env::var(name).ok().map(|value| (value, instead.into())));
        }
        words
    }
}
