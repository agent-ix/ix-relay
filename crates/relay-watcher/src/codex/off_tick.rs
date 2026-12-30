// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (c) 2026 Agent-IX
//! Daemon and Herdr calls made on threads of their own, so that a slow answer costs the
//! watcher's loop at most a short, bounded wait.

use std::{
    collections::HashMap,
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use ix_trace_rs::implements;

/// How long one tick waits for one answer.
const GRACE: Duration = Duration::from_millis(250);
/// How long one tick waits for all answers together.
const TICK_WAIT: Duration = Duration::from_secs(1);
/// How long an unused key is remembered.
const FORGET_AFTER: Duration = Duration::from_secs(60);
/// The most questions of one kind asked at once.
const MAX_RUNNING: usize = 32;

/// What is left of the time one tick may wait for answers of every kind.
#[derive(Debug, Clone)]
pub(super) struct TickWait {
    left: Arc<Mutex<Duration>>,
    /// The most one answer may take of it.
    grace: Duration,
    /// What a new tick has.
    whole: Duration,
}

impl Default for TickWait {
    fn default() -> Self {
        Self {
            left: Arc::new(Mutex::new(TICK_WAIT)),
            grace: GRACE,
            whole: TICK_WAIT,
        }
    }
}

impl TickWait {
    fn lock(&self) -> MutexGuard<'_, Duration> {
        self.left.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Every answer is waited for, so that a test on a loaded host gets it.
    #[cfg(test)]
    pub(super) fn patient() -> Self {
        let long = Duration::from_secs(20);
        Self {
            left: Arc::new(Mutex::new(long)),
            grace: long,
            whole: long,
        }
    }

    /// Starts a tick: its whole waiting time is available again.
    pub(super) fn begin_tick(&self) {
        *self.lock() = self.whole;
    }
}

/// How a job given to [`OffTick::run`] stands when its tick stops waiting for it.
#[derive(Debug)]
pub(super) enum Ran<T> {
    /// It ended with this result.
    Done(T),
    /// It still runs, or ended without a result.
    Unknown,
    /// It never started.
    NotStarted,
}

/// One kind of question, asked at most once at a time per key.
#[derive(Debug)]
pub(super) struct OffTick<T> {
    wait: TickWait,
    /// How old an answer that came after its tick stopped waiting may be when it is used.
    fresh: Duration,
    shared: Arc<Shared<T>>,
}

#[derive(Debug)]
struct Shared<T> {
    state: Mutex<State<T>>,
    changed: Condvar,
}

#[derive(Debug)]
struct State<T> {
    slots: HashMap<String, Slot<T>>,
}

#[derive(Debug)]
struct Slot<T> {
    started: Instant,
    running: bool,
    answer: Option<(Instant, T)>,
}

impl<T> Clone for OffTick<T> {
    fn clone(&self) -> Self {
        Self {
            wait: self.wait.clone(),
            fresh: self.fresh,
            shared: Arc::clone(&self.shared),
        }
    }
}

impl<T> Shared<T> {
    fn lock(&self) -> MutexGuard<'_, State<T>> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Frees the key when the question ends, also by a panic.
struct Asking<T> {
    shared: Arc<Shared<T>>,
    key: String,
    answer: Option<T>,
}

impl<T> Asking<T> {
    fn finish(mut self, answer: T) {
        self.answer = Some(answer);
    }
}

impl<T> Drop for Asking<T> {
    fn drop(&mut self) {
        if let Some(slot) = self.shared.lock().slots.get_mut(&self.key) {
            slot.running = false;
            slot.answer = self.answer.take().map(|answer| (Instant::now(), answer));
        }
        self.shared.changed.notify_all();
    }
}

impl<T: Send + 'static> OffTick<T> {
    pub(super) fn new(wait: &TickWait, fresh: Duration) -> Self {
        Self {
            wait: wait.clone(),
            fresh,
            shared: Arc::new(Shared {
                state: Mutex::new(State {
                    slots: HashMap::new(),
                }),
                changed: Condvar::new(),
            }),
        }
    }

    /// The answer to `question` for `key`, or `None` when it is not in yet. Each answer
    /// is returned once. The question is asked again at most once per `every`.
    #[implements("FR-075-AC-15")]
    pub(super) fn ask(
        &self,
        key: &str,
        every: Duration,
        question: impl FnOnce() -> T + Send + 'static,
    ) -> Option<T> {
        let mut state = self.shared.lock();
        if let Some(answer) = take(&mut state, key, self.fresh) {
            return Some(answer);
        }
        let due = state
            .slots
            .get(key)
            .is_none_or(|slot| !slot.running && slot.started.elapsed() >= every);
        if due {
            (state, _) = self.start(state, key, question);
        }
        take(&mut self.wait_for(state, key), key, self.fresh)
    }

    /// Runs `job` for `key` once and waits for it as long as the tick allows. A job that
    /// takes longer goes on; [`OffTick::running`] tells when it ended.
    #[implements("FR-075-AC-15")]
    pub(super) fn run(&self, key: &str, job: impl FnOnce() -> T + Send + 'static) -> Ran<T> {
        let state = self.shared.lock();
        if state.slots.get(key).is_some_and(|slot| slot.running) {
            return Ran::NotStarted;
        }
        let (state, started) = self.start(state, key, job);
        if !started {
            return Ran::NotStarted;
        }
        take(&mut self.wait_for(state, key), key, Duration::MAX).map_or(Ran::Unknown, Ran::Done)
    }

    /// Whether a job or question for `key` still runs.
    pub(super) fn running(&self, key: &str) -> bool {
        self.shared
            .lock()
            .slots
            .get(key)
            .is_some_and(|slot| slot.running)
    }

    /// Starts `job` on a thread of its own, unless too many run already.
    fn start<'a>(
        &'a self,
        mut state: MutexGuard<'a, State<T>>,
        key: &str,
        job: impl FnOnce() -> T + Send + 'static,
    ) -> (MutexGuard<'a, State<T>>, bool) {
        if state.slots.values().filter(|slot| slot.running).count() >= MAX_RUNNING {
            return (state, false);
        }
        // Keys nobody asked about for a while are forgotten.
        state
            .slots
            .retain(|_, slot| slot.running || slot.started.elapsed() < FORGET_AFTER);
        state.slots.insert(
            key.to_owned(),
            Slot {
                started: Instant::now(),
                running: true,
                answer: None,
            },
        );
        let asking = Asking {
            shared: Arc::clone(&self.shared),
            key: key.to_owned(),
            answer: None,
        };
        drop(state);
        // A thread that cannot start drops `asking`, which frees the key.
        let started = std::thread::Builder::new()
            .name("codex-ask".into())
            .spawn(move || asking.finish(job()))
            .is_ok();
        (self.shared.lock(), started)
    }

    /// Waits until nothing runs for `key`, or the tick's time for it is spent.
    fn wait_for<'a>(
        &'a self,
        state: MutexGuard<'a, State<T>>,
        key: &str,
    ) -> MutexGuard<'a, State<T>> {
        let begun = Instant::now();
        let wait = self.wait.grace.min(*self.wait.lock());
        let still_running =
            |state: &mut State<T>| state.slots.get(key).is_some_and(|slot| slot.running);
        let (state, _) = self
            .shared
            .changed
            .wait_timeout_while(state, wait, still_running)
            .unwrap_or_else(PoisonError::into_inner);
        let mut left = self.wait.lock();
        *left = left.saturating_sub(begun.elapsed());
        drop(left);
        state
    }
}

/// Takes a finished answer that is still fresh; an old one is dropped.
fn take<T>(state: &mut State<T>, key: &str, fresh: Duration) -> Option<T> {
    let (at, answer) = state.slots.get_mut(key)?.answer.take()?;
    (at.elapsed() < fresh).then_some(answer)
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{
            atomic::{AtomicUsize, Ordering},
            mpsc,
        },
        thread,
    };

    use ix_trace_rs::trace;

    use super::*;

    #[test]
    #[trace("FR-075-AC-15")]
    fn many_silent_questions_cost_one_tick_a_bounded_wait_and_are_asked_once() {
        let wait = TickWait::default();
        let asks = OffTick::new(&wait, Duration::MAX);
        let started = Arc::new(AtomicUsize::new(0));
        let (release, silence) = mpsc::channel::<()>();
        let silence = Arc::new(Mutex::new(silence));
        wait.begin_tick();
        let begun = Instant::now();
        for _ in 0..2 {
            for lead in 0..20 {
                let (started, silence) = (Arc::clone(&started), Arc::clone(&silence));
                let answer = asks.ask(&format!("lead-{lead}"), Duration::ZERO, move || {
                    started.fetch_add(1, Ordering::SeqCst);
                    let _ = silence.lock().unwrap().recv();
                });
                assert_eq!(answer, None);
            }
        }
        assert!(
            begun.elapsed() < TICK_WAIT + Duration::from_millis(500),
            "{:?}",
            begun.elapsed()
        );
        drop(release);
        let deadline = Instant::now() + Duration::from_secs(5);
        while started.load(Ordering::SeqCst) < 20 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(started.load(Ordering::SeqCst), 20, "one question per lead");
    }

    #[test]
    #[trace("FR-075-AC-15")]
    fn an_answer_is_used_once_and_a_lost_question_is_asked_again() {
        let asks = OffTick::new(&TickWait::default(), Duration::MAX);
        assert_eq!(asks.ask("lead", Duration::ZERO, || 1), Some(1));
        assert_eq!(asks.ask("lead", Duration::ZERO, || 2), Some(2));
        assert_eq!(asks.ask("lead", Duration::from_secs(60), || 3), None);
        let lost = asks.ask("other", Duration::ZERO, || panic!("injected"));
        assert_eq!(lost, None);
        assert_eq!(asks.ask("other", Duration::ZERO, || 4), Some(4));
    }

    #[test]
    #[trace("FR-075-AC-15")]
    fn a_job_that_outlasts_the_wait_goes_on_and_is_not_started_twice() {
        let jobs = OffTick::new(&TickWait::default(), Duration::MAX);
        assert!(matches!(jobs.run("quick", || 1), Ran::Done(1)));
        let (release, held) = mpsc::channel::<()>();
        let slow = jobs.run("slow", move || {
            let _ = held.recv();
            2
        });
        assert!(matches!(slow, Ran::Unknown));
        assert!(jobs.running("slow"));
        assert!(matches!(jobs.run("slow", || 3), Ran::NotStarted));
        drop(release);
        let deadline = Instant::now() + Duration::from_secs(5);
        while jobs.running("slow") && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(5));
        }
        assert!(!jobs.running("slow"));
    }
}
