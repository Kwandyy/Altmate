//! Ігри, сервери, улюблене, місця гри та образи. Вибране потрапляє на сторінку «Запуск».

use rbx_core::{lang, mark, tr, trn};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

use rbx_core::api::{GameInfo, GameSection, OutfitInfo, PlaceInfo, Result, RobloxApi, ServerInfo};
use rbx_core::squad::pick_server;
use rbx_core::text::number;
use rbx_core::{ApiError, Cancel, LaunchTarget, SavedGame, ServerChoice};
use rbx_ui::{Live, Tile};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use crate::app::App;
use crate::images::{self, Addresses};
use crate::list::{table_row, List};
use crate::menu::Entry;

const NOT_A_GAME: &str = mark!("Paste a game link or a Place ID.");
const PICTURE_SIDE: f32 = 118.0;

const CHOOSE_GAME: &str = mark!("Pick a game in the list.");

#[derive(Default)]
pub struct State {
    opened: Cell<bool>,
    /// Гра, яку програма сама вписала в поля сторінки.
    offered: RefCell<SharedString>,
    sections: RefCell<Vec<GameSection>>,
    games: RefCell<Vec<GameInfo>>,
    /// Що шукали та з якої сторінки продовжувати.
    query: RefCell<String>,
    next: RefCell<Option<String>>,
    servers: RefCell<Vec<ServerInfo>>,
    servers_place: Cell<i64>,
    servers_next: RefCell<Option<String>>,
    /// Картинки, які завантажуються зараз: ігор, улюбленого, образів.
    loading: [RefCell<Cancel>; 3],
}

fn place_id(text: &str) -> Result<i64> {
    match LaunchTarget::parse(text, "") {
        Some(LaunchTarget::Place(id)) => Ok(id),
        _ => Err(lang::tr(NOT_A_GAME).into()),
    }
}

impl App {
    /// Записує гру на сторінку «Запуск» і відкриває її.
    pub fn choose_game(self: &Rc<Self>, place: i64, job: &str) {
        {
            let mut s = self.model.settings.borrow_mut();
            s.last_place = place.to_string();
            s.last_job = job.into();
            s.launch_mode = if job.is_empty() { 0 } else { 1 };
        }
        self.save_settings();
        self.show_settings();
        self.go_to(1);
    }

    /// Гра зі сторінки «Запуск», якщо там справді гра.
    fn current_place(&self) -> Option<i64> {
        LaunchTarget::parse(&self.model.settings.borrow().last_place, "").and_then(|t| t.place_id())
    }

    pub fn recent_menu(&self) {
        let recent = self.model.settings.borrow().recent.clone();
        let entries = recent.into_iter().map(|g| Entry::new(g.to_string(), move |app| app.choose_game(g.place_id, "")));
        let mut entries: Vec<Entry> = entries.collect();
        if entries.is_empty() {
            entries.push(Entry::note(tr!("Your recent games will appear here")));
        }
        self.open_menu(entries);
    }

    /// Сторінку відкрили: перший раз завантажує добірки ігор.
    pub fn open_games(self: &Rc<Self>) {
        let live = self.ui.global::<Live>();
        if let Some(place) = self.current_place() {
            // Вибрали іншу гру на сторінці «Запуск»: поля йдуть за нею, якщо в них не писали свого.
            let place = SharedString::from(place.to_string());
            let old = self.games.offered.replace(place.clone());
            let free = |now: SharedString| now.is_empty() || now == old;
            if free(live.get_servers_place()) {
                live.set_servers_place(place.clone());
            }
            if free(live.get_places_place()) {
                live.set_places_place(place);
            }
        }
        if self.games.opened.replace(true) {
            return;
        }
        self.show_favorites();
        self.run(|app| async move {
            // Без добірок лишається пошук.
            let Ok(sections) = app.net.with_cancel(&app.closing).ask(RobloxApi::sections).await else {
                app.games.opened.set(false);
                return Ok(());
            };
            let names = std::iter::once(tr!("Collection…")).chain(sections.iter().map(|s| s.title.as_str()));
            let live = app.ui.global::<Live>();
            live.set_sections(ModelRc::new(VecModel::from_iter(names.map(SharedString::from))));
            let first = !sections.is_empty() && app.games.games.borrow().is_empty() && app.games.query.borrow().is_empty();
            app.games.sections.replace(sections);
            if first {
                live.set_section(1);
                app.show_section();
            }
            Ok(())
        });
    }

    // ---------- Ігри ----------

    pub fn show_section(self: &Rc<Self>) {
        let index = self.ui.global::<Live>().get_section();
        let games = usize::try_from(index - 1).ok().and_then(|i| self.games.sections.borrow().get(i).map(|s| s.games.clone()));
        if let Some(games) = games {
            self.games.query.take(); // пошук, який ще триває, вже ні до чого
            self.set_next_games(None);
            self.games.games.replace(games);
            self.show_games();
        }
    }

    fn set_next_games(&self, next: Option<String>) {
        self.ui.global::<Live>().set_games_more(next.is_some());
        self.games.next.replace(next);
    }

    pub async fn search_games(self: &Rc<Self>, more: bool) -> Result<()> {
        let live = self.ui.global::<Live>();
        if !more {
            self.games.query.replace(live.get_game_query().trim().into());
            self.set_next_games(None);
        }
        let query = self.games.query.borrow().clone();
        let page = self.games.next.borrow().clone().unwrap_or_default();
        if query.is_empty() || more && page.is_empty() {
            return Ok(());
        }
        let asked = query.clone();
        let (found, next) = self.net.with_cancel(&self.closing).ask(move |api| api.search_games(&asked, &page)).await?;
        if *self.games.query.borrow() != query {
            return Ok(()); // поки чекали, шукали вже інше
        }
        live.set_section(0);
        self.set_next_games(next);
        let nothing = found.is_empty() && !more;
        {
            let mut games = self.games.games.borrow_mut();
            if !more {
                games.clear();
            }
            let known: HashSet<i64> = games.iter().map(|g| g.place_id).collect();
            games.extend(found.into_iter().filter(|g| !known.contains(&g.place_id)));
        }
        self.show_games();
        if nothing { Err(tr!("Nothing found.").into()) } else { Ok(()) }
    }

    fn show_games(self: &Rc<Self>) {
        let games = self.games.games.borrow();
        let tiles = games.iter().map(|g| {
            let rating = g.rating.map_or(String::new(), |r| format!("{r}%  •  "));
            (g.place_id, g.name.clone(), tr!("{}{} playing", rating, number(g.playing)))
        });
        self.show_tiles(|app| &app.lists.games, 0, tiles.collect(), RobloxApi::icons);
    }

    fn chosen_game(&self) -> Option<GameInfo> {
        let id = self.lists.games.first()?;
        self.games.games.borrow().iter().find(|g| g.place_id == id).cloned()
    }

    pub fn pick_game(self: &Rc<Self>) -> Result<()> {
        self.choose_game(self.chosen_game().ok_or(lang::tr(CHOOSE_GAME))?.place_id, "");
        Ok(())
    }

    pub fn keep_game(self: &Rc<Self>) -> Result<()> {
        let game = self.chosen_game().ok_or(lang::tr(CHOOSE_GAME))?;
        self.add_favorite(SavedGame { place_id: game.place_id, name: game.name });
        Ok(())
    }

    /// Показує плитки й довантажує картинки, яких ще немає.
    fn show_tiles(self: &Rc<Self>, list: fn(&App) -> &List<i64, Tile>, slot: usize, tiles: Vec<(i64, String, String)>, pictures: Addresses) {
        let mut missing = vec![];
        let rows: Vec<_> = tiles
            .into_iter()
            .map(|(id, title, note)| {
                let picture = list(self).row(&id).map(|t| t.picture).filter(|p| p.size().width > 0);
                if picture.is_none() {
                    missing.push(id);
                }
                (id, Tile { title: title.into(), note: note.into(), picture: picture.unwrap_or_default(), on: false })
            })
            .collect();
        list(self).show(rows);
        // Картинки попереднього списку вже ні до чого.
        let cancel = Cancel::new();
        self.games.loading[slot].replace(cancel.clone()).cancel();
        self.run(|app| async move {
            let net = app.net.with_cancel(&cancel);
            let side = (PICTURE_SIDE * app.ui.window().scale_factor()).round() as u32;
            images::load(&net, missing, pictures, &[side], false, |id, mut images| {
                if let Some(image) = images.pop() {
                    list(&app).update(&id, |tile| tile.picture = image);
                }
            })
            .await;
            Ok(())
        });
    }

    // ---------- Улюблене ----------

    fn show_favorites(self: &Rc<Self>) {
        let favorites = self.model.settings.borrow().favorites.clone();
        let tiles = favorites.into_iter().map(|g| (g.place_id, if g.name.is_empty() { g.place_id.to_string() } else { g.name }, String::new()));
        self.show_tiles(|app| &app.lists.favorites, 1, tiles.collect(), RobloxApi::icons);
    }

    fn add_favorite(self: &Rc<Self>, game: SavedGame) {
        let mut s = self.model.settings.borrow_mut();
        if s.favorites.iter().all(|g| g.place_id != game.place_id) {
            s.favorites.push(game);
        }
        drop(s);
        self.save_settings();
        self.show_favorites();
    }

    pub async fn add_favorite_place(self: &Rc<Self>) -> Result<()> {
        let live = self.ui.global::<Live>();
        let place_id = place_id(&live.get_favorite_place())?;
        let name = self.net.with_cancel(&self.closing).ask(move |api| api.game_name(place_id)).await?.unwrap_or_default();
        self.add_favorite(SavedGame { place_id, name });
        live.set_favorite_place(Default::default());
        Ok(())
    }

    pub fn pick_favorite(self: &Rc<Self>) -> Result<()> {
        self.choose_game(self.lists.favorites.first().ok_or(lang::tr(CHOOSE_GAME))?, "");
        Ok(())
    }

    pub fn remove_favorite(self: &Rc<Self>) -> Result<()> {
        let place = self.lists.favorites.first().ok_or(lang::tr(CHOOSE_GAME))?;
        self.model.settings.borrow_mut().favorites.retain(|g| g.place_id != place);
        self.save_settings();
        self.show_favorites();
        Ok(())
    }

    // ---------- Сервери ----------

    /// Кнопка «Вибрати сервер…» зі сторінки «Запуск».
    pub fn choose_server(self: &Rc<Self>) {
        let place = self.current_place();
        let live = self.ui.global::<Live>();
        live.set_servers_place(place.map_or(SharedString::new(), |p| p.to_string().into()));
        live.set_games_tab(1);
        self.go_to(2);
        if place.is_some() {
            self.run(|app| async move { app.load_servers(false).await });
        }
    }

    pub async fn load_servers(self: &Rc<Self>, more: bool) -> Result<()> {
        let live = self.ui.global::<Live>();
        if !more {
            self.games.servers_place.set(place_id(&live.get_servers_place())?);
            self.games.servers_next.take();
            self.games.servers.borrow_mut().clear();
            // Сервери попередньої гри не мають лишитися у списку, якщо Roblox не відповість.
            live.set_servers_more(false);
            self.show_servers();
        }
        let place = self.games.servers_place.get();
        let cursor = self.games.servers_next.borrow().clone().unwrap_or_default();
        if more && cursor.is_empty() {
            return Ok(());
        }
        let (found, next) = self.net.with_cancel(&self.closing).ask(move |api| api.servers(place, &cursor)).await?;
        if self.games.servers_place.get() != place {
            return Ok(()); // поки чекали, відкрили іншу гру
        }
        {
            let mut servers = self.games.servers.borrow_mut();
            let known: HashSet<String> = servers.iter().map(|s| s.job.clone()).collect();
            servers.extend(found.into_iter().filter(|s| !known.contains(&s.job)));
        }
        live.set_servers_more(next.is_some());
        self.games.servers_next.replace(next);
        self.show_servers();
        if self.games.servers.borrow().is_empty() { Err(tr!("This game has no open servers right now.").into()) } else { Ok(()) }
    }

    pub fn show_servers(&self) {
        let mut servers = self.games.servers.borrow().clone();
        match self.ui.global::<Live>().get_servers_sort() {
            0 => servers.sort_by_key(|s| s.playing),
            1 => servers.sort_by_key(|s| -s.playing),
            2 => servers.sort_by_key(|s| if s.ping > 0 { s.ping } else { i32::MAX }),
            _ => servers.sort_by_key(|s| -s.fps),
        }
        self.lists.servers.show(servers.into_iter().map(|s| {
            let ping = if s.ping > 0 { tr!("{} ms", s.ping) } else { "—".into() };
            let fps = if s.fps > 0 { s.fps.to_string() } else { "—".into() };
            (s.job.clone(), table_row([format!("{} / {}", s.playing, s.max_players), ping, fps, s.job]))
        }));
    }

    pub fn pick_server_row(self: &Rc<Self>) -> Result<()> {
        let job = self.lists.servers.first().ok_or(tr!("Pick a server in the list."))?;
        self.choose_game(self.games.servers_place.get(), &job);
        Ok(())
    }

    pub fn pick_server_by(self: &Rc<Self>, choice: ServerChoice) -> Result<()> {
        let servers = self.games.servers.borrow().clone();
        if servers.is_empty() {
            return Err(tr!("Press “Show servers” first.").into());
        }
        if let Some(server) = pick_server(&servers, choice, 1) {
            self.choose_game(self.games.servers_place.get(), &server.job);
        }
        Ok(())
    }

    // ---------- Місця гри ----------

    pub async fn load_places(&self) -> Result<()> {
        let place = place_id(&self.ui.global::<Live>().get_places_place())?;
        let places = self.net.with_cancel(&self.closing).ask(move |api| api.places(place)).await?;
        let nothing = places.is_empty();
        self.lists.places.show(places.into_iter().map(|PlaceInfo { place_id, name }| (place_id, table_row([name, place_id.to_string()]))));
        if nothing { Err(tr!("Roblox did not list the places of this game.").into()) } else { Ok(()) }
    }

    pub fn pick_place(self: &Rc<Self>) -> Result<()> {
        self.choose_game(self.lists.places.first().ok_or(tr!("Pick a place in the list."))?, "");
        Ok(())
    }

    // ---------- Образи ----------

    pub async fn load_outfits(self: &Rc<Self>) -> Result<()> {
        let name = self.ui.global::<Live>().get_outfits_player().trim().to_owned();
        if name.is_empty() {
            return Ok(());
        }
        let user = self.find_player(&name).await?;
        let outfits = self.net.with_cancel(&self.closing).ask(move |api| api.outfits(user)).await?;
        let nothing = outfits.is_empty();
        let tiles = outfits.into_iter().map(|OutfitInfo { id, name }| (id, name, String::new()));
        self.show_tiles(|app| &app.lists.outfits, 2, tiles.collect(), RobloxApi::outfit_images);
        if nothing { Err(tr!("This player has no saved outfits.").into()) } else { Ok(()) }
    }

    pub async fn wear_outfit(&self) -> Result<()> {
        let outfit = self.lists.outfits.first().ok_or(tr!("Pick an outfit in the list."))?;
        let account = self.selected_one().ok_or(tr!("Pick an account in the list on the left first."))?;
        let missing = self.net.with_cancel(&self.closing).ask(move |api| api.wear_outfit(&account, outfit)).await?;
        self.save_accounts();
        self.tell(match missing {
            0 => tr!("The outfit is on.").into(),
            n => trn!("The outfit is on, but the account does not own {} item.", "The outfit is on, but the account does not own {} items.", n),
        })
        .await;
        Ok::<_, ApiError>(())
    }
}
