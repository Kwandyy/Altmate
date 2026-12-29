//! Команди з кнопок і сторінки «Розкладка», «Монітор», «Швидкодія», «Налаштування».

use rbx_core::{lang, tr};
use std::rc::Rc;

use rbx_core::api::Result;
use rbx_core::feather::Light;
use rbx_core::graphics::{GraphicsApi, GraphicsOptions};
use rbx_core::layout::Size;
use rbx_core::text::{clock, gigabytes, number, tenth};
use rbx_core::{discord, Account, ApiError, ServerChoice, WindowPlace};
use rbx_ui::{Do, Live, Spot};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::app::App;
use crate::list::table_row;
use crate::log;
use crate::win::clients::{self, Window};
use crate::win::system::{self, startup};
use crate::win::frame;

impl App {
    /// Виконує команду з вікна програми.
    pub fn act(self: &Rc<Self>, what: Do) {
        match what {
            // Акаунти.
            Do::Add => self.run(|app| async move { app.add_account().await }),
            Do::Edit => self.edit_accounts(self.chosen()),
            Do::Remove => self.run(|app| async move { app.remove_accounts(app.chosen()).await }),
            Do::Check => self.run(|app| async move {
                let chosen = app.chosen();
                let accounts = if chosen.is_empty() { app.model.accounts.borrow().clone() } else { chosen };
                app.check_sessions(accounts).await;
                Ok(())
            }),
            Do::More => self.more_menu(),
            Do::View => {
                let mut s = self.model.settings.borrow_mut();
                s.compact_list = !s.compact_list;
                drop(s);
                self.save_settings();
                self.show_settings();
                self.show_accounts();
            }
            Do::Launch => self.launch(self.chosen()),
            Do::LaunchAll => self.launch(self.visible()),
            Do::CloseAll => self.run(|app| async move { app.close_all().await }),
            Do::Up => self.move_selected(-1),
            Do::Down => self.move_selected(1),
            Do::FixMulti => self.fix_multi(),
            Do::Filter => {
                self.show_accounts();
                self.show_buttons();
            }
            // Запуск.
            Do::Recent => self.recent_menu(),
            Do::ResizeAll => self.resize_all(),
            Do::QueueSkip => self.queue_skip(),
            Do::QueueGo => self.queue_go(),
            Do::PickServer => self.choose_server(),
            // Ігри та сервери.
            Do::GamesOpen => self.open_games(),
            Do::GamesSearch => self.run(|app| async move { app.search_games(false).await }),
            Do::GamesMore => self.run(|app| async move { app.search_games(true).await }),
            Do::GamesSection => self.show_section(),
            Do::GamePick => self.run(|app| async move { app.pick_game() }),
            Do::GameKeep => self.run(|app| async move { app.keep_game() }),
            Do::ServersShow => self.run(|app| async move { app.load_servers(false).await }),
            Do::ServersMore => self.run(|app| async move { app.load_servers(true).await }),
            Do::ServersSort => self.show_servers(),
            Do::ServerPick => self.run(|app| async move { app.pick_server_row() }),
            Do::ServerSmallest => self.run(|app| async move { app.pick_server_by(ServerChoice::Smallest) }),
            Do::ServerRandom => self.run(|app| async move { app.pick_server_by(ServerChoice::Random) }),
            Do::FavoriteAdd => self.run(|app| async move { app.add_favorite_place().await }),
            Do::FavoritePick => self.run(|app| async move { app.pick_favorite() }),
            Do::FavoriteRemove => self.run(|app| async move { app.remove_favorite() }),
            Do::PlacesShow => self.run(|app| async move { app.load_places().await }),
            Do::PlacePick => self.run(|app| async move { app.pick_place() }),
            Do::OutfitsShow => self.run(|app| async move { app.load_outfits().await }),
            Do::OutfitWear => self.run(|app| async move { app.wear_outfit().await }),
            // Вікна Roblox.
            Do::Arrange => self.run(|app| async move {
                app.arrange().await;
                Ok(())
            }),
            Do::WindowUp => self.each_owner(|app, ids| ids.iter().for_each(|id| app.move_by(*id, -1))),
            // Знизу вгору: інакше два сусідні акаунти лише помінялися б місцями між собою.
            Do::WindowDown => self.each_owner(|app, ids| ids.iter().rev().for_each(|id| app.move_by(*id, 1))),
            Do::WindowGrid => self.each_owner(|app, ids| app.change(ids, |a| a.out_of_grid = !a.out_of_grid)),
            Do::WindowPin => self.each_owner(|app, ids| {
                app.change(ids, |a| {
                    if let Some(place) = app.window_of(a.user_id).and_then(clients::read_place) {
                        (a.window, a.pin_window) = (Some(place), true);
                    }
                });
            }),
            Do::WindowUnpin => self.each_owner(|app, ids| app.change(ids, |a| a.pin_window = false)),
            Do::WindowShow => self.each_window(clients::show),
            Do::WindowMinimize => self.each_window(clients::minimize),
            Do::WindowFrames => self.run(|app| async move {
                clients::set_frames(app.supervisor.windows().iter().map(|(c, _)| c.window).collect(), false, false).await;
                app.show_page();
                Ok(())
            }),
            Do::WindowClose => self.run(|app| async move { app.close_clients(app.lists.windows.chosen()).await }),
            Do::MonitorShow => {
                let chosen = self.lists.monitor.chosen();
                let usage = self.usage.borrow();
                usage.iter().filter(|u| u.has_window() && chosen.contains(&u.pid)).for_each(|u| clients::show(u.window));
            }
            Do::MonitorClose => self.run(|app| async move { app.close_clients(app.lists.monitor.chosen()).await }),
            Do::MinimizeAll => clients::minimize_all(),
            Do::CleanMemory => self.clean_memory(),
            // Набори.
            Do::PresetSave => self.run(|app| async move { app.save_preset().await }),
            Do::PresetRun => self.run(|app| async move { app.run_chosen_preset() }),
            Do::PresetUpdate => self.run(|app| async move { app.update_preset().await }),
            Do::PresetRename => self.run(|app| async move { app.rename_preset().await }),
            Do::PresetDetails => self.run(|app| async move { app.describe_preset().await }),
            Do::PresetDelete => self.run(|app| async move { app.delete_preset().await }),
            Do::PresetStartup => self.choose_startup_preset(),
            // Швидкодія.
            Do::Feather => self.toggle_feather(),
            Do::MainAccount => self.choose_main_account(),
            Do::ThemePick => self.pick_theme(),
            Do::GraphicsReady => self.choose_graphics(),
            Do::GraphicsReset => {
                self.set_graphics(GraphicsOptions::default());
                log::write(tr!("Roblox graphics: default from the next launch."));
            }
            // Макроси.
            Do::Record => self.run(|app| async move { app.toggle_record().await }),
            Do::Play => self.run(|app| async move { app.toggle_play().await }),
            Do::Detach => self.detach_macros(),
            Do::MacroOpen => self.run(|app| async move { app.open_macro().await }),
            Do::MacroSave => self.run(|app| async move { app.save_macro().await }),
            Do::MacroRename => self.run(|app| async move { app.rename_macro().await }),
            Do::MacroDelete => self.run(|app| async move { app.delete_macro().await }),
            // Програма.
            Do::Startup => self.run(|app| async move {
                let done = startup::set(app.ui.global::<Live>().get_startup_on());
                app.ui.global::<Live>().set_startup_on(startup::enabled()); // показуємо те, що справді діє
                Ok(done?)
            }),
            Do::AfkNow => self.run(|app| async move { app.anti_afk(true).await }),
            Do::AlertTest => self.run(|app| async move { app.test_alert().await }),
            Do::Theme => self.open_theme(),
            Do::Report => self.run(|app| async move { app.save_report().await }),
            Do::UpdateCheck => self.run(|app| async move { app.check_updates_now().await }),
            Do::UpdateOpen => self.open_update(),
            Do::OpenLog => {
                if let Some(file) = log::file() {
                    let _ = std::process::Command::new("notepad.exe").arg(file).spawn();
                }
            }
        }
    }

    pub fn go_to(self: &Rc<Self>, tab: i32) {
        self.ui.global::<Live>().set_tab(tab);
        self.show_page();
    }

    fn move_selected(self: &Rc<Self>, step: isize) {
        match self.lists.accounts.first() {
            Some(id) => self.move_by(id, step),
            None => self.run(|_| async { Err(lang::tr(crate::accounts::NOTHING_CHOSEN).into()) }),
        }
    }

    fn fix_multi(self: &Rc<Self>) {
        if !self.model.settings.borrow().multi_client {
            self.go_to(8);
        } else if !self.multi.borrow().is_held() {
            self.run(|app| async move {
                if app.prepare_multi().await {
                    log::write(tr!("Several clients: ready."));
                }
                Ok(())
            });
        }
    }

    /// Оновлює те, що показує відкрита сторінка.
    pub fn show_page(&self) {
        match self.ui.global::<Live>().get_tab() {
            0 => self.show_feather(),
            1 => self.show_room(),
            3 => self.show_windows(),
            4 => {
                self.show_monitor();
                self.show_charts();
            }
            6 => {
                self.show_memory();
                self.show_room();
                self.show_feather();
            }
            8 => self.show_program(),
            _ => {}
        }
    }

    // ---------- Розкладка ----------

    fn show_windows(&self) {
        let windows = self.supervisor.windows();
        self.lists.windows.show(windows.iter().enumerate().map(|(i, (client, owner))| {
            let place = if clients::is_minimized(client.window) {
                tr!("minimized").into()
            } else {
                let game = clients::game_size(client.window);
                clients::read_place(client.window).map_or(String::new(), |p| format!("{}, {} · {}×{}", p.x, p.y, game.width, game.height))
            };
            let grid = match owner {
                Some(a) if a.pin_window => tr!("pinned"),
                Some(a) if a.out_of_grid => tr!("no"),
                _ => tr!("yes"),
            };
            let name = owner.as_ref().map_or(tr!("unknown").into(), |a| self.model.shown(a));
            (client.pid, table_row([(i + 1).to_string(), name, client.pid.to_string(), place, grid.into()]))
        }));
        let in_grid = |a: &Account| !a.out_of_grid && !a.pin_window;
        let names: Vec<String> = if windows.is_empty() {
            self.chosen().iter().filter(|a| in_grid(a)).map(|a| self.model.shown(a)).collect()
        } else {
            windows.iter().filter(|(_, a)| a.as_ref().is_none_or(in_grid)).map(|(_, a)| a.as_ref().map_or("?".into(), |a| self.model.shown(a))).collect()
        };
        self.show_preview(&names);
    }

    /// Зразок: як вікна стануть на екрані.
    fn show_preview(&self, names: &[String]) {
        let layout = self.model.settings.borrow().layout;
        let screens = system::screens();
        let live = self.ui.global::<Live>();
        let titles = screens.iter().enumerate().map(|(i, s)| SharedString::from(format!("{}: {}×{}", i + 1, s.bounds.width, s.bounds.height)));
        live.set_screens(ModelRc::new(VecModel::from_iter(titles)));
        let wanted = usize::try_from(layout.monitor).unwrap_or_default().min(screens.len().saturating_sub(1));
        let work = screens.get(wanted).map_or(system::desktop(), |s| s.work);
        let area = WindowPlace::new(0, 0, work.width.max(1), work.height.max(1));
        let frame = if layout.borderless { Size::default() } else { frame::border(self.ui.window().scale_factor()) };
        let cells = if names.is_empty() { vec![] } else { layout.cells(names.len(), area, frame) };
        let part = |n: i32, of: i32| n as f32 / of as f32;
        let spots = cells.iter().zip(names).enumerate().map(|(i, (c, name))| Spot {
            x: part(c.x, area.width),
            y: part(c.y, area.height),
            w: part(c.width, area.width),
            h: part(c.height, area.height),
            text: format!("{}. {name}", i + 1).into(),
        });
        live.set_aspect(part(area.width, area.height));
        live.set_spots(ModelRc::new(VecModel::from_iter(spots)));
    }

    /// Дія з акаунтами, вікна яких вибрано в таблиці.
    fn each_owner(self: &Rc<Self>, action: impl FnOnce(&Rc<Self>, &[i64])) {
        let owners = self.owners(&self.lists.windows.chosen());
        if owners.is_empty() {
            self.run(|_| async { Err(tr!("Pick a window in the table whose account is known.").into()) });
            return;
        }
        action(self, &owners);
        self.show_page();
    }

    fn each_window(&self, action: fn(Window)) {
        let chosen = self.lists.windows.chosen();
        self.supervisor.windows().iter().filter(|(c, _)| chosen.contains(&c.pid)).for_each(|(c, _)| action(c.window));
        self.show_page();
    }

    fn resize_all(&self) {
        let size = self.model.settings.borrow().layout.size();
        match self.supervisor.resize_all() {
            0 => log::write(tr!("No Roblox windows are open.")),
            n => log::write(tr!("Size {}×{} applied to windows: {}.", size.width, size.height, n)),
        }
        self.show_page();
    }

    // ---------- Монітор ----------

    fn show_monitor(&self) {
        let usage = self.usage.borrow();
        let cpu = self.cpu.borrow();
        self.lists.monitor.show(usage.iter().map(|u| {
            let name = match self.supervisor.owner(u.pid) {
                Some(a) => self.model.shown(&a),
                None if u.has_window() => tr!("unknown").into(),
                None => tr!("background process").into(),
            };
            let state = if !u.responding {
                tr!("not responding")
            } else if u.has_window() {
                tr!("running")
            } else {
                tr!("no window")
            };
            let load = format!("{}%", tenth(cpu.get(&u.pid).copied().unwrap_or_default()));
            (u.pid, table_row([name, state.into(), u.pid.to_string(), load, tr!("{} MB", number(u.memory_mb)), clock(u.age(), true)]))
        }));
    }

    fn clean_memory(&self) {
        self.usage.replace(clients::usage());
        if self.usage.borrow().is_empty() {
            log::write(tr!("Roblox is not running."));
            return;
        }
        let before = self.roblox_memory();
        self.usage.borrow().iter().for_each(|u| clients::trim_memory(u.pid));
        self.usage.replace(clients::usage());
        log::write(tr!("Roblox memory: was {} MB, now {} MB.", number(before), number(self.roblox_memory())));
        self.show_header();
        self.show_page();
    }

    // ---------- Швидкодія ----------

    fn show_memory(&self) {
        let m = system::memory();
        let cpu = self.cpu.borrow().values().sum();
        let roblox = number(self.roblox_memory());
        let text = tr!("In use: {} of {} GB ({}%). Roblox: {} MB, CPU {}%.", gigabytes(m.used_mb), gigabytes(m.total_mb), m.percent, roblox, tenth(cpu));
        self.ui.global::<Live>().set_total_memory(text.into());
    }

    /// Скільки ще акаунтів витримає комп'ютер.
    fn show_room(&self) {
        self.ui.global::<Live>().set_room(self.supervisor.room(&self.usage.borrow()).text().into());
    }

    fn show_feather(&self) {
        let feather = self.model.settings.borrow().feather;
        let light = feather.map_or_else(|| Light::lightest(system::memory().total_mb), |f| f.set);
        let what = tr!("lowest graphics, {}\u{a0}FPS, {}\u{a0}×\u{a0}{} windows, at most {} at a time", light.fps_cap, light.width, light.height, light.max_clients);
        let text = if feather.is_some() {
            tr!("Works for accounts you launch from now on: {}. Turn it off and everything goes back to how it was.", what)
        } else {
            tr!("A light mode for weak computers. One button turns on everything you need: {}, and the rest of the power goes to the window you play in.", what)
        };
        self.ui.global::<Live>().set_feather_hint(text.into());
    }

    fn toggle_feather(self: &Rc<Self>) {
        let on = {
            let mut s = self.model.settings.borrow_mut();
            if s.feather.is_some() {
                s.turn_feather_off();
            } else {
                s.turn_feather_on(system::memory().total_mb);
            }
            s.normalize();
            s.feather.is_some()
        };
        self.save_settings();
        self.show_everything();
        let now = if on { tr!("on") } else { tr!("off, everything is back as it was") };
        let open = if self.usage.borrow().iter().any(|u| u.has_window()) { tr!(" Open windows will change once you restart them.") } else { "" };
        log::write(tr!("Feather mode: {}.{}", now, open));
    }

    // ---------- Головний акаунт ----------

    /// Список, з якого вибирають акаунт, що працює на повну.
    pub fn show_main_account(&self) {
        let main = self.model.settings.borrow().main_account;
        let accounts = self.visible_everywhere();
        let live = self.ui.global::<Live>();
        let names = accounts.iter().map(|a| SharedString::from(self.model.shown(a)));
        live.set_main_names(ModelRc::new(VecModel::from_iter(std::iter::once(tr!("none").into()).chain(names))));
        live.set_main_index(accounts.iter().position(|a| a.user_id == main).map_or(0, |i| i as i32 + 1));
    }

    fn choose_main_account(&self) {
        let index = self.ui.global::<Live>().get_main_index();
        let account = usize::try_from(index - 1).ok().and_then(|i| self.visible_everywhere().get(i).map(|a| a.user_id));
        self.set_main_account(account.unwrap_or_default());
    }

    pub fn set_main_account(&self, id: i64) {
        self.model.settings.borrow_mut().main_account = id;
        self.save_settings();
        self.show_main_account();
        self.show_accounts();
    }

    /// Який готовий вибір діє та що саме буде записано.
    pub fn show_graphics(&self) {
        let graphics = self.model.settings.borrow().graphics;
        let plain = GraphicsOptions { api: GraphicsApi::Default, ..graphics };
        let ready = GraphicsOptions::ready();
        let live = self.ui.global::<Live>();
        live.set_graphics_ready(ready.iter().position(|(_, g)| *g == plain).unwrap_or(ready.len()) as i32);
        let flags: Vec<String> = graphics.flags().iter().map(|(key, value)| format!("{key} = {value}")).collect();
        live.set_flags(if flags.is_empty() { tr!("Nothing will be changed.").into() } else { flags.join("\n").into() });
    }

    fn choose_graphics(&self) {
        let index = self.ui.global::<Live>().get_graphics_ready();
        let now = self.model.settings.borrow().graphics;
        let chosen = usize::try_from(index).ok().and_then(|i| GraphicsOptions::ready().get(i).map(|(_, g)| *g));
        self.set_graphics(chosen.map_or(now, |g| GraphicsOptions { api: now.api, ..g }));
    }

    fn set_graphics(&self, graphics: GraphicsOptions) {
        self.model.settings.borrow_mut().graphics = graphics;
        self.save_settings();
        self.show_settings();
    }

    // ---------- Налаштування ----------

    fn show_program(&self) {
        let live = self.ui.global::<Live>();
        live.set_startup_on(startup::enabled());
        let hint = match clients::launcher() {
            Some(strap) => tr!("{} controls how Roblox starts on this computer. It may close the previous window, so for several accounts keep “directly”.", strap),
            None => tr!("This is about Voidstrap, Bloxstrap and Fishstrap. No such launcher is set right now.").into(),
        };
        live.set_launcher(hint.into());
    }

    async fn test_alert(&self) -> Result<()> {
        let url = self.model.settings.borrow().alert_url.clone();
        if !discord::is_valid(&url) {
            return Err(tr!("This is not a Discord webhook address. It starts with https://discord.com/api/webhooks/").into());
        }
        let sent = self.send_alert(url, tr!("Altmate: alerts work.").into()).await;
        log::write(if sent { tr!("Test alert sent.") } else { tr!("Discord did not accept the alert. Check the address.") });
        Ok::<_, ApiError>(())
    }
}
