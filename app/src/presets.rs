//! Набори: хто, куди і з якими налаштуваннями заходить.

use rbx_core::text::date_format;
use rbx_core::tr;
use std::rc::Rc;

use rbx_core::api::Result;
use rbx_core::{Account, LaunchPoint, Preset};
use rbx_ui::Live;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::accounts::ids;
use crate::app::App;
use crate::launch::{to_servers, Mode};
use crate::list::table_row;
use crate::log;
use crate::win::clients;

fn yes_no(on: bool) -> &'static str {
    if on { tr!("yes") } else { tr!("no") }
}

impl App {
    pub fn show_presets(&self) {
        let s = self.model.settings.borrow();
        self.lists.presets.show(s.presets.iter().map(|p| {
            let saved = p.saved.map_or(String::new(), |at| at.with_timezone(&chrono::Local).format(&format!("{} %H:%M", date_format())).to_string());
            (p.name.clone(), table_row([p.name.clone(), p.accounts.len().to_string(), saved, self.names(&self.members(p))]))
        }));
        let live = self.ui.global::<Live>();
        let names = std::iter::once(tr!("nothing")).chain(s.presets.iter().map(|p| p.name.as_str()));
        live.set_preset_names(ModelRc::new(VecModel::from_iter(names.map(SharedString::from))));
        let startup = s.presets.iter().position(|p| !s.startup_preset.is_empty() && p.name == s.startup_preset);
        live.set_preset_startup(startup.map_or(0, |i| i as i32 + 1));
    }

    /// Акаунти набору, які ще є в програмі.
    fn members(&self, preset: &Preset) -> Vec<Account> {
        self.model.accounts.borrow().iter().filter(|a| preset.accounts.contains(&a.user_id)).cloned().collect()
    }

    /// Вибраний у таблиці набір. Якщо набір лише один, то він.
    fn one_preset(&self) -> Result<Preset> {
        let s = self.model.settings.borrow();
        let name = self.lists.presets.first();
        let found = s.presets.iter().find(|p| Some(&p.name) == name.as_ref()).or(if s.presets.len() == 1 { s.presets.first() } else { None });
        found.cloned().ok_or_else(|| tr!("Pick a preset in the list.").into())
    }

    fn presets_changed(&self) {
        self.save_settings();
        self.show_presets();
    }

    fn make_preset(&self, name: &str) -> Result<Preset> {
        let open: Vec<Account> = self.model.accounts.borrow().iter().filter(|a| self.supervisor.is_open(a.user_id)).cloned().collect();
        let who = if open.is_empty() { self.chosen() } else { open };
        if who.is_empty() {
            return Err(tr!("Launch or tick the accounts that should be in the preset.").into());
        }
        let s = self.model.settings.borrow();
        let mut preset = Preset::from(name, ids(&who), &s.last_place, &s.last_job, &s);
        preset.mode = s.launch_mode;
        preset.private_link = s.last_private.clone();
        preset.follow = s.last_follow.clone();
        for id in ids(&who) {
            preset.windows.extend(self.window_of(id).and_then(clients::read_place).map(|place| (id, place)));
            let server = self.place_now(id).filter(|p| p.place_id > 0 && !p.job.is_empty());
            preset.servers.extend(server.map(|p| (id, LaunchPoint { place_id: p.place_id, job_id: p.job })));
        }
        Ok(preset)
    }

    /// Замінює набір із такою назвою або додає новий.
    fn put_preset(&self, preset: Preset) {
        let mut s = self.model.settings.borrow_mut();
        match s.presets.iter_mut().find(|p| p.name == preset.name) {
            Some(old) => *old = preset,
            None => s.presets.push(preset),
        }
        drop(s);
        self.presets_changed();
    }

    pub async fn save_preset(&self) -> Result<()> {
        let live = self.ui.global::<Live>();
        let title = live.get_preset_name().trim().to_owned();
        if title.is_empty() {
            return Err(tr!("Enter a name for the preset.").into());
        }
        let exists = self.model.settings.borrow().presets.iter().any(|p| p.name == title);
        if exists && !self.confirm(tr!("Replace the preset “{}”?", title)).await {
            return Ok(());
        }
        let preset = self.make_preset(&title)?;
        let count = preset.accounts.len();
        self.put_preset(preset);
        self.lists.presets.select(Some(title.clone()));
        live.set_preset_name(Default::default());
        log::write(tr!("Preset “{}” saved: accounts {}.", title, count));
        Ok(())
    }

    pub async fn update_preset(&self) -> Result<()> {
        let name = self.one_preset()?.name;
        if self.confirm(tr!("Save what is running now to the preset “{}”?", name)).await {
            self.put_preset(self.make_preset(&name)?);
            log::write(tr!("Preset “{}” updated.", name));
        }
        Ok(())
    }

    pub async fn rename_preset(&self) -> Result<()> {
        let name = self.one_preset()?.name;
        let Some(title) = self.prompt(tr!("New name"), &name).await.filter(|t| !t.is_empty() && *t != name) else { return Ok(()) };
        {
            let mut s = self.model.settings.borrow_mut();
            if s.presets.iter().any(|p| p.name == title) {
                return Err(tr!("There is already a preset with this name.").into());
            }
            if s.startup_preset == name {
                s.startup_preset = title.clone();
            }
            s.presets.iter_mut().filter(|p| p.name == name).for_each(|p| p.name = title.clone());
        }
        self.presets_changed();
        self.lists.presets.select(Some(title));
        Ok(())
    }

    pub async fn delete_preset(&self) -> Result<()> {
        let name = self.one_preset()?.name;
        if self.confirm(tr!("Remove the preset “{}”?", name)).await {
            let mut s = self.model.settings.borrow_mut();
            s.presets.retain(|p| p.name != name);
            if s.startup_preset == name {
                s.startup_preset.clear();
            }
            drop(s);
            self.presets_changed();
        }
        Ok(())
    }

    pub async fn describe_preset(&self) -> Result<()> {
        let p = self.one_preset()?;
        let place = match Mode::from_index(p.mode) {
            Mode::Private => tr!("private server").into(),
            Mode::Follow => tr!("to player {}", p.follow),
            _ if p.place.is_empty() => tr!("not set").into(),
            _ => p.place.clone(),
        };
        let fps = if p.fps_cap > 0 { p.fps_cap.to_string() } else { tr!("do not change").into() };
        let size = if p.layout.has_size() { format!("{}×{}", p.layout.width, p.layout.height) } else { tr!("as in Roblox").into() };
        self.tell(tr!("{}\n\nAccounts: {}\nWhere: {}\nSaved servers: {} of {}\nWindow positions: {}\n\nAll on one server: {}\nAnti-AFK: {}\nRestart: {}\nFPS: {}\nWindow size: {}", p.name, self.names(&self.members(&p)), place, p.servers.len(), p.accounts.len(), p.windows.len(), yes_no(p.same_server), yes_no(p.anti_afk), yes_no(p.auto_relaunch), fps, size))
        .await;
        Ok(())
    }

    /// Який набір запускати разом із програмою.
    pub fn choose_startup_preset(&self) {
        let index = self.ui.global::<Live>().get_preset_startup();
        let mut s = self.model.settings.borrow_mut();
        let name = usize::try_from(index - 1).ok().and_then(|i| s.presets.get(i)).map(|p| p.name.clone());
        s.startup_preset = name.unwrap_or_default();
        drop(s);
        self.save_settings();
    }

    pub fn run_chosen_preset(self: &Rc<Self>) -> Result<()> {
        self.run_preset(self.one_preset()?);
        Ok(())
    }

    pub fn run_preset(self: &Rc<Self>, p: Preset) {
        if self.is_running() {
            return;
        }
        {
            let mut s = self.model.settings.borrow_mut();
            s.under_feather(|s| p.apply_to(s));
            s.last_place = p.place.clone();
            s.last_job = p.job.clone();
            s.launch_mode = p.mode;
            s.last_private = p.private_link.clone();
            s.last_follow = p.follow.clone();
            s.normalize();
        }
        for account in self.model.accounts.borrow_mut().iter_mut().filter(|a| p.accounts.contains(&a.user_id)) {
            if let Some(place) = p.windows.get(&account.user_id) {
                account.remember(*place, p.layout.has_size());
            }
        }
        let accounts = self.members(&p);
        self.checked.replace(accounts.iter().map(|a| a.user_id).collect());
        self.show_everything();
        self.save_settings();
        self.save_accounts();
        log::write(tr!("Preset “{}”.", p.name));
        let servers = to_servers(&p.servers);
        let rejoin = self.model.settings.borrow().rejoin_servers && !accounts.is_empty() && accounts.iter().all(|a| servers.contains_key(&a.user_id));
        if rejoin {
            let plan = accounts.into_iter().map(|a| (servers.get(&a.user_id).cloned(), a)).collect();
            self.run(|app| async move { app.launch_all(plan).await });
        } else {
            self.launch(accounts);
        }
    }
}
