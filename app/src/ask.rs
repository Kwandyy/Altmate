//! Короткі питання й повідомлення поверх вікна. Якщо їх кілька, показуються по черзі.

use rbx_core::tr;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;

use rbx_ui::Ask;
use slint::ComponentHandle;

use crate::app::App;
use crate::tasks::{reply, Reply};

#[derive(Default)]
struct Question {
    title: String,
    text: String,
    /// Початковий текст поля. Нічого, якщо поля немає.
    input: Option<String>,
    secret: bool,
    yes: &'static str,
    /// Порожньо, якщо відмовитися не можна.
    no: &'static str,
}

/// Введений текст, якщо людина погодилася.
type Answer = Option<String>;

#[derive(Default)]
pub struct State {
    waiting: RefCell<VecDeque<(Question, Reply<Answer>)>>,
    open: RefCell<Option<Reply<Answer>>>,
    odd: Cell<bool>,
}

impl App {
    /// Повідомлення, яке треба просто прочитати.
    pub async fn tell(&self, text: impl Into<String>) {
        self.question(Question { text: text.into(), yes: tr!("OK"), ..Default::default() }).await;
    }

    pub async fn confirm(&self, text: impl Into<String>) -> bool {
        self.question(Question { text: text.into(), yes: tr!("Yes"), no: tr!("No"), ..Default::default() }).await.is_some()
    }

    /// Просить ввести текст. Нічого, якщо людина передумала.
    pub async fn prompt(&self, title: impl Into<String>, value: impl Into<String>) -> Answer {
        self.question(Question { title: title.into(), input: Some(value.into()), yes: tr!("OK"), no: tr!("Cancel"), ..Default::default() }).await
    }

    pub async fn prompt_secret(&self, title: impl Into<String>) -> Answer {
        self.question(Question { title: title.into(), input: Some(String::new()), secret: true, yes: tr!("OK"), no: tr!("Cancel"), ..Default::default() }).await
    }

    async fn question(&self, question: Question) -> Answer {
        let (reply, answer) = reply();
        self.ask.waiting.borrow_mut().push_back((question, reply));
        self.next_question();
        answer.await
    }

    fn next_question(&self) {
        if self.ask.open.borrow().is_some() {
            return;
        }
        let Some((question, reply)) = self.ask.waiting.borrow_mut().pop_front() else { return };
        self.ask.open.replace(Some(reply));
        self.ask.odd.set(!self.ask.odd.get());
        let ask = self.ui.global::<Ask>();
        ask.set_title(question.title.into());
        ask.set_text(question.text.into());
        ask.set_input(question.input.is_some());
        ask.set_secret(question.secret);
        ask.set_value(question.input.unwrap_or_default().into());
        ask.set_yes(question.yes.into());
        ask.set_no(question.no.into());
        ask.set_odd(self.ask.odd.get());
        ask.set_open(true);
        // У згорнутому вікні питання ніхто не побачить.
        self.show_window(true);
    }

    pub fn answer(&self, yes: bool) {
        let Some(reply) = self.ask.open.take() else { return };
        let ask = self.ui.global::<Ask>();
        let value = ask.get_value().trim().to_owned();
        ask.set_value(Default::default()); // там міг бути пароль
        ask.set_open(false);
        reply.give(yes.then_some(value));
        self.next_question();
    }
}
