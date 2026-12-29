//! Хід запуску: хто зараз завантажується, скільки ще чекати, і кнопки, щоб чекати менше чи більше.

use rbx_core::tr;
use std::time::Duration;

use rbx_core::squad::LaunchStage;
use rbx_core::text::{gigabytes, span};
use rbx_ui::Live;
use slint::ComponentHandle;

use crate::app::App;
use crate::supervisor::Choice;

/// Черга запуску, яка саме рухається.
#[derive(Default)]
pub struct Queue {
    total: usize,
    /// До кого черга вже дійшла.
    begun: Vec<i64>,
    now: Option<(i64, LaunchStage)>,
    /// Про паузу вже сказали біля годинника.
    told: bool,
}

impl Queue {
    pub fn new(total: usize) -> Self {
        Self { total, ..Self::default() }
    }

    fn place(&self, id: i64) -> String {
        let at = self.begun.iter().position(|p| *p == id).unwrap_or(self.begun.len());
        tr!("{} of {}", at + 1, self.total)
    }
}

/// Рядок над кнопкою запуску. Кнопки без напису немає.
#[derive(Default)]
struct View {
    text: String,
    skip: bool,
    go: &'static str,
}

impl App {
    /// Черга дійшла до цього акаунта або щось із ним зробила.
    pub fn queue_moved(&self, id: i64, stage: LaunchStage) {
        if stage == LaunchStage::Waiting {
            return;
        }
        if let Some(queue) = self.queue.borrow_mut().as_mut() {
            queue.now = Some((id, stage));
            if !queue.begun.contains(&id) {
                queue.begun.push(id);
            }
        }
        self.show_progress();
    }

    pub fn show_progress(&self) {
        let view = self.progress().unwrap_or_default();
        if self.supervisor.paused().is_some() {
            self.tell_about_pause(&view.text);
        }
        let live = self.ui.global::<Live>();
        live.set_progress(view.text.into());
        live.set_progress_skip(view.skip);
        live.set_progress_go(view.go.into());
    }

    fn tell_about_pause(&self, text: &str) {
        let told = self.queue.borrow_mut().as_mut().is_none_or(|q| std::mem::replace(&mut q.told, true));
        if !told {
            self.tell_in_tray(text);
        }
    }

    fn progress(&self) -> Option<View> {
        let queue = self.queue.borrow();
        let queue = queue.as_ref()?;
        let name = |id: i64| self.model.find(id).map(|a| self.model.shown(&a));
        if let Some((id, room)) = self.supervisor.paused() {
            let text = tr!("Paused, {}: {} is waiting for memory. About {} GB is free, {} GB is needed. Close extra apps or accounts and launching will go on by itself.", queue.place(id), name(id)?, gigabytes(room.free_mb()), gigabytes(room.each_mb));
            return Some(View { text, skip: true, go: tr!("Launch anyway") });
        }
        let (id, stage) = queue.now?;
        let ahead = format!("{}: {}", queue.place(id), name(id)?);
        if stage == LaunchStage::Launching {
            return Some(View { text: tr!("{} is launching", ahead), ..View::default() });
        }
        if let Some((time, limit)) = self.supervisor.loading_time(id).filter(|_| stage == LaunchStage::Launched) {
            let time = Duration::from_secs(time.as_secs());
            return Some(View { text: tr!("{} is loading for {}, waiting up to {}", ahead, span(time), span(limit)), skip: true, go: tr!("Wait longer") });
        }
        let what = match stage {
            LaunchStage::Failed => tr!("did not launch"),
            LaunchStage::Skipped => tr!("skipped"),
            _ => tr!("launched"),
        };
        let next = if queue.begun.len() < queue.total { tr!(", the next one is coming") } else { "" };
        Some(View { text: format!("{ahead} {what}{next}"), ..View::default() })
    }

    /// Не чекати на того, хто завантажується, або не запускати того, кому бракує пам'яті.
    pub fn queue_skip(&self) {
        if self.supervisor.paused().is_some() {
            self.supervisor.choose(Choice::Skip);
        } else if let Some((id, _)) = self.queue.borrow().as_ref().and_then(|q| q.now) {
            self.supervisor.skip(id);
        }
        self.show_progress();
    }

    /// Запустити попри брак пам'яті або дати акаунту більше часу.
    pub fn queue_go(&self) {
        if self.supervisor.paused().is_some() {
            self.supervisor.choose(Choice::Launch);
        } else if let Some((id, _)) = self.queue.borrow().as_ref().and_then(|q| q.now) {
            self.supervisor.wait_longer(id);
        }
        self.show_progress();
    }
}
