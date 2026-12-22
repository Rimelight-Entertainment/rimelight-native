//! S8 Toast interaction tests, driven by real key and pointer events through `Window::dispatch_event` and mock time, as in
//! `dialog.rs`. The Toast owns its countdown, hover pause and exit fade (Slint timers); the Toaster reports `dismiss(id)`
//! once the exit is done and `action(id)` when an action is chosen. The app keeps the queue (`ToastQueue`, string ids) and
//! the window's model in step after each report. One test function, because the testing backend is installed once per
//! process.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use i_slint_backend_testing::mock_elapsed_time;
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle as _, LogicalPosition, Model as _, ModelRc, SharedString, VecModel};

use rimelight_ui_kit::toast::{Dismiss, Record, Toast, ToastQueue, Tone};

pub use rimelight_ui_test_slint::toast::*;

const TICK_MS: u64 = 50;
/// Long enough for every exit fade (the Toast's exit timer runs for `motion-base`).
const FADE_MS: u64 = 1000;

struct Harness {
    ui: ToastForm,
    queue: Rc<RefCell<ToastQueue>>,
    model: Rc<VecModel<ToastItem>>,
}

impl Harness {
    /// Shows a toast, re-syncs the window and returns its id.
    fn show(&self, toast: Toast) -> String {
        let id = self.queue.borrow_mut().show(toast);
        self.sync();
        id
    }

    fn sync(&self) {
        sync(&self.queue, &self.model);
    }

    fn present(&self, id: &str) -> bool {
        self.queue.borrow().contains(id)
    }

    /// Advances mock time in 50 ms steps. Each step is one frame, so the window's timers run as they do in the app.
    fn advance(&self, ms: u64) {
        for _ in 0..(ms / TICK_MS) {
            mock_elapsed_time(Duration::from_millis(TICK_MS));
            // A frame: the window lays out and draws, which starts the timers of toasts that began leaving.
            let _ = self.ui.window().take_snapshot();
            slint::platform::update_timers_and_animations();
        }
    }
}

fn press_special(ui: &ToastForm, key: Key) {
    let text: SharedString = key.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}

fn move_pointer(ui: &ToastForm, at: LogicalPosition) {
    ui.window()
        .dispatch_event(WindowEvent::PointerMoved { position: at });
}

/// Copies the queue's visible toasts (newest first) into the window's model. The queue is not borrowed while the timers
/// run: an exit timer that fires calls back into the queue.
fn sync(queue: &RefCell<ToastQueue>, model: &VecModel<ToastItem>) {
    let rows: Vec<ToastItem> = queue.borrow().visible().into_iter().map(entry_of).collect();
    rimelight_ui_kit::toast::sync_model(model, &rows, |row| row.id.to_string());
    slint::platform::update_timers_and_animations();
}

fn palette_of(tone: Tone) -> UiPalette {
    match tone {
        Tone::Neutral => UiPalette::Neutral,
        Tone::Success => UiPalette::Success,
        Tone::Warning => UiPalette::Warning,
        Tone::Danger => UiPalette::Error,
        Tone::Info => UiPalette::Info,
    }
}

fn entry_of(record: &Record) -> ToastItem {
    ToastItem {
        id: SharedString::from(record.id.as_str()),
        color: palette_of(record.tone),
        title: SharedString::from(record.title.as_str()),
        description: SharedString::from(record.description.as_str()),
        icon: SharedString::from(record.icon.clone().unwrap_or_default()),
        action_label: SharedString::from(record.action_label.clone().unwrap_or_default()),
        aria_label: SharedString::from(record.close_label.as_str()),
        duration: record.duration_ms as i32,
        dismissible: true,
    }
}

pub fn toast_show_focus_actions_timers_and_keyboard() {
    crate::support::init();
    let ui = ToastForm::new().expect("create the form");
    style::install_ui(&ui, |_| {});
    style::install_ui_strings(&ui, false);
    ui.show().expect("show the form");

    let queue = Rc::new(RefCell::new(ToastQueue::new()));
    // The model is shared with the window; the wiring below re-syncs it after each report.
    let model: Rc<VecModel<ToastItem>> = Rc::new(VecModel::default());
    ui.set_toasts(ModelRc::from(model.clone()));
    {
        let (q, m) = (queue.clone(), model.clone());
        ui.on_action_clicked(move |id| {
            // The action runs after the queue is released: a callback that reaches the queue would borrow it twice.
            let callback = q.borrow_mut().take_action(id.as_str());
            if let Some(mut run) = callback {
                run();
            }
            sync(&q, &m);
        });
    }
    {
        // The exit fade is done: the toast leaves the queue and the window.
        let (q, m) = (queue.clone(), model.clone());
        ui.on_exit_done(move |id| {
            q.borrow_mut().remove(id.as_str());
            sync(&q, &m);
        });
    }
    let h = Harness { ui, queue, model };

    // 1. Showing a toast does not change the focused element.
    for _ in 0..3 {
        if h.ui.get_behind_focused() {
            break;
        }
        press_special(&h.ui, Key::Tab);
    }
    assert!(h.ui.get_behind_focused(), "Tab gives the page button focus");
    let mut undo = Toast::new(Tone::Success, "Saved", "Dismiss saved");
    undo.description = "Your changes are in.".into();
    let counter = Rc::new(RefCell::new(0));
    let c = counter.clone();
    undo.action = Some(("Undo".into(), Box::new(move || *c.borrow_mut() += 1)));
    let saved = h.show(undo);
    assert!(
        h.ui.get_behind_focused(),
        "showing a toast keeps the focus on the page"
    );
    assert_eq!(
        h.model.row_data(0).unwrap().action_label.as_str(),
        "Undo",
        "the action is drawn"
    );

    // 2. F6 moves focus into the newest toast's action; Enter runs it once, and the toast leaves after its fade.
    press_special(&h.ui, Key::F6);
    assert!(!h.ui.get_behind_focused(), "F6 moves focus out of the page");
    press_special(&h.ui, Key::Return);
    assert_eq!(*counter.borrow(), 1, "the action runs once");
    h.advance(FADE_MS);
    assert!(
        !h.present(&saved),
        "the toast is removed after its exit fade"
    );
    assert_eq!(h.model.row_count(), 0, "the toast leaves the window");

    // 3. Auto-dismiss: neutral at 5 s, warning at 8 s (not 5 s), danger never. The pointer is moved off the stack first:
    // a pointer over a toast pauses its countdown.
    move_pointer(&h.ui, LogicalPosition::new(-5.0, -5.0));
    let neutral = h.show(Toast::new(Tone::Neutral, "Neutral", "Close neutral"));
    h.advance(4900);
    assert!(
        h.present(&neutral),
        "a neutral toast is still shown at 4.9 s"
    );
    h.advance(100 + FADE_MS);
    assert!(!h.present(&neutral), "a neutral toast leaves at 5 s");

    let warning = h.show(Toast::new(Tone::Warning, "Careful", "Close warning"));
    h.advance(5000);
    assert!(h.present(&warning), "a warning toast is still shown at 5 s");
    h.advance(2900);
    assert!(
        h.present(&warning),
        "a warning toast is still shown at 7.9 s"
    );
    h.advance(100 + FADE_MS);
    assert!(!h.present(&warning), "a warning toast leaves at 8 s");

    let danger = h.show(Toast::new(Tone::Danger, "Failed", "Close danger"));
    h.advance(60_000);
    assert!(h.present(&danger), "a danger toast stays after 60 s");
    h.queue.borrow_mut().remove(&danger);
    h.sync();
    assert!(!h.present(&danger));

    // 4. Hover pauses the countdown: the pointer over the toast stops it, leaving resumes it from the time left.
    let hovered = h.show(Toast::new(Tone::Neutral, "Hover me", "Close hover"));
    h.advance(3000);
    // The newest toast is the only one, at the stack's top left: a point inside its padding is over its body.
    let (x, y) = (h.ui.get_stack_x(), h.ui.get_stack_y());
    move_pointer(&h.ui, LogicalPosition::new(x + 4.0, y + 4.0));
    h.advance(10_000);
    assert!(h.present(&hovered), "a hovered toast does not leave");
    move_pointer(&h.ui, LogicalPosition::new(-5.0, -5.0));
    h.advance(1500);
    assert!(
        h.present(&hovered),
        "the countdown resumes from where it stopped"
    );
    h.advance(400);
    assert!(h.present(&hovered), "still 100 ms to go");
    h.advance(100 + FADE_MS);
    assert!(
        !h.present(&hovered),
        "the toast leaves after its remaining time"
    );

    // 5. The app clears the stack.
    h.show(Toast::new(Tone::Neutral, "One", "Close one"));
    h.show(Toast::new(Tone::Info, "Two", "Close two"));
    h.queue.borrow_mut().clear();
    h.sync();
    assert_eq!(h.model.row_count(), 0, "clear removes every toast");

    // 6. Dismiss::Never keeps an action toast until it is chosen. F6 and Enter run its action once.
    let fired = Rc::new(RefCell::new(0));
    let f = fired.clone();
    let mut keyed = Toast::new(Tone::Danger, "Upload failed", "Dismiss upload");
    keyed.dismiss = Dismiss::Never;
    keyed.action = Some(("Retry".into(), Box::new(move || *f.borrow_mut() += 1)));
    let keyed_id = h.show(keyed);
    // A frame draws the new toast, so it is there to take the focus.
    h.advance(TICK_MS);
    // The focused toasts are gone, so Tab back to the page first.
    for _ in 0..3 {
        if h.ui.get_behind_focused() {
            break;
        }
        press_special(&h.ui, Key::Tab);
    }
    assert!(h.ui.get_behind_focused(), "the page has the focus again");
    press_special(&h.ui, Key::F6);
    assert!(!h.ui.get_behind_focused(), "F6 moves focus out of the page");
    press_special(&h.ui, Key::Return);
    assert_eq!(
        *fired.borrow(),
        1,
        "Enter on the focused action runs it once"
    );
    h.advance(FADE_MS);
    assert!(!h.present(&keyed_id));

    // 7. Shift+Tab from the action reaches the close control of the same toast; Enter there closes it, and the action does
    // not run.
    let kept = Rc::new(RefCell::new(0));
    let k = kept.clone();
    let mut second_toast = Toast::new(Tone::Warning, "Second", "Dismiss second");
    second_toast.action = Some(("Keep".into(), Box::new(move || *k.borrow_mut() += 1)));
    let second = h.show(second_toast);
    press_special(&h.ui, Key::F6);
    press_special(&h.ui, Key::Backtab);
    press_special(&h.ui, Key::Return);
    assert_eq!(
        *kept.borrow(),
        0,
        "the close control does not run the action"
    );
    h.advance(FADE_MS);
    assert!(!h.present(&second), "Tab then Enter closes the toast");
}
