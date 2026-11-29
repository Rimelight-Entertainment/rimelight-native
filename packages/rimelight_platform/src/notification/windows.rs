//! WinRT toasts (Windows only). The rules (app id, threads, lifetime) are in the parent module's docs.
//!
//! This module has no unsafe code: the `windows` crate's WinRT calls are safe Rust. Event handlers are `Fn + Send` closures
//! that hold only the tag, a generation number and the one-time callback behind a mutex, never a window or a UI object.

use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use windows::Data::Xml::Dom::XmlDocument;
use windows::Foundation::TypedEventHandler;
use windows::UI::Notifications::{
    ToastDismissedEventArgs, ToastFailedEventArgs, ToastNotification, ToastNotificationManager,
};
use windows::core::{HSTRING, IInspectable, Ref};

use super::{
    BODY_MAX_CHARS, Callback, OsNotification, TITLE_MAX_CHARS, clean_text, tag_for, toast_xml,
};

/// The most toasts this crate keeps handlers for. Past it the oldest is let go: it may still be on screen, but its click
/// is no longer delivered.
const MAX_LIVE_TOASTS: usize = 32;

/// A toast kept until it is activated, dismissed or fails. `generation` tells apart two toasts that share one tag.
struct Live {
    key: String,
    generation: u64,
    _toast: ToastNotification,
}

static LIVE: Mutex<Vec<Live>> = Mutex::new(Vec::new());
static NEXT_GEN: AtomicU64 = AtomicU64::new(1);

fn live() -> MutexGuard<'static, Vec<Live>> {
    LIVE.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Drops the entry for one toast (not a later toast that reused its tag).
fn forget(key: &str, generation: u64) {
    live().retain(|entry| !(entry.generation == generation && entry.key == key));
}

/// Shows a toast for `app_id` (the app's registered AUMID). Fails with the WinRT message, for example when the
/// app id is not registered or notifications are off for it.
pub fn show(app_id: &str, notification: &OsNotification, on_click: Callback) -> Result<(), String> {
    let e = |error: windows::core::Error| error.message().to_string();
    if app_id.trim().is_empty() {
        return Err("the app id for notifications is empty".to_owned());
    }
    let key = tag_for(&notification.id);
    let title = clean_text(&notification.title, TITLE_MAX_CHARS);
    let body = clean_text(&notification.body, BODY_MAX_CHARS);

    let document = XmlDocument::new().map_err(e)?;
    document
        .LoadXml(&HSTRING::from(toast_xml(&title, &body)))
        .map_err(e)?;
    let toast = ToastNotification::CreateToastNotification(&document).map_err(e)?;
    toast.SetTag(&HSTRING::from(key.as_str())).map_err(e)?;

    let generation = NEXT_GEN.fetch_add(1, Ordering::SeqCst);
    // The one-time callback sits behind a mutex: the Fn handler takes it on the first activation only.
    let callback = Arc::new(Mutex::new(Some(on_click)));

    let (activated_key, activated_callback) = (key.clone(), Arc::clone(&callback));
    let activated = TypedEventHandler::<ToastNotification, IInspectable>::new(
        move |_: Ref<ToastNotification>, _: Ref<IInspectable>| {
            let taken = activated_callback
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .take();
            if let Some(on_click) = taken {
                forget(&activated_key, generation);
                // A panic must not unwind across the WinRT call that raised the event.
                let _ = std::panic::catch_unwind(AssertUnwindSafe(on_click));
            }
            Ok(())
        },
    );
    toast.Activated(&activated).map_err(e)?;

    let dismissed_key = key.clone();
    let dismissed = TypedEventHandler::<ToastNotification, ToastDismissedEventArgs>::new(
        move |_: Ref<ToastNotification>, _: Ref<ToastDismissedEventArgs>| {
            forget(&dismissed_key, generation);
            Ok(())
        },
    );
    toast.Dismissed(&dismissed).map_err(e)?;

    let failed_key = key.clone();
    let failed = TypedEventHandler::<ToastNotification, ToastFailedEventArgs>::new(
        move |_: Ref<ToastNotification>, _: Ref<ToastFailedEventArgs>| {
            forget(&failed_key, generation);
            Ok(())
        },
    );
    toast.Failed(&failed).map_err(e)?;

    let notifier =
        ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(app_id)).map_err(e)?;
    notifier.Show(&toast).map_err(e)?;

    let mut list = live();
    // The same tag replaces the toast that carries it.
    list.retain(|entry| entry.key != key);
    while list.len() >= MAX_LIVE_TOASTS {
        list.remove(0);
    }
    list.push(Live {
        key,
        generation,
        _toast: toast,
    });
    Ok(())
}

/// Windows needs no permission for toasts: nothing to ask.
pub fn request_permission() {}
