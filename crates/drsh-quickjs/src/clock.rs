use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

/// The time a session's app calls waited for the terminal (`term.read`).
/// It is not app time: every [`Deadline`] of the session moves by it.
#[derive(Clone, Debug, Default)]
pub struct Pause(Arc<Mutex<Paused>>);

#[derive(Debug, Default)]
struct Paused {
    done: Duration,
    since: Option<Instant>,
    depth: u32,
}

impl Pause {
    /// All the time waited so far, a wait that goes on now too.
    pub fn total(&self) -> Duration {
        let paused = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        paused.done + paused.since.map_or(Duration::ZERO, |since| since.elapsed())
    }

    pub fn begin(&self) {
        let mut paused = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if paused.depth == 0 {
            paused.since = Some(Instant::now());
        }
        paused.depth = paused.depth.saturating_add(1);
    }

    pub fn end(&self) {
        let mut paused = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        paused.depth = paused.depth.saturating_sub(1);
        if paused.depth == 0
            && let Some(since) = paused.since.take()
        {
            paused.done += since.elapsed();
        }
    }
}

#[derive(Clone)]
pub struct Deadline {
    end: Instant,
    pause: Pause,
    paused_before: Duration,
}

impl Deadline {
    pub fn after(limit: Duration, pause: &Pause) -> Deadline {
        Deadline {
            end: Instant::now() + limit,
            pause: pause.clone(),
            paused_before: pause.total(),
        }
    }

    fn moved_end(&self) -> Instant {
        self.end + self.pause.total().saturating_sub(self.paused_before)
    }

    pub fn passed(&self) -> bool {
        Instant::now() >= self.moved_end()
    }

    pub fn left(&self) -> Duration {
        self.moved_end().saturating_duration_since(Instant::now())
    }
}
