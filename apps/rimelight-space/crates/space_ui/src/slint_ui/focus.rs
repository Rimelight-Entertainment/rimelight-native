//! Glue between the Focus timer controller (`rimelight_personal_feature_focus`) and `FocusState`.

use std::time::{Duration, Instant};

use rimelight_personal_feature_focus::{FocusController, FocusView, Mode};
use slint::{ComponentHandle as _, Timer, TimerMode};

use space_ui_slint::{AppWindow, FocusMode, FocusState};

const TICK: Duration = Duration::from_millis(200);

/// The Focus card: one controller, its countdown timer, and the FocusState global.
pub struct Focus {
    _controller: FocusController,
    _timer: Timer,
}

impl Focus {
    /// Connects `ui` to a new controller, starts the countdown and shows the starting view.
    pub fn new(ui: &AppWindow) -> Self {
        let weak = ui.as_weak();
        let controller = FocusController::new(move |view: FocusView| {
            let _ = weak.upgrade_in_event_loop(move |ui| show_view(&ui, &view));
        });
        wire(ui, &controller);
        show_view(ui, &controller.view());

        let timer = Timer::default();
        let clock = controller.clone();
        let mut last = Instant::now();
        timer.start(TimerMode::Repeated, TICK, move || {
            let now = Instant::now();
            clock.tick(now.duration_since(last));
            last = now;
        });
        Self {
            _controller: controller,
            _timer: timer,
        }
    }
}

fn show_view(ui: &AppWindow, view: &FocusView) {
    let state = ui.global::<FocusState>();
    state.set_mode(focus_mode(view.mode));
    state.set_time_text(view.time_text.as_str().into());
    state.set_running(view.running);
    state.set_sessions(i32::try_from(view.sessions).unwrap_or(i32::MAX));
    state.set_bpm(i32::try_from(view.metronome.bpm).unwrap_or(i32::MAX));
    state.set_metronome_running(view.metronome.running);
    state.set_beat(i32::try_from(view.metronome.beat).unwrap_or(0));
    match &view.stretch {
        Some(stretch) => {
            state.set_stretch_visible(true);
            state.set_stretch_category(stretch.category.as_str().into());
            state.set_stretch_name(stretch.name.as_str().into());
            state.set_stretch_index(i32::try_from(stretch.index).unwrap_or(0));
            state.set_stretch_total(i32::try_from(stretch.total).unwrap_or(0));
            state.set_stretch_seconds_left(i32::try_from(stretch.seconds_left).unwrap_or(0));
            state.set_stretch_progress(stretch.percent_left());
            state.set_stretch_paused(stretch.paused);
        }
        None => state.set_stretch_visible(false),
    }
}

fn wire(ui: &AppWindow, controller: &FocusController) {
    let state = ui.global::<FocusState>();

    let c = controller.clone();
    state.on_mode_requested(move |mode| c.select_mode(mode_of(mode)));

    let c = controller.clone();
    state.on_toggle_requested(move || c.toggle());

    let c = controller.clone();
    state.on_reset_requested(move || c.reset());

    let c = controller.clone();
    state.on_bpm_changed(move |bpm| c.set_bpm(bpm.max(0) as u32));

    let c = controller.clone();
    state.on_metronome_toggle_requested(move || c.toggle_metronome());

    let c = controller.clone();
    state.on_stretch_pause_requested(move || c.pause_stretches());

    let c = controller.clone();
    state.on_stretch_resume_requested(move || c.resume_stretches());

    let c = controller.clone();
    state.on_stretch_stop_requested(move || c.stop_stretches());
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
