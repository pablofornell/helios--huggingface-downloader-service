//! Tracks a connection attempt to the saved server, from the start of the navigation
//! until its page has loaded. Whoever ends the attempt first (page loaded, redirect
//! denied, time out, user changed server) wins; everyone else sees it as over.

use std::sync::{Mutex, PoisonError};

#[derive(Default)]
struct Inner {
    attempt: u64,
    armed: bool,
}

#[derive(Default)]
pub struct ConnectWatch {
    inner: Mutex<Inner>,
}

impl ConnectWatch {
    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Starts a new attempt, which replaces any running one. Returns its id.
    pub fn arm(&self) -> u64 {
        let mut s = self.lock();
        s.attempt += 1;
        s.armed = true;
        s.attempt
    }

    /// Whether attempt `id` is still the running one.
    pub fn is_current(&self, id: u64) -> bool {
        let s = self.lock();
        s.armed && s.attempt == id
    }

    /// Ends attempt `id`. True only for the caller that ended it.
    pub fn finish(&self, id: u64) -> bool {
        let mut s = self.lock();
        if s.armed && s.attempt == id {
            s.armed = false;
            true
        } else {
            false
        }
    }

    /// Ends the running attempt, whichever it is. True only if there was one.
    pub fn finish_any(&self) -> bool {
        let mut s = self.lock();
        std::mem::replace(&mut s.armed, false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_to_finish_wins() {
        let w = ConnectWatch::default();
        let id = w.arm();
        assert!(w.is_current(id));
        assert!(w.finish(id));
        assert!(!w.finish(id));
        assert!(!w.is_current(id));
        assert!(!w.finish_any());
    }

    #[test]
    fn a_new_attempt_makes_the_old_one_stale() {
        let w = ConnectWatch::default();
        let old = w.arm();
        let new = w.arm();
        assert!(!w.is_current(old));
        assert!(!w.finish(old));
        assert!(w.is_current(new));
        assert!(w.finish_any());
        assert!(!w.finish(new));
    }

    #[test]
    fn nothing_running_means_nothing_to_finish() {
        let w = ConnectWatch::default();
        assert!(!w.finish_any());
        assert!(!w.finish(0));
        assert!(!w.is_current(0));
    }

    #[test]
    fn finishing_any_stops_the_timer_of_that_attempt() {
        let w = ConnectWatch::default();
        let id = w.arm();
        assert!(w.finish_any());
        // The timer of `id` wakes up later and must find nothing to do.
        assert!(!w.finish(id));
    }
}
