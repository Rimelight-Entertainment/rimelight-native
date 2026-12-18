//! The stretch routine widget: timed steps one after another, with pause, resume and stop. Personal only.
//!
//! Plain Rust with no Slint and no sound. Time comes in through [`StretchRoutine::tick`]; when a step ends and the next
//! one starts, `tick` returns `true` so the glue can play the cue. `notify` receives the view after every change, possibly
//! on the thread that made it, and must hand it to the UI thread itself.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

const SECOND: Duration = Duration::from_secs(1);

/// One step of the routine: its category, its name and how long it lasts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stretch {
    pub category: String,
    pub name: String,
    pub seconds: u32,
}

/// The widget: the current step and its countdown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StretchView {
    pub category: String,
    pub name: String,
    /// Zero-based index of the current step.
    pub index: usize,
    pub total: usize,
    pub seconds_left: u32,
    pub seconds_total: u32,
    pub paused: bool,
}

impl StretchView {
    /// The step's time left as a percentage of its length, for the bar (100 at the start, 0 at the end).
    pub fn percent_left(&self) -> f32 {
        if self.seconds_total == 0 {
            return 0.0;
        }
        self.seconds_left as f32 / self.seconds_total as f32 * 100.0
    }
}

struct State {
    steps: Vec<Stretch>,
    index: usize,
    left: u32,
    paused: bool,
    /// Sub-second time carried between ticks.
    carry: Duration,
}

impl State {
    fn view(&self) -> Option<StretchView> {
        let step = self.steps.get(self.index)?;
        Some(StretchView {
            category: step.category.clone(),
            name: step.name.clone(),
            index: self.index,
            total: self.steps.len(),
            seconds_left: self.left,
            seconds_total: step.seconds,
            paused: self.paused,
        })
    }

    /// One second of the countdown. At one second left the next step starts; after the last step the routine ends.
    /// Returns `true` when the next step started.
    fn step(&mut self) -> bool {
        if self.left > 1 {
            self.left -= 1;
            return false;
        }
        if self.index + 1 < self.steps.len() {
            self.index += 1;
            self.left = self.steps[self.index].seconds;
            true
        } else {
            self.clear();
            false
        }
    }

    fn clear(&mut self) {
        self.steps.clear();
        self.index = 0;
        self.left = 0;
        self.paused = false;
        self.carry = Duration::ZERO;
    }
}

type Notify = Arc<dyn Fn(Option<StretchView>) + Send + Sync>;

struct Shared {
    state: Mutex<State>,
    notify: Notify,
}

/// The stretch routine's state and actions. Cheap to clone; clones share one state.
#[derive(Clone)]
pub struct StretchRoutine {
    shared: Arc<Shared>,
}

impl StretchRoutine {
    /// An idle routine: no steps.
    pub fn new(notify: impl Fn(Option<StretchView>) + Send + Sync + 'static) -> Self {
        Self {
            shared: Arc::new(Shared {
                state: Mutex::new(State {
                    steps: Vec::new(),
                    index: 0,
                    left: 0,
                    paused: false,
                    carry: Duration::ZERO,
                }),
                notify: Arc::new(notify),
            }),
        }
    }

    /// The view as it is now, or `None` when no routine runs.
    pub fn view(&self) -> Option<StretchView> {
        self.lock().view()
    }

    /// Starts a routine at its first step, not paused. An empty list ends any routine.
    pub fn start(&self, steps: Vec<Stretch>) {
        self.change(|state| {
            // An empty routine over no routine is no change: nothing to clear and nothing to start.
            if steps.is_empty() && state.steps.is_empty() {
                return false;
            }
            state.clear();
            if let Some(seconds) = steps.first().map(|step| step.seconds) {
                state.left = seconds;
                state.steps = steps;
            }
            true
        });
    }

    /// Pauses the countdown. Nothing happens without a routine or when it is already paused.
    pub fn pause(&self) {
        self.change(|state| {
            if state.steps.is_empty() || state.paused {
                return false;
            }
            state.paused = true;
            true
        });
    }

    /// Resumes a paused countdown.
    pub fn resume(&self) {
        self.change(|state| {
            if state.steps.is_empty() || !state.paused {
                return false;
            }
            state.paused = false;
            true
        });
    }

    /// Ends the routine (the widget's close and Stop buttons).
    pub fn stop(&self) {
        self.change(|state| {
            if state.steps.is_empty() {
                return false;
            }
            state.clear();
            true
        });
    }

    /// Advances the countdown by `elapsed`. Returns `true` when a step changed during this call, so the glue can play
    /// its cue. Notifies only when the display changed.
    pub fn tick(&self, elapsed: Duration) -> bool {
        let (view, cued) = {
            let mut state = self.lock();
            if state.steps.is_empty() || state.paused {
                return false;
            }
            state.carry += elapsed;
            let mut changed = false;
            let mut cued = false;
            while state.carry >= SECOND && !state.steps.is_empty() {
                state.carry -= SECOND;
                cued |= state.step();
                changed = true;
            }
            if !changed {
                return false;
            }
            (state.view(), cued)
        };
        (self.shared.notify)(view);
        cued
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // A panic while holding the lock leaves plain data behind, which is still valid to read.
        self.shared
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Applies `change` under the lock. When it reports a change, the new view goes to `notify` after the lock is released.
    fn change(&self, change: impl FnOnce(&mut State) -> bool) {
        let view = {
            let mut state = self.lock();
            if !change(&mut state) {
                return;
            }
            state.view()
        };
        (self.shared.notify)(view);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn step(name: &str, seconds: u32) -> Stretch {
        Stretch {
            category: "Legs".into(),
            name: name.into(),
            seconds,
        }
    }

    fn routine() -> StretchRoutine {
        StretchRoutine::new(|_| {})
    }

    #[test]
    fn counts_each_step_and_ends_after_the_last() {
        let r = routine();
        r.start(vec![step("Hamstring", 2), step("Quad", 2)]);
        let view = r.view().expect("a routine is running");
        assert_eq!((view.index, view.total, view.seconds_left), (0, 2, 2));
        assert_eq!(view.name, "Hamstring");
        assert!(!view.paused);

        assert!(!r.tick(Duration::from_secs(1)));
        assert_eq!(r.view().unwrap().seconds_left, 1);
        // One second left: the next step starts, and tick reports the cue.
        assert!(r.tick(Duration::from_secs(1)));
        let view = r.view().unwrap();
        assert_eq!((view.index, view.name.as_str()), (1, "Quad"));
        assert_eq!(view.seconds_left, 2);

        r.tick(Duration::from_secs(2));
        assert!(r.view().is_none(), "the routine ends after its last step");
    }

    #[test]
    fn pause_resume_and_stop() {
        let r = routine();
        r.start(vec![step("Calf", 30)]);
        r.pause();
        r.tick(Duration::from_secs(10));
        let view = r.view().unwrap();
        assert!(view.paused);
        assert_eq!(view.seconds_left, 30, "a paused routine does not count");
        r.resume();
        r.tick(Duration::from_secs(10));
        assert_eq!(r.view().unwrap().seconds_left, 20);
        r.stop();
        assert!(r.view().is_none());
    }

    #[test]
    fn an_empty_routine_and_stop_without_a_routine_change_nothing() {
        let seen = Arc::new(Mutex::new(0_u32));
        let sink = seen.clone();
        let r = StretchRoutine::new(move |_| *sink.lock().unwrap() += 1);
        r.start(Vec::new());
        r.stop();
        r.pause();
        r.resume();
        assert_eq!(*seen.lock().unwrap(), 0);
    }

    #[test]
    fn percent_left_runs_from_full_to_empty() {
        let view = StretchView {
            category: String::new(),
            name: String::new(),
            index: 0,
            total: 1,
            seconds_left: 15,
            seconds_total: 30,
            paused: false,
        };
        assert!((view.percent_left() - 50.0).abs() < f32::EPSILON);
    }
}
