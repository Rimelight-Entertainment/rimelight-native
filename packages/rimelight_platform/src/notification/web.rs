//! Browser notifications (wasm32) through the Notification API. `show` never asks for permission: it shows the notification
//! only when the person has already allowed them. `request_permission` is the one call that asks, and the app must call
//! it from a user action (a button), as browsers require.

use std::panic::AssertUnwindSafe;

use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use web_sys::{Notification, NotificationOptions, NotificationPermission};

use super::{BODY_MAX_CHARS, Callback, OsNotification, TITLE_MAX_CHARS, clean_text, tag_for};

/// Shows the notification if permission is already granted. A click focuses the page's window, then runs `on_click`.
/// `app_id` is not used on the web (the page's origin is the identity).
pub fn show(
    _app_id: &str,
    notification: &OsNotification,
    on_click: Callback,
) -> Result<(), String> {
    if Notification::permission() != NotificationPermission::Granted {
        return Err(
            "notifications are not allowed for this site (not yet allowed, or blocked by the person)"
                .to_owned(),
        );
    }
    let title = clean_text(&notification.title, TITLE_MAX_CHARS);
    let body = clean_text(&notification.body, BODY_MAX_CHARS);
    let mut options = NotificationOptions::new();
    options.set_body(&body);
    options.set_tag(&tag_for(&notification.id));
    let shown = Notification::new_with_options(&title, &options)
        .map_err(|error| format!("the browser refused the notification: {error:?}"))?;

    let on_click = AssertUnwindSafe(on_click);
    let onclick = Closure::once_into_js(move || {
        if let Some(window) = web_sys::window() {
            let _ = window.focus();
        }
        let AssertUnwindSafe(callback) = on_click;
        callback();
    });
    shown.set_onclick(Some(onclick.unchecked_ref()));
    Ok(())
}

/// Asks the browser for permission. The answer arrives later and is not awaited here; the browser may refuse the request
/// when it does not come from a user action.
pub fn request_permission() {
    let _ = Notification::request_permission();
}
