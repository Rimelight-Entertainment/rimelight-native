//! The metronome widget: a tempo, a click and the beat the four dots highlight. Personal only.
//!
//! Plain Rust. The clicks play through `rimelight_sound`. `notify` receives the view after every change, possibly on the
//! thread that made it, and must hand it to the UI thread itself.

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use rimelight_sound::{Metronome as Clicks, beat_period};

/// The tempo range of the widget's slider, in beats per minute.
pub const BPM_MIN: u32 = 40;
pub const BPM_MAX: u32 = 240;
/// The tempo a fresh metronome starts at.
pub const BPM_DEFAULT: u32 = 120;
/// Beats in the bar: the widget's four dots. Beat 0 is accented.
pub const BEATS: u32 = 4;

/// What the widget shows: whether it clicks, the tempo, and the beat the dots highlight (0 to 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MetronomeView {
    pub running: bool,
    pub bpm: u32,
    pub beat: u32,
}

struct State {
    bpm: u32,
    /// The running click, if any. Dropping it stops the clicks.
    clicks: Option<Clicks>,
    beat: u32,
    beat_carry: Duration,
}

impl State {
    fn view(&self) -> MetronomeView {
        MetronomeView {
            running: self.clicks.is_some(),
            bpm: self.bpm,
            beat: self.beat,
        }
    }
}

type Notify = Arc<dyn Fn(MetronomeView) + Send + Sync>;

struct Shared {
    state: Mutex<State>,
    notify: Notify,
}

/// The metronome's state and actions. Cheap to clone; clones share one state.
#[derive(Clone)]
pub struct Metronome {
    shared: Arc<Shared>,
}

impl Metronome {
    /// A stopped metronome at the default tempo.
    pub fn new(notify: impl Fn(MetronomeView) + Send + Sync + 'static) -> Self {
        Self {
            shared: Arc::new(Shared {
                state: Mutex::new(State {
                    bpm: BPM_DEFAULT,
                    clicks: None,
                    beat: 0,
                    beat_carry: Duration::ZERO,
                }),
                notify: Arc::new(notify),
            }),
        }
    }

    /// The view as it is now.
    pub fn view(&self) -> MetronomeView {
        self.lock().view()
    }

    /// Sets the tempo, clamped to the widget's range. A running click keeps the tempo it started with.
    pub fn set_bpm(&self, bpm: u32) {
        self.change(|state| {
            let bpm = bpm.clamp(BPM_MIN, BPM_MAX);
            if state.bpm == bpm {
                return false;
            }
            state.bpm = bpm;
            true
        });
    }

    /// Starts the click at the current tempo, or stops it when it runs.
    pub fn toggle(&self) {
        self.change(|state| {
            state.beat = 0;
            state.beat_carry = Duration::ZERO;
            if state.clicks.is_some() {
                state.clicks = None;
            } else {
                state.clicks = Some(Clicks::start(state.bpm, BEATS));
            }
            true
        });
    }

    /// Advances the beat by `elapsed`. Stopped does nothing. Notifies only when the beat changed.
    pub fn tick(&self, elapsed: Duration) {
        let view = {
            let mut state = self.lock();
            if state.clicks.is_none() {
                return;
            }
            state.beat_carry += elapsed;
            let period = beat_period(state.bpm);
            let mut changed = false;
            while state.beat_carry >= period {
                state.beat_carry -= period;
                state.beat = (state.beat + 1) % BEATS;
                changed = true;
            }
            if !changed {
                return;
            }
            state.view()
        };
        (self.shared.notify)(view);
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
