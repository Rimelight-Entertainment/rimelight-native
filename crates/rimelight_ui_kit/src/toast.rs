//! Plain Rust: the queue holds no Slint types. `sync_model` is generic over the app's row type.
//! The queue tests are unit tests of this crate.
//!
//! The queue holds every toast that has not been removed yet, in arrival order. The stack shows the newest [`VISIBLE`] of
//! them, newest on top; the older ones wait in the queue and move onto the stack when a newer toast is removed.
//!
//! Timing lives in the markup. The Toaster (`ToastItem.duration`, in milliseconds) owns each toast's countdown, its hover
//! and focus pause and its exit animation. This queue only supplies the duration a toast starts with ([`Dismiss`]). When
//! the markup reports that a toast is done (its countdown ended, or its close control was used), the host calls
//! [`ToastQueue::remove`]. A toast's action runs through [`ToastQueue::action`]; the toast then fades out and is
//! removed when the markup reports it.

use std::cell::RefCell;

/// The most toasts the stack shows at once. Older toasts wait in the queue.
pub const VISIBLE: usize = 5;

thread_local! {
    /// Toasts announced by pages, waiting for the app shell's timer to move them into the queue.
    static ANNOUNCED: RefCell<Vec<Toast>> = const { RefCell::new(Vec::new()) };
}

/// Asks for a toast from code that has no access to the queue (a page's result handler). The app shell's timer moves it
/// into the queue on its next tick, via [`take_announced`]. Call it on the UI thread.
pub fn announce_toast(toast: Toast) {
    ANNOUNCED.with(|pending| pending.borrow_mut().push(toast));
}

/// Asks for a title-only toast with the default close label and dismissal. See [`announce_toast`] for the rest.
pub fn announce(tone: Tone, title: impl Into<String>) {
    announce_toast(Toast::new(tone, title, "Close"));
}

/// Takes every toast announced since the last call, oldest first.
pub fn take_announced() -> Vec<Toast> {
    ANNOUNCED.with(|pending| std::mem::take(&mut *pending.borrow_mut()))
}

/// The tone of a toast. The app maps each tone to the palette colour the markup draws (`Danger` is the error colour).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Neutral,
    Success,
    Warning,
    Danger,
    Info,
}

/// When a toast dismisses by itself: the tone's default, never, or after a time in milliseconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dismiss {
    /// 5 s for neutral, success and info; 8 s for warning; never for danger.
    ToneDefault,
    /// Stays until closed.
    Never,
    /// Dismisses after this many milliseconds (the markup pauses the countdown while hovered or focused).
    After(u32),
}

impl Dismiss {
    /// The duration a toast of `tone` is shown for, in milliseconds, as `ToastItem.duration` takes it. 0 means it stays
    /// until it is closed.
    pub fn duration_ms(self, tone: Tone) -> u32 {
        match self {
            Dismiss::ToneDefault => default_dismiss_ms(tone),
            Dismiss::Never => 0,
            Dismiss::After(ms) => ms,
        }
    }
}

/// One toast as the caller asks for it. `action` is an optional label; the callback given with it runs once when the
/// action is chosen, and the toast then closes. `icon` is the name of an icon the app draws in place of the tone's icon
/// (for example "pin"); the app resolves the name, the queue only carries it. `None` keeps the tone's icon.
pub struct Toast {
    pub tone: Tone,
    pub title: String,
    pub description: String,
    pub icon: Option<String>,
    pub action: Option<(String, Box<dyn FnMut()>)>,
    pub close_label: String,
    pub dismiss: Dismiss,
}

impl Toast {
    /// A toast with a title, the tone's default dismissal, and no description, icon or action.
    pub fn new(tone: Tone, title: impl Into<String>, close_label: impl Into<String>) -> Self {
        Self {
            tone,
            title: title.into(),
            description: String::new(),
            icon: None,
            action: None,
            close_label: close_label.into(),
            dismiss: Dismiss::ToneDefault,
        }
    }
}

/// One toast in the queue: its id, what the markup shows, and how long it stays on screen.
pub struct Record {
    pub id: String,
    pub tone: Tone,
    pub title: String,
    pub description: String,
    /// The icon name the app draws in place of the tone's icon, when the toast has one.
    pub icon: Option<String>,
    pub action_label: Option<String>,
    pub close_label: String,
    /// Milliseconds on screen before the markup dismisses it. 0 keeps it until it is closed.
    pub duration_ms: u32,
    action: Option<Box<dyn FnMut()>>,
}

/// The toasts that have not been removed yet, in arrival order.
#[derive(Default)]
pub struct ToastQueue {
    records: Vec<Record>,
    next_id: u64,
}

impl ToastQueue {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a toast and returns its id. The id is never reused.
    pub fn show(&mut self, toast: Toast) -> String {
        self.next_id += 1;
        let id = format!("toast-{}", self.next_id);
        let (action_label, action) = match toast.action {
            Some((label, callback)) => (Some(label), Some(callback)),
            None => (None, None),
        };
        self.records.push(Record {
            id: id.clone(),
            tone: toast.tone,
            title: toast.title,
            description: toast.description,
            icon: toast.icon,
            action_label,
            close_label: toast.close_label,
            duration_ms: toast.dismiss.duration_ms(toast.tone),
            action,
        });
        id
    }

    /// Takes the action of a toast, so the action runs once. The toast stays in the queue: the markup fades it out and
    /// then reports it gone, and the caller removes it then ([`ToastQueue::remove`]). The caller runs the returned
    /// callback after it releases the queue (a callback that reaches the queue would otherwise borrow it twice). `None`
    /// when the toast is missing or has no action.
    pub fn take_action(&mut self, id: &str) -> Option<Box<dyn FnMut()>> {
        let index = self.records.iter().position(|r| r.id == id)?;
        self.records[index].action.take()
    }

    /// Runs the action of a toast once. Returns false when nothing ran. See [`ToastQueue::take_action`].
    pub fn action(&mut self, id: &str) -> bool {
        match self.take_action(id) {
            Some(mut callback) => {
                callback();
                true
            }
            None => false,
        }
    }

    /// Removes a toast from the queue. Called when the markup reports it done (its countdown ended, or its close control
    /// was used, after its exit animation). Returns false when there is no such toast.
    pub fn remove(&mut self, id: &str) -> bool {
        let before = self.records.len();
        self.records.retain(|r| r.id != id);
        self.records.len() != before
    }

    /// Removes every toast.
    pub fn clear(&mut self) {
        self.records.clear();
    }

    /// Whether a toast is still in the queue (shown or waiting).
    pub fn contains(&self, id: &str) -> bool {
        self.records.iter().any(|r| r.id == id)
    }

    /// The toasts the stack shows, newest first: the last [`VISIBLE`] toasts in the queue, reversed.
    pub fn visible(&self) -> Vec<&Record> {
        let start = self.records.len().saturating_sub(VISIBLE);
        self.records[start..].iter().rev().collect()
    }

    /// The toasts waiting outside the stack, oldest first.
    pub fn queued(&self) -> Vec<&Record> {
        let end = self.records.len().saturating_sub(VISIBLE);
        self.records[..end].iter().collect()
    }
}

/// The default dismissal of a tone, in milliseconds. 0 means never.
pub fn default_dismiss_ms(tone: Tone) -> u32 {
    match tone {
        Tone::Warning => 8000,
        Tone::Danger => 0,
        Tone::Neutral | Tone::Success | Tone::Info => 5000,
    }
}

/// Brings a Slint model in line with `rows` (the visible toasts, newest first) by inserting, removing and updating single
/// rows. A whole-model reset would rebuild every toast and restart its countdown and exit fade, so rows that stay are kept.
/// `id` gives a row's id.
pub fn sync_model<T: Clone + PartialEq + 'static>(
    model: &slint::VecModel<T>,
    rows: &[T],
    id: impl Fn(&T) -> String,
) {
    use slint::Model as _;
    // Remove the rows that are no longer shown, from the end so the indices stay valid.
    for index in (0..model.row_count()).rev() {
        let Some(row) = model.row_data(index) else {
            continue;
        };
        if !rows.iter().any(|want| id(want) == id(&row)) {
            model.remove(index);
        }
    }
    // Then walk the wanted rows in order: insert the new ones, update the changed ones.
    for (index, want) in rows.iter().enumerate() {
        match model.row_data(index) {
            Some(row) if id(&row) == id(want) => {
                if row != *want {
                    model.set_row_data(index, want.clone());
                }
            }
            _ => model.insert(index, want.clone()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::rc::Rc;

    fn toast(title: &str) -> Toast {
        Toast::new(Tone::Neutral, title, "Close")
    }

    #[test]
    fn newest_visible_on_top_and_older_queued() {
        let mut q = ToastQueue::new();
        for n in 0..7 {
            q.show(toast(&format!("t{n}")));
        }
        let visible: Vec<&str> = q.visible().iter().map(|r| r.title.as_str()).collect();
        assert_eq!(visible, ["t6", "t5", "t4", "t3", "t2"]);
        let queued: Vec<&str> = q.queued().iter().map(|r| r.title.as_str()).collect();
        assert_eq!(queued, ["t0", "t1"]);
    }

    #[test]
    fn removing_a_toast_moves_the_oldest_queued_onto_the_stack() {
        let mut q = ToastQueue::new();
        let ids: Vec<String> = (0..6).map(|n| q.show(toast(&format!("t{n}")))).collect();
        assert!(q.remove(&ids[5]));
        let visible: Vec<&str> = q.visible().iter().map(|r| r.title.as_str()).collect();
        assert_eq!(visible, ["t4", "t3", "t2", "t1", "t0"]);
        assert!(q.queued().is_empty());
    }

    #[test]
    fn ids_are_unique_strings_and_remove_is_idempotent() {
        let mut q = ToastQueue::new();
        let a = q.show(toast("a"));
        let b = q.show(toast("b"));
        assert_ne!(a, b);
        assert!(q.remove(&a));
        assert!(!q.remove(&a), "a second remove finds nothing");
        assert!(!q.remove("missing"));
        assert!(!q.contains(&a));
        assert!(q.contains(&b));
    }

    #[test]
    fn action_runs_once_and_the_toast_stays_until_removed() {
        let runs = Rc::new(Cell::new(0));
        let counter = runs.clone();
        let mut q = ToastQueue::new();
        let mut t = toast("saved");
        t.action = Some((
            "Undo".into(),
            Box::new(move || counter.set(counter.get() + 1)),
        ));
        let id = q.show(t);
        assert!(q.action(&id));
        assert!(!q.action(&id));
        assert_eq!(runs.get(), 1);
        assert!(q.contains(&id), "the toast stays for its exit fade");
        assert!(q.remove(&id));
        assert!(!q.contains(&id));
    }

    #[test]
    fn clear_removes_everything() {
        let mut q = ToastQueue::new();
        for n in 0..3 {
            q.show(toast(&format!("t{n}")));
        }
        q.clear();
        assert!(q.visible().is_empty());
        assert!(q.queued().is_empty());
    }

    #[test]
    fn announced_toasts_are_taken_once_in_order() {
        announce(Tone::Success, "Position created");
        announce(Tone::Success, "Team deleted");
        let titles: Vec<String> = take_announced().into_iter().map(|t| t.title).collect();
        assert_eq!(titles, ["Position created", "Team deleted"]);
        assert!(take_announced().is_empty(), "a second take is empty");
    }

    #[test]
    fn announced_toast_keeps_description_icon_and_tone() {
        let mut toast = Toast::new(Tone::Info, "Pinned", "Close");
        toast.description = "The window stays on top.".into();
        toast.icon = Some("pin".into());
        announce_toast(toast);
        let taken = take_announced();
        assert_eq!(taken.len(), 1);
        assert_eq!(taken[0].tone, Tone::Info);
        assert_eq!(taken[0].description, "The window stays on top.");
        assert_eq!(taken[0].icon.as_deref(), Some("pin"));
    }

    #[test]
    fn duration_follows_the_tone_and_the_setting() {
        assert_eq!(Dismiss::ToneDefault.duration_ms(Tone::Neutral), 5000);
        assert_eq!(Dismiss::ToneDefault.duration_ms(Tone::Warning), 8000);
        assert_eq!(Dismiss::ToneDefault.duration_ms(Tone::Danger), 0);
        assert_eq!(Dismiss::Never.duration_ms(Tone::Neutral), 0);
        assert_eq!(Dismiss::After(2500).duration_ms(Tone::Danger), 2500);
        assert_eq!(default_dismiss_ms(Tone::Success), 5000);
        assert_eq!(default_dismiss_ms(Tone::Info), 5000);
    }

    #[test]
    fn a_record_carries_its_duration_into_the_markup() {
        let mut q = ToastQueue::new();
        let id = q.show(Toast::new(Tone::Warning, "w", "Close"));
        let record = q.visible()[0];
        assert_eq!(record.id, id);
        assert_eq!(record.duration_ms, 8000);
    }
}
