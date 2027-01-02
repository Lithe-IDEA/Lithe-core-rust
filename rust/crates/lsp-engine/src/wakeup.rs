//! A signal that ends a session thread's wait early.
//!
//! The session threads have nothing to do for minutes at a time, so they sleep until their next
//! deadline instead of looking again every few milliseconds, which would keep the processor from
//! idling for each running server.

use std::sync::{Condvar, Mutex};
use std::time::Duration;

/// Remembers one wake-up, so one that comes before the wait is not lost.
#[derive(Default)]
pub(crate) struct Wakeup {
    woken: Mutex<bool>,
    signal: Condvar,
}

impl Wakeup {
    /// Ends the current wait, or the next one if none is under way.
    pub(crate) fn wake(&self) {
        *self
            .woken
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = true;
        self.signal.notify_one();
    }

    /// Waits for a wake-up, at most `limit`.
    pub(crate) fn wait(&self, limit: Duration) {
        let woken = self
            .woken
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let (mut woken, _) = self
            .signal
            .wait_timeout_while(woken, limit, |woken| !*woken)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *woken = false;
    }
}
