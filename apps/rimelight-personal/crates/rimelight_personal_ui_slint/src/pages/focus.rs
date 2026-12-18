//! Glue between the Focus overlay and its three controllers: the Pomodoro timer (rimelight_shell), the metronome and the
//! stretch routine (widgets/). One timer advances all three; each controller posts its own update to the event loop, and
//! the update fills only its part of the FocusState global.

use std::time::{Duration, Instant};

use rimelight_shell::pomodoro::{Mode, Pomodoro, PomodoroView};
use rimelight_sound::{Tone, play};
use slint::{ComponentHandle as _, Timer, TimerMode};

use crate::generated::{AppWindow, FocusMode, FocusState};
use crate::widgets::metronome::{Metronome, MetronomeView};
use crate::widgets::stretch::{StretchRoutine, StretchView};

/// How often the timer wakes to advance the clocks. The elapsed time is measured from the clock, so this only sets how
/// often the overlay redraws.
const TICK: Duration = Duration::from_millis(200);

/// The cue played when a Pomodoro phase or a stretch step ends (880 Hz for half a second).
const CUE: Tone = Tone {
    hz: 880.0,
    ms: 500,
    volume: 0.3,
};

/// One part of the overlay's state, posted from a controller to the UI thread.
enum Update {
    Pomodoro(PomodoroView),
    Metronome(MetronomeView),
    Stretch(Option<StretchView>),
}

/// The overlay's controllers, their countdown timer, and the FocusState global they fill.
pub struct Focus {
    pomodoro: Pomodoro,
    stretch: StretchRoutine,
    /// Dropping the timer stops the clocks. It runs while the window is open, whether or not the overlay is shown.
    _timer: Timer,
}

impl Focus {
    /// Connects `ui` to new controllers, starts the clocks and shows the starting state.
    pub fn new(ui: &AppWindow) -> Self {
        let pomodoro = Pomodoro::new(post(ui, Update::Pomodoro));
        let metronome = Metronome::new(post(ui, Update::Metronome));
        let stretch = StretchRoutine::new(post(ui, Update::Stretch));
        wire(ui, &pomodoro, &metronome, &stretch);
        show(ui, &Update::Pomodoro(pomodoro.view()));
        show(ui, &Update::Metronome(metronome.view()));
        show(ui, &Update::Stretch(stretch.view()));

        let timer = Timer::default();
        let (p, m, s) = (pomodoro.clone(), metronome.clone(), stretch.clone());
        let mut last = Instant::now();
        timer.start(TimerMode::Repeated, TICK, move || {
            let now = Instant::now();
            let elapsed = now.duration_since(last);
            last = now;
            if p.tick(elapsed) {
                play(CUE);
            }
            m.tick(elapsed);
            if s.tick(elapsed) {
                play(CUE);
            }
        });
        Self {
            pomodoro,
            stretch,
            _timer: timer,
        }
    }

    /// The stretch routine, for the health page's hook: a routine's steps start here.
    pub fn stretch(&self) -> &StretchRoutine {
        &self.stretch
    }

    /// The Pomodoro timer, for tests.
    pub fn pomodoro(&self) -> &Pomodoro {
        &self.pomodoro
    }
}

/// A callback for one controller: it posts `make(view)` to the UI thread. It runs on whichever thread changed the state.
fn post<V: Send + 'static>(
    ui: &AppWindow,
    make: impl Fn(V) -> Update + Send + Sync + 'static,
) -> impl Fn(V) + Send + Sync + 'static {
    let weak = ui.as_weak();
    move |view: V| {
        let update = make(view);
        let _ = weak.upgrade_in_event_loop(move |ui| show(&ui, &update));
    }
}

/// Fills the part of FocusState that `update` names.
fn show(ui: &AppWindow, update: &Update) {
    let state = ui.global::<FocusState>();
    match update {
        Update::Pomodoro(view) => {
            state.set_mode(focus_mode(view.mode));
            state.set_time_text(view.time_text.as_str().into());
            state.set_running(view.running);
            state.set_sessions(i32::try_from(view.sessions).unwrap_or(i32::MAX));
        }
        Update::Metronome(view) => {
            state.set_bpm(i32::try_from(view.bpm).unwrap_or(i32::MAX));
            state.set_metronome_running(view.running);
            state.set_beat(i32::try_from(view.beat).unwrap_or(0));
        }
        Update::Stretch(None) => state.set_stretch_visible(false),
        Update::Stretch(Some(stretch)) => {
            state.set_stretch_visible(true);
            state.set_stretch_category(stretch.category.as_str().into());
            state.set_stretch_name(stretch.name.as_str().into());
            state.set_stretch_index(i32::try_from(stretch.index).unwrap_or(0));
            state.set_stretch_total(i32::try_from(stretch.total).unwrap_or(0));
            state.set_stretch_seconds_left(i32::try_from(stretch.seconds_left).unwrap_or(0));
            state.set_stretch_progress(stretch.percent_left());
            state.set_stretch_paused(stretch.paused);
        }
    }
}

/// Connects the FocusState callbacks to the controllers.
fn wire(ui: &AppWindow, pomodoro: &Pomodoro, metronome: &Metronome, stretch: &StretchRoutine) {
    let state = ui.global::<FocusState>();

    let p = pomodoro.clone();
    state.on_mode_requested(move |mode| p.select_mode(mode_of(mode)));
    let p = pomodoro.clone();
    state.on_toggle_requested(move || p.toggle());
    let p = pomodoro.clone();
    state.on_reset_requested(move || p.reset());

    let m = metronome.clone();
    state.on_bpm_changed(move |bpm| m.set_bpm(bpm.max(0) as u32));
    let m = metronome.clone();
    state.on_metronome_toggle_requested(move || m.toggle());

    let s = stretch.clone();
    state.on_stretch_pause_requested(move || s.pause());
    let s = stretch.clone();
    state.on_stretch_resume_requested(move || s.resume());
    let s = stretch.clone();
    state.on_stretch_stop_requested(move || s.stop());
}

fn focus_mode(mode: Mode) -> FocusMode {
    match mode {
        Mode::Work => FocusMode::Work,
        Mode::ShortBreak => FocusMode::Short,
        Mode::LongBreak => FocusMode::Long,
    }
}

fn mode_of(mode: FocusMode) -> Mode {
    match mode {
        FocusMode::Work => Mode::Work,
        FocusMode::Short => Mode::ShortBreak,
        FocusMode::Long => Mode::LongBreak,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// The Pomodoro preset switch reaches the FocusState, and an idle routine hides the stretch card.
    /// Run by `pages::tests::page_scenarios`, on the thread that installed the testing backend.
    pub(crate) fn scenario() {
        let ui = AppWindow::new().expect("create the shell");
        let focus = Focus::new(&ui);
        focus.pomodoro().select_mode(Mode::ShortBreak);
        show(&ui, &Update::Pomodoro(focus.pomodoro().view()));
        assert_eq!(ui.global::<FocusState>().get_mode(), FocusMode::Short);
        assert_eq!(ui.global::<FocusState>().get_time_text().as_str(), "05:00");
        assert!(!ui.global::<FocusState>().get_stretch_visible());
    }
}
