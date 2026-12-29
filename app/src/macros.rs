//! Сторінка макросів: запис, відтворення, файли, окреме вікно поверх гри.

use rbx_core::{lang, mark, tr};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use rbx_core::api::{ApiError, Result};
use rbx_core::macros::Macro;
use rbx_core::text::clock;
use rbx_core::Cancel;
use rbx_ui::{Act, Kit, Live, MacroWindow};
use slint::ComponentHandle;

use crate::app::{from_thread, App};
use crate::list::table_row;
use crate::tasks::{sleep, work};
use crate::win::clients::Window;
use crate::win::recorder::{self, Played, Recorder};
use crate::win::{dialogs, frame, shortcuts};
use crate::{guard, log};

const FILE: dialogs::Kind = dialogs::Kind { title: mark!("Macro"), extension: "rbxmacro" };
const MAX_FILE: u64 = 20_000_000;
const CHOOSE: &str = mark!("Pick a macro in the list.");

#[derive(Default)]
pub struct State {
    recorder: RefCell<Option<Recorder>>,
    playing: RefCell<Option<Cancel>>,
}

impl State {
    pub fn is_busy(&self) -> bool {
        self.recorder.borrow().is_some() || self.playing.borrow().is_some()
    }

    pub fn stop(&self) {
        self.recorder.take();
        if let Some(playing) = self.playing.borrow().as_ref() {
            playing.cancel();
        }
    }
}

/// Відтворення, яке триває. Навіть після помилки вікно програми повернеться, а кнопка знову запускатиме.
struct Playing(Rc<App>);

impl Drop for Playing {
    fn drop(&mut self) {
        self.0.macros.playing.take();
        self.0.hide_for_macro(false);
        self.0.show_macro_state();
    }
}

impl App {
    pub fn show_macros(&self) {
        let s = self.model.settings.borrow();
        self.lists.macros.show(s.macros.iter().enumerate().map(|(i, m)| (i, table_row([m.name.clone(), m.steps.len().to_string(), clock(m.length(), false)]))));
    }

    fn show_macro_state(&self) {
        let (recording, playing) = (self.macros.recorder.borrow().is_some(), self.macros.playing.borrow().is_some());
        self.each_live(|live| {
            live.set_recording(recording);
            live.set_playing(playing);
        });
    }

    fn macro_status(&self, text: &str) {
        self.each_live(|live| live.set_macro_status(text.into()));
    }

    /// Головне вікно й окреме вікно макросів показують той самий стан.
    fn each_live(&self, show: impl Fn(&Live)) {
        show(&self.ui.global::<Live>());
        if let Some(side) = self.side.borrow().as_ref() {
            show(&side.global::<Live>());
        }
    }

    fn hide_for_macro(&self, hide: bool) {
        if self.model.settings.borrow().hide_while_macro {
            self.show_window(!hide);
        }
    }

    fn game_windows(&self) -> Vec<Window> {
        self.supervisor.windows().iter().map(|(c, _)| c.window).collect()
    }

    /// Вибраний макрос. Якщо макрос лише один, то він.
    fn one_macro(&self) -> Result<(usize, Macro)> {
        let s = self.model.settings.borrow();
        let index = self.lists.macros.first().or(if s.macros.len() == 1 { Some(0) } else { None });
        index.and_then(|i| Some((i, s.macros.get(i)?.clone()))).ok_or_else(|| lang::tr(CHOOSE).into())
    }

    // ---------- Запис ----------

    pub async fn toggle_record(self: &Rc<Self>) -> Result<()> {
        if self.macros.recorder.borrow().is_some() {
            return self.finish_record().await;
        }
        if self.macros.is_busy() {
            return Ok(());
        }
        if self.game_windows().is_empty() {
            return Err(tr!("Open Roblox first.").into());
        }
        let moves = self.model.settings.borrow().macro_mouse;
        let stop = || from_thread(|app| app.run(|app| async move { app.finish_record().await }));
        self.macros.recorder.replace(Some(Recorder::start(moves, stop)?));
        self.show_macro_state();
        self.macro_status(tr!("Recording. Switch to the Roblox window; F8 stops it."));
        self.hide_for_macro(true);
        Ok(())
    }

    async fn finish_record(self: &Rc<Self>) -> Result<()> {
        let Some(recorder) = self.macros.recorder.take() else { return Ok(()) };
        let steps = recorder.finish();
        self.hide_for_macro(false);
        self.show_macro_state();
        if steps.is_empty() {
            self.macro_status(tr!("Nothing was recorded: only actions in the Roblox window count."));
            return Ok(());
        }
        self.macro_status("");
        let count = self.model.settings.borrow().macros.len();
        if let Some(name) = self.prompt(tr!("Macro name"), tr!("Macro {}", count + 1)).await.filter(|n| !n.is_empty()) {
            self.add_macro(Macro { name, steps });
        }
        Ok(())
    }

    fn add_macro(&self, new: Macro) {
        log::write(tr!("Macro “{}” saved, steps: {}.", new.name, new.steps.len()));
        let index = {
            let mut s = self.model.settings.borrow_mut();
            s.macros.push(new);
            s.macros.len() - 1
        };
        self.save_settings();
        self.show_macros();
        self.lists.macros.select(Some(index));
    }

    // ---------- Відтворення ----------

    pub async fn toggle_play(self: &Rc<Self>) -> Result<()> {
        if let Some(playing) = self.macros.playing.borrow().as_ref() {
            playing.cancel();
            return Ok(());
        }
        if self.macros.is_busy() {
            return Ok(());
        }
        let (_, chosen) = self.one_macro()?;
        let mut windows = self.game_windows();
        if windows.is_empty() {
            return Err(tr!("No Roblox windows are open.").into());
        }
        let live = self.ui.global::<Live>();
        if !live.get_all_windows() {
            windows.truncate(1);
        }
        let repeats = live.get_repeats();
        recorder::forget_stop();
        let cancel = Cancel::new();
        self.macros.playing.replace(Some(cancel.clone()));
        let playing = Playing(self.clone());
        self.show_macro_state();
        self.hide_for_macro(true);
        let done = self.play(&chosen, &windows, repeats, &cancel).await;
        drop(playing);
        self.macro_status(match done {
            Played::Done => tr!("Done."),
            Played::LostWindow => tr!("Stopped: another window became active."),
            Played::Stopped => tr!("Stopped."),
        });
        Ok(())
    }

    async fn play(&self, what: &Macro, windows: &[Window], repeats: i32, cancel: &Cancel) -> Played {
        let mut turn = 0;
        while repeats == 0 || turn < repeats {
            let (speed, pause) = {
                let s = self.model.settings.borrow();
                (s.macro_speed, Duration::from_millis(s.macro_pause_ms.max(0) as u64))
            };
            let stop = cancel.clone();
            if turn > 0 && !work(move || recorder::wait(Instant::now() + pause, &stop)).await {
                return Played::Stopped;
            }
            turn += 1;
            for window in windows {
                self.macro_status(&tr!("Repeat {}. F8 stops it.", turn));
                let (what, window, cancel) = (what.clone(), *window, cancel.clone());
                let result = work(move || recorder::play(&what, window, speed, &cancel)).await;
                if result != Played::Done {
                    return result;
                }
            }
        }
        Played::Done
    }

    // ---------- Список і файли ----------

    pub async fn rename_macro(&self) -> Result<()> {
        let (index, old) = self.one_macro()?;
        if let Some(name) = self.prompt(tr!("Macro name"), &old.name).await.filter(|n| !n.is_empty()) {
            if let Some(m) = self.model.settings.borrow_mut().macros.get_mut(index) {
                m.name = name;
            }
            self.save_settings();
            self.show_macros();
        }
        Ok(())
    }

    pub async fn delete_macro(&self) -> Result<()> {
        let (index, old) = self.one_macro()?;
        if self.confirm(tr!("Remove the macro “{}”?", old.name)).await {
            self.model.settings.borrow_mut().macros.remove(index);
            self.save_settings();
            self.lists.macros.select(None);
            self.show_macros();
        }
        Ok(())
    }

    pub async fn open_macro(&self) -> Result<()> {
        let Some(file) = dialogs::open_file(self.handle(), FILE).await else { return Ok(()) };
        let name = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let read = work(move || {
            let small = file.metadata().is_ok_and(|m| m.len() <= MAX_FILE);
            std::fs::read_to_string(&file).ok().filter(|_| small).and_then(|text| Macro::parse(text.trim_start_matches('\u{feff}')))
        });
        let mut new = read.await.ok_or(tr!("This is not a macro file."))?;
        if new.name.is_empty() {
            new.name = name;
        }
        self.add_macro(new);
        Ok(())
    }

    pub async fn save_macro(&self) -> Result<()> {
        let (_, chosen) = self.one_macro()?;
        let name: String = chosen.name.chars().filter(|c| !c.is_control() && !r#"\/:*?"<>|"#.contains(*c)).collect();
        let Some(file) = dialogs::save_file(self.handle(), FILE, format!("{name}.rbxmacro")).await else { return Ok(()) };
        let text = serde_json::to_string(&chosen).map_err(|e| ApiError::from(e.to_string()))?;
        work(move || std::fs::write(&file, text)).await.map_err(|e| tr!("Could not save the file: {}", e).into())
    }

    // ---------- Окреме вікно ----------

    /// Переносить макроси між сторінкою та маленьким вікном.
    pub fn detach_macros(self: &Rc<Self>) {
        let side = self.side.take();
        let away = side.is_none();
        if let Some(window) = side {
            let _ = window.hide();
        } else if let Err(e) = self.open_side() {
            log::trace(&tr!("The separate window did not open: {}", e));
        }
        self.ui.global::<Live>().set_detached(away && self.side.borrow().is_some());
    }

    fn open_side(self: &Rc<Self>) -> std::result::Result<(), slint::PlatformError> {
        let window = MacroWindow::new()?;
        self.wire_actions(window.global::<Act>());
        window.global::<Kit>().on_number(|text, before| rbx_core::text::read_number(&text).unwrap_or(before));
        window.global::<Live>().set_macros(self.lists.macros.model());
        window.global::<Live>().set_macro_status(self.ui.global::<Live>().get_macro_status());
        shortcuts::listen(window.window(), || {});
        window.window().on_close_requested(|| {
            // Закривати вікно зсередини його ж події не можна, тому трохи згодом.
            slint::Timer::single_shot(Duration::ZERO, || guard(|| crate::app::with(|app| app.detach_macros())));
            slint::CloseRequestResponse::KeepWindowShown
        });
        let scale = self.ui.window().scale_factor();
        let (at, size) = (self.ui.window().position(), self.ui.window().size());
        let width = (420.0 * scale) as i32;
        window.window().set_position(slint::PhysicalPosition::new(at.x + size.width as i32 - width - (40.0 * scale) as i32, at.y + (60.0 * scale) as i32));
        window.show()?;
        self.side.replace(Some(window));
        self.show_macro_state();
        self.show_theme();
        self.run(|app| async move {
            // Вікно Windows з'являється не одразу.
            for _ in 0..40 {
                let ready = app.side.borrow().as_ref().and_then(|w| frame::of(w.window()));
                if let Some(handle) = ready {
                    frame::set_icon(handle);
                    app.show_theme();
                    break;
                }
                sleep(Duration::from_millis(25)).await;
            }
            Ok(())
        });
        Ok(())
    }
}
