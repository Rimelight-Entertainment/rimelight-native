//! The Pomodoro timer: work and break phases, the sessions count and the countdown.
//!
//! Plain Rust with no Slint and no sound. Time comes in through [`Pomodoro::tick`]; when a phase completes, `tick`
//! returns `true` so the app can play its own cue. The `notify` callback receives the view after every change of
//! state, possibly on the thread that made the change; it must hand the view to the UI thread itself.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

const SECOND: Duration = Duration::from_secs(1);

/// One of the three presets. A finished work phase moves to a break; a finished break moves back to work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Work,
    ShortBreak,
    LongBreak,
}

impl Mode {
    /// The length of a full phase, in seconds.
    pub fn seconds(self) -> u32 {
        match self {
            Mode::Work => 25 * 60,
            Mode::ShortBreak => 5 * 60,
            Mode::LongBreak => 15 * 60,
        }
    }
}

/// Everything the timer card shows at one moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PomodoroView {
    pub mode: Mode,
    pub time_left: u32,
    /// `MM:SS`, the big number on the card.
    pub time_text: String,
    pub running: bool,
    /// Work sessions completed since the app started.
    pub sessions: u32,
}

struct State {
    mode: Mode,
    time_left: u32,
    running: bool,
    sessions: u32,
    /// Sub-second time carried between ticks, so a tick shorter than a second still counts.
    carry: Duration,
}

impl State {
    fn view(&self) -> PomodoroView {
        PomodoroView {
            mode: self.mode,
            time_left: self.time_left,
            time_text: format_time(self.time_left),
            running: self.running,
            sessions: self.sessions,
        }
    }

    /// One second of the countdown. At one second left the phase completes instead of reaching zero: the timer stops,
    /// a finished work phase counts a session and moves to a break (a long one every fourth session), and a finished
    /// break moves back to work. Returns `true` when the phase completed.
    fn step(&mut self) -> bool {
        if self.time_left > 1 {
            self.time_left -= 1;
            return false;
        }
        self.running = false;
        self.carry = Duration::ZERO;
        if self.mode == Mode::Work {
            self.sessions += 1;
            self.mode = if self.sessions.is_multiple_of(4) {
                Mode::LongBreak
            } else {
                Mode::ShortBreak
            };
        } else {
            self.mode = Mode::Work;
        }
        self.time_left = self.mode.seconds();
        true
    }
}

type Notify = Arc<dyn Fn(PomodoroView) + Send + Sync>;

struct Shared {
    state: Mutex<State>,
    notify: Notify,
}

/// The Pomodoro timer's state and actions. Cheap to clone; clones share one state.
#[derive(Clone)]
pub struct Pomodoro {
    shared: Arc<Shared>,
}

impl Pomodoro {
    /// A stopped timer on the Work preset.
    pub fn new(notify: impl Fn(PomodoroView) + Send + Sync + 'static) -> Self {
        Self {
            shared: Arc::new(Shared {
                state: Mutex::new(State {
                    mode: Mode::Work,
                    time_left: Mode::Work.seconds(),
                    running: false,
                    sessions: 0,
                    carry: Duration::ZERO,
                }),
                notify: Arc::new(notify),
            }),
        }
    }

    /// The view as it is now.
    pub fn view(&self) -> PomodoroView {
        self.lock().view()
    }

    /// Switches to `mode` at its full length and stops the timer (the card's Work, Short and Long buttons).
    pub fn select_mode(&self, mode: Mode) {
        self.change(|state| {
            state.running = false;
            state.carry = Duration::ZERO;
            state.mode = mode;
            state.time_left = mode.seconds();
            true
        });
    }

    /// Starts the timer, or pauses it when it runs.
    pub fn toggle(&self) {
        self.change(|state| {
            state.running = !state.running;
            state.carry = Duration::ZERO;
            true
        });
    }

    /// Stops the timer and puts the current mode back to its full length.
    pub fn reset(&self) {
        self.change(|state| {
            state.running = false;
            state.carry = Duration::ZERO;
            state.time_left = state.mode.seconds();
            true
        });
    }

    /// Advances the countdown by `elapsed`. Returns `true` when a phase completed during this call, so the app can play
    /// its cue. Notifies only when the display changed.
    pub fn tick(&self, elapsed: Duration) -> bool {
        let (view, finished) = {
            let mut state = self.lock();
            if !state.running {
                return false;
            }
            state.carry += elapsed;
            let mut changed = false;
            let mut finished = false;
            while state.carry >= SECOND && state.running {
                state.carry -= SECOND;
                finished |= state.step();
                changed = true;
            }
            if !changed {
                return false;
            }
            (state.view(), finished)
        };
        (self.shared.notify)(view);
        finished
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

/// `MM:SS`.
fn format_time(total: u32) -> String {
    format!("{:02}:{:02}", total / 60, total % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pomodoro() -> (Pomodoro, Arc<Mutex<Vec<PomodoroView>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = seen.clone();
        let timer = Pomodoro::new(move |view| sink.lock().unwrap().push(view));
        (timer, seen)
    }

    #[test]
    fn a_finished_work_phase_counts_a_session_and_moves_to_a_break() {
        let (timer, _) = pomodoro();
        timer.select_mode(Mode::Work);
        timer.toggle();
        // One second short of the phase: no completion yet.
        assert!(!timer.tick(Duration::from_secs(Mode::Work.seconds() as u64 - 1)));
        // The last second completes the phase.
        assert!(timer.tick(Duration::from_secs(1)));
        let view = timer.view();
        assert_eq!(view.mode, Mode::ShortBreak);
        assert_eq!(view.sessions, 1);
        assert!(!view.running);
    }

    #[test]
    fn a_stopped_timer_ignores_time() {
        let (timer, seen) = pomodoro();
        assert!(!timer.tick(Duration::from_secs(60)));
        assert!(seen.lock().unwrap().is_empty());
        assert_eq!(timer.view().time_text, "25:00");
    }

    #[test]
    fn every_fourth_session_is_a_long_break() {
        let (timer, _) = pomodoro();
        for _ in 0..4 {
            timer.select_mode(Mode::Work);
            timer.toggle();
            timer.tick(Duration::from_secs(Mode::Work.seconds() as u64));
        }
        assert_eq!(timer.view().mode, Mode::LongBreak);
        assert_eq!(timer.view().sessions, 4);
    }
}
