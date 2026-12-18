//! Glue between the Pomodoro timer (rimelight_shell) and `FocusState`.

use std::time::{Duration, Instant};

use rimelight_shell::pomodoro::{Mode, Pomodoro, PomodoroView};
use rimelight_sound::{Tone, play};
use slint::{ComponentHandle as _, Timer, TimerMode};

use space_ui_slint::{AppWindow, FocusMode, FocusState};

const TICK: Duration = Duration::from_millis(200);

/// The cue played when a Pomodoro phase ends (880 Hz for half a second).
const CUE: Tone = Tone {
    hz: 880.0,
    ms: 500,
    volume: 0.3,
};

/// The Focus overlay: one timer, its countdown, and the FocusState global.
pub struct Focus {
    _pomodoro: Pomodoro,
    _timer: Timer,
}

impl Focus {
    /// Connects `ui` to a new timer, starts the countdown and shows the starting view.
    pub fn new(ui: &AppWindow) -> Self {
        let weak = ui.as_weak();
        let pomodoro = Pomodoro::new(move |view: PomodoroView| {
            let _ = weak.upgrade_in_event_loop(move |ui| show_view(&ui, &view));
        });
        wire(ui, &pomodoro);
        show_view(ui, &pomodoro.view());

        let timer = Timer::default();
        let clock = pomodoro.clone();
        let mut last = Instant::now();
        timer.start(TimerMode::Repeated, TICK, move || {
            let now = Instant::now();
            if clock.tick(now.duration_since(last)) {
                play(CUE);
            }
            last = now;
        });
        Self {
            _pomodoro: pomodoro,
            _timer: timer,
        }
    }
}

fn show_view(ui: &AppWindow, view: &PomodoroView) {
    let state = ui.global::<FocusState>();
    state.set_mode(focus_mode(view.mode));
    state.set_time_text(view.time_text.as_str().into());
    state.set_running(view.running);
    state.set_sessions(i32::try_from(view.sessions).unwrap_or(i32::MAX));
}

fn wire(ui: &AppWindow, pomodoro: &Pomodoro) {
    let state = ui.global::<FocusState>();

    let p = pomodoro.clone();
    state.on_mode_requested(move |mode| p.select_mode(mode_of(mode)));
    let p = pomodoro.clone();
    state.on_toggle_requested(move || p.toggle());
    let p = pomodoro.clone();
    state.on_reset_requested(move || p.reset());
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
