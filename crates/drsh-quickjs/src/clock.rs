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
    turn: Option<Turn>,
    turns: u64,
}

#[derive(Debug, Clone, Copy)]
struct Turn {
    number: u64,
    at: Instant,
    paused: Duration,
}

impl Pause {
    /// All the time waited so far, a wait that goes on now too.
    pub fn total(&self) -> Duration {
        let paused = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        paused.done + paused.since.map_or(Duration::ZERO, |since| since.elapsed())
    }

    /// A `term.read` got keys and the kernel granted them (the same rule
    /// as the kernel's turn, `Kernel::app_read_done`): the app time of
    /// every call of the session that started before starts again, in
    /// full. The limits hold between two inputs, not for a whole session.
    pub fn new_turn(&self) {
        let total = self.total();
        let mut paused = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        paused.turns += 1;
        paused.turn = Some(Turn {
            number: paused.turns,
            at: Instant::now(),
            paused: total,
        });
    }

    /// The app time since the last turn, if one started after `turns`
    /// turns: the time since its read got keys, less the waits since.
    pub fn since_turn(&self, turns: u64) -> Option<Duration> {
        let turn = self.turn().filter(|turn| turn.number > turns)?;
        let waited = self.total().saturating_sub(turn.paused);
        Some(turn.at.elapsed().saturating_sub(waited))
    }

    pub fn turns(&self) -> u64 {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).turns
    }

    fn turn(&self) -> Option<Turn> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner).turn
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
    limit: Duration,
    pause: Pause,
    paused_before: Duration,
    turns_before: u64,
}

impl Deadline {
    pub fn after(limit: Duration, pause: &Pause) -> Deadline {
        Deadline {
            end: Instant::now() + limit,
            limit,
            pause: pause.clone(),
            paused_before: pause.total(),
            turns_before: pause.turns(),
        }
    }

    fn moved_end(&self) -> Instant {
        match self.pause.turn() {
            Some(turn) if turn.number > self.turns_before => {
                turn.at + self.limit + self.pause.total().saturating_sub(turn.paused)
            }
            _ => self.end + self.pause.total().saturating_sub(self.paused_before),
        }
    }

    pub fn passed(&self) -> bool {
        Instant::now() >= self.moved_end()
    }

    pub fn left(&self) -> Duration {
        self.moved_end().saturating_duration_since(Instant::now())
    }
}

/// The time since it started, on the monotonic clock.
pub struct Stopwatch(Instant);

impl Stopwatch {
    pub fn start() -> Stopwatch {
        Stopwatch(Instant::now())
    }

    pub fn elapsed(&self) -> Duration {
        self.0.elapsed()
    }
}
