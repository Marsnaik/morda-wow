//! Планировщик пробуждений: поток спит до ближайшего срока и будит цикл событий.
//!
//! Штатный `ControlFlow::WaitUntil` в winit на Windows заметно жжёт процессор,
//! поэтому вместо него держим один спящий поток с условной переменной: пока
//! делать нечего — процесс не просыпается вовсе.

use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Поток-будильник.
pub(crate) struct Ticker {
    shared: Arc<(Mutex<Instant>, Condvar)>,
    _thread: std::thread::JoinHandle<()>,
}

impl Ticker {
    pub(crate) fn start(wake: impl Fn() -> bool + Send + 'static) -> Self {
        let shared = Arc::new((
            Mutex::new(Instant::now() + Duration::from_secs(3600)),
            Condvar::new(),
        ));
        let thread_shared = shared.clone();
        let thread = std::thread::spawn(move || {
            let (deadline, signal) = &*thread_shared;
            loop {
                let target = match deadline.lock() {
                    Ok(guard) => *guard,
                    Err(_) => break,
                };
                let now = Instant::now();
                if target > now {
                    let guard = match deadline.lock() {
                        Ok(guard) => guard,
                        Err(_) => break,
                    };
                    let (guard, timeout) = match signal.wait_timeout(guard, target - now) {
                        Ok(result) => result,
                        Err(_) => break,
                    };
                    let moved = *guard > Instant::now();
                    drop(guard);
                    // разбудили раньше срока — значит срок перенесли
                    if moved || !timeout.timed_out() {
                        continue;
                    }
                }
                if !wake() {
                    break;
                }
                // основной поток назначит новый срок; ждём, чтобы не спамить
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        Self {
            shared,
            _thread: thread,
        }
    }

    /// Назначает ближайший срок. Главный поток — хозяин срока, поэтому
    /// значение всегда перезаписываем, иначе просроченный срок зациклит поток.
    pub(crate) fn set_deadline(&self, at: Instant) {
        let (deadline, signal) = &*self.shared;
        if let Ok(mut guard) = deadline.lock() {
            *guard = at;
            signal.notify_one();
        }
    }
}
