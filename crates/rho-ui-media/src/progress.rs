//! What the slot's holder is doing, and how long each step took. A native
//! call that never returns can't report itself, so say it before the call.

use std::cell::Cell;
use std::fmt::Write as _;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

struct Step {
    stream: &'static str,
    name: &'static str,
    entered: usize,
    total: Duration,
}

struct Progress {
    steps: Vec<Step>,
    /// The step running now, by index, and since when.
    current: Option<(usize, Instant)>,
}

// One slot (`supervisor::reserve`), so one record. It outlives the permit, to
// say what the last holder did.
static PROGRESS: Mutex<Progress> = Mutex::new(Progress {
    steps: Vec::new(),
    current: None,
});

thread_local! {
    /// Whether this thread's steps are not the holder's.
    static ASIDE: Cell<bool> = const { Cell::new(false) };
}

/// Keeps what this thread does out of the record, as it decodes without the
/// slot.
pub(crate) fn leave_out_thread() {
    ASIDE.set(true);
}

fn lock() -> MutexGuard<'static, Progress> {
    PROGRESS.lock().expect("decode progress lock")
}

impl Progress {
    fn leave(&mut self, now: Instant) {
        if let Some((index, since)) = self.current.take() {
            self.steps[index].total += now - since;
        }
    }

    fn enter(&mut self, stream: &'static str, name: &'static str, now: Instant) {
        self.leave(now);
        // Packets repeat the same few steps, so this stays short.
        let known = self
            .steps
            .iter()
            .position(|step| (step.stream, step.name) == (stream, name));
        let index = known.unwrap_or_else(|| {
            self.steps.push(Step {
                stream,
                name,
                entered: 0,
                total: Duration::ZERO,
            });
            self.steps.len() - 1
        });
        self.steps[index].entered += 1;
        self.current = Some((index, now));
    }

    fn report(&self, now: Instant) -> String {
        let mut report = match self.current {
            Some((index, since)) => {
                let Step { stream, name, .. } = self.steps[index];
                format!("in {stream} {name} for {:?}", now - since)
            }
            None => "slot free".to_owned(),
        };
        report.push_str("; so far:");
        for step in &self.steps {
            let Step {
                stream,
                name,
                entered,
                total,
            } = step;
            let _ = write!(report, " [{stream} {name} x{entered} {total:?}]");
        }
        report
    }
}

/// A new holder has the slot: forget the last one's steps.
pub(crate) fn begin() {
    let mut progress = lock();
    progress.steps.clear();
    progress.current = None;
    progress.enter("file", "read", Instant::now());
}

pub(crate) fn enter(stream: &'static str, name: &'static str) {
    if ASIDE.get() {
        return;
    }
    lock().enter(stream, name, Instant::now());
}

pub(crate) fn end() {
    lock().leave(Instant::now());
}

/// The step the slot's holder is in, and the time spent in each so far.
/// For diagnosing a clip that doesn't start, not for display.
pub fn progress() -> String {
    lock().report(Instant::now())
}
