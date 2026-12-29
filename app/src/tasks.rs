//! Довгі справи поза потоком вікна, щоб програма ніколи не зависала.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::future::{poll_fn, Future};
use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
use std::pin::Pin;
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

type Job = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct Pool {
    jobs: VecDeque<Job>,
    idle: usize,
    threads: usize,
}

static POOL: Mutex<Pool> = Mutex::new(Pool { jobs: VecDeque::new(), idle: 0, threads: 0 });
static MORE: Condvar = Condvar::new();
/// Більшість справ чекає на мережу, тож потоків може бути більше, ніж ядер.
const MAX_THREADS: usize = 12;

fn pool() -> MutexGuard<'static, Pool> {
    POOL.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Потік бере справи по черзі, а без діла за кілька секунд зникає й звільняє пам'ять.
fn worker() {
    let mut pool = pool();
    loop {
        if let Some(job) = pool.jobs.pop_front() {
            drop(pool);
            job();
            pool = self::pool();
            continue;
        }
        pool.idle += 1;
        let (next, wait) = MORE.wait_timeout(pool, Duration::from_secs(10)).unwrap_or_else(PoisonError::into_inner);
        pool = next;
        pool.idle -= 1;
        if wait.timed_out() && pool.jobs.is_empty() {
            pool.threads -= 1;
            return;
        }
    }
}

struct Slot<T> {
    result: Option<std::thread::Result<T>>,
    waiting: Option<Waker>,
}

/// Результат справи, яка виконується в іншому потоці.
pub struct Work<T>(Arc<Mutex<Slot<T>>>);

impl<T> Future for Work<T> {
    type Output = T;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<T> {
        let mut slot = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        match slot.result.take() {
            Some(Ok(value)) => Poll::Ready(value),
            Some(Err(panic)) => {
                drop(slot);
                resume_unwind(panic)
            }
            None => {
                slot.waiting = Some(cx.waker().clone());
                Poll::Pending
            }
        }
    }
}

/// Виконує справу в окремому потоці. Поки вона триває, вікно програми працює як завжди.
pub fn work<T: Send + 'static>(job: impl FnOnce() -> T + Send + 'static) -> Work<T> {
    let slot = Arc::new(Mutex::new(Slot { result: None, waiting: None }));
    let done = slot.clone();
    let mut pool = pool();
    pool.jobs.push_back(Box::new(move || {
        let result = catch_unwind(AssertUnwindSafe(job));
        let waiting = {
            let mut slot = done.lock().unwrap_or_else(PoisonError::into_inner);
            slot.result = Some(result);
            slot.waiting.take()
        };
        if let Some(waker) = waiting {
            waker.wake();
        }
    }));
    if pool.idle < pool.jobs.len() && pool.threads < MAX_THREADS {
        pool.threads += 1;
        std::thread::spawn(worker);
    }
    drop(pool);
    MORE.notify_one();
    Work(slot)
}

/// Виконує дію в потоці вікна, не чекаючи на неї. Помилка в ній не закриває програму.
pub fn spawn(action: impl Future<Output = ()> + 'static) {
    let safe = async move {
        // Подробиці вже записано в журнал там, де помилка сталася.
        let _ = futures_lite::FutureExt::catch_unwind(AssertUnwindSafe(action)).await;
    };
    if slint::spawn_local(safe).is_err() {
        crate::log::trace("The action did not start: the window is gone.");
    }
}

struct Waiting<T> {
    value: Option<T>,
    waker: Option<Waker>,
}

/// Відповідь, на яку чекає дія в потоці вікна.
pub struct Reply<T>(Rc<RefCell<Waiting<T>>>);

impl<T> Reply<T> {
    pub fn give(&self, value: T) {
        let waker = {
            let mut waiting = self.0.borrow_mut();
            waiting.value = Some(value);
            waiting.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

pub fn reply<T>() -> (Reply<T>, impl Future<Output = T>) {
    let slot = Rc::new(RefCell::new(Waiting { value: None, waker: None }));
    let answer = slot.clone();
    let wait = poll_fn(move |cx| {
        let mut waiting = answer.borrow_mut();
        match waiting.value.take() {
            Some(value) => Poll::Ready(value),
            None => {
                waiting.waker = Some(cx.waker().clone());
                Poll::Pending
            }
        }
    });
    (Reply(slot), wait)
}

/// Чекає, не зупиняючи вікна програми.
pub async fn sleep(time: Duration) {
    let (done, wait) = reply();
    // Таймер живе разом із цією дією: якщо її скасують, він теж зникне.
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::SingleShot, time, move || done.give(()));
    wait.await;
    drop(timer);
}

/// Позначка «ця дія вже триває». Знімається сама, навіть якщо дія завершилася помилкою.
pub struct Busy<'a>(&'a Cell<bool>);

impl<'a> Busy<'a> {
    /// Нічого, якщо дія вже триває.
    pub fn take(flag: &'a Cell<bool>) -> Option<Self> {
        (!flag.replace(true)).then_some(Self(flag))
    }
}

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.set(false);
    }
}
