//! OS notifications for Rimelight Space and Rimelight Personal (any app that uses this crate).
//!
//! - Windows (`windows.rs`): a WinRT toast. Windows shows toasts only for an app id it knows. The installed copy is covered
//!   by its Start menu shortcut, which Velopack makes with the AUMID `velopack.<PackId>`; an app that also runs from
//!   `cargo run` calls [`crate::register_app_user_model_id`] once at start-up (a per-user registry entry, safe to repeat).
//! - wasm32 (`web.rs`): the browser's Notification API. It shows a notification only when the person has already allowed
//!   them; [`request_notification_permission`] must be called from a button, and it is the only place that asks.
//! - Android, macOS, Linux: [`show_notification`] returns `Err` with the reason. Nothing is pretended.
//!
//! Threads: on Windows, `on_click` runs on a thread-pool thread, not the UI thread. A caller that touches Slint from it must
//! hand the work to the UI thread first (for example with `slint::invoke_from_event_loop`). On wasm32 it runs on the page's
//! main thread.
//!
//! Lifetime: on Windows a toast is kept by this crate until it is activated, dismissed or fails (at most 32 are kept; the
//! oldest is let go past that). While the app runs, a click runs `on_click`. After the app has
//! closed, the toast may still appear, but no code of ours runs on a click: nothing is relaunched and `on_click` is lost.
//! On wasm32 a click on a notification whose page has gone is not delivered either.
//!
//! Android, for a future implementation: a notification channel (API 26 and later), the POST_NOTIFICATIONS runtime
//! permission (API 33 and later), a PendingIntent back into the activity, and a push service (Firebase Cloud Messaging or
//! UnifiedPush) for notifications while the app is closed.

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use self::windows as imp;

#[cfg(target_arch = "wasm32")]
mod web;
#[cfg(target_arch = "wasm32")]
use self::web as imp;

#[cfg(not(any(windows, target_arch = "wasm32")))]
mod imp {
    use super::{Callback, OsNotification};

    pub fn show(
        _app_id: &str,
        _notification: &OsNotification,
        _on_click: Callback,
    ) -> Result<(), String> {
        Err(format!(
            "OS notifications are not implemented on {} yet (Android needs a notification channel, the POST_NOTIFICATIONS permission and a push service for a closed app; macOS and Linux have no call wired here)",
            std::env::consts::OS
        ))
    }

    pub fn request_permission() {}
}

/// The most characters a title keeps (the rest is cut with an ellipsis).
pub const TITLE_MAX_CHARS: usize = 120;
/// The most characters a body keeps.
pub const BODY_MAX_CHARS: usize = 400;
/// The longest tag WinRT accepts (and the browser takes any length). Longer ids are hashed to this size.
const TAG_MAX_CHARS: usize = 16;

/// What `on_click` runs on: a boxed one-time callback that is sent to another thread.
pub(crate) type Callback = Box<dyn FnOnce() + Send + 'static>;

/// One notification. `id` names it: a second notification with the same id replaces the first one that is still shown
/// (Windows: the toast tag; the browser: the notification tag). Title and body are untrusted text: they are cleaned and
/// cut to [`TITLE_MAX_CHARS`] and [`BODY_MAX_CHARS`] before anything is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OsNotification {
    pub id: String,
    pub title: String,
    pub body: String,
}

/// Shows `notification` for the app `app_id`, the id of the app's Windows shortcut (Space: `velopack.RimelightSpace`,
/// Personal: `velopack.RimelightPersonal`). `on_click` runs once when the person clicks it (see the module docs for the
/// thread and for the closed app). Returns `Err` with the reason when it cannot be shown; `Ok` means the OS took it.
pub fn show_notification(
    app_id: &str,
    notification: &OsNotification,
    on_click: Box<dyn FnOnce() + Send + 'static>,
) -> Result<(), String> {
    imp::show(app_id, notification, on_click)
}

/// Asks the browser for permission to show notifications (wasm32). Call it from a user action, such as a button press:
/// browsers refuse it otherwise. Does nothing on the other platforms (Windows needs no permission).
pub fn request_notification_permission() {
    imp::request_permission()
}

/// Cleans untrusted text for a notification field: control characters and bidi or zero-width format marks are dropped,
/// each run of whitespace becomes one space, the ends are trimmed, and the result has at most `max_chars` characters
/// (a cut text ends with an ellipsis, and the ellipsis counts).
#[cfg_attr(not(any(windows, target_arch = "wasm32")), allow(dead_code))]
pub(crate) fn clean_text(text: &str, max_chars: usize) -> String {
    let mut out = String::with_capacity(text.len().min(max_chars.saturating_mul(4)));
    let mut pending_space = false;
    for c in text.chars() {
        if c.is_whitespace() {
            pending_space = true;
        } else if c.is_control() || is_format_mark(c) {
            continue;
        } else {
            if pending_space && !out.is_empty() {
                out.push(' ');
            }
            pending_space = false;
            out.push(c);
        }
    }
    truncate_chars(out, max_chars)
}

/// Characters that change how text is laid out or spoof its direction: zero-width marks, the bidi embeddings and
/// overrides, the bidi isolates and the byte-order mark.
fn is_format_mark(c: char) -> bool {
    matches!(
        c,
        '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}'
    )
}

/// The first `max_chars` characters of `text`, the last of them an ellipsis when the text was longer.
fn truncate_chars(text: String, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text;
    }
    if max_chars == 0 {
        return String::new();
    }
    let mut cut: String = text.chars().take(max_chars - 1).collect();
    while cut.ends_with(' ') {
        cut.pop();
    }
    cut.push('\u{2026}');
    cut
}

/// Escapes text for an XML element: the five markup characters become entities, and the characters XML 1.0 forbids
/// (control characters other than tab, line feed and carriage return, and the two non-characters) are dropped.
#[cfg_attr(not(any(windows, target_arch = "wasm32")), allow(dead_code))]
pub(crate) fn xml_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\t' | '\n' | '\r' => out.push(c),
            c if (c as u32) < 0x20 || c == '\u{FFFE}' || c == '\u{FFFF}' => {}
            c => out.push(c),
        }
    }
    out
}

/// The toast XML: a generic toast with the title and the body as two text lines. Both are escaped, so a title holding
/// markup stays text.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn toast_xml(title: &str, body: &str) -> String {
    format!(
        "<toast><visual><binding template=\"ToastGeneric\"><text>{}</text><text>{}</text></binding></visual></toast>",
        xml_escape(title),
        xml_escape(body)
    )
}

/// The tag for an id: the id itself when it is short and plain (ASCII letters, digits, `-`, `_` or `.`), otherwise its
/// 64-bit FNV-1a hash as 16 hex digits. The hash is stable across runs and builds, so the same id always gets the same
/// tag and so replaces the earlier toast. Two different long ids could in theory share a hash; for notifications that
/// is an acceptable risk.
#[cfg_attr(not(any(windows, target_arch = "wasm32")), allow(dead_code))]
pub(crate) fn tag_for(id: &str) -> String {
    let plain = !id.is_empty()
        && id.len() <= TAG_MAX_CHARS
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.');
    if plain {
        id.to_owned()
    } else {
        format!("{:016x}", fnv1a_64(id.as_bytes()))
    }
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::{BODY_MAX_CHARS, TITLE_MAX_CHARS, clean_text, tag_for, toast_xml, xml_escape};

    #[test]
    fn clean_text_drops_control_and_format_characters() {
        assert_eq!(clean_text("a\u{0007}b\u{0000}c", 50), "abc");
        assert_eq!(clean_text("pay\u{202E}pal.com", 50), "paypal.com");
        assert_eq!(clean_text("zero\u{200B}width\u{FEFF}", 50), "zerowidth");
    }

    #[test]
    fn clean_text_collapses_whitespace_and_trims() {
        assert_eq!(clean_text("  one\n\ttwo \r\n three  ", 50), "one two three");
        assert_eq!(clean_text("\n\t  ", 50), "");
    }

    #[test]
    fn clean_text_keeps_short_text_whole_and_cuts_long_text_to_the_limit() {
        assert_eq!(clean_text("hello", 5), "hello");
        let cut = clean_text("abcdefghij", 5);
        assert_eq!(cut, "abcd\u{2026}");
        assert_eq!(cut.chars().count(), 5);
    }

    #[test]
    fn clean_text_never_exceeds_the_limit_with_multibyte_text() {
        let long: String = "\u{00E9}\u{4E2D}\u{1F600} ".repeat(200);
        for max in [TITLE_MAX_CHARS, BODY_MAX_CHARS, 1, 2, 0] {
            let out = clean_text(&long, max);
            assert!(
                out.chars().count() <= max,
                "max {max}: got {}",
                out.chars().count()
            );
        }
        assert!(clean_text(&long, TITLE_MAX_CHARS).ends_with('\u{2026}'));
    }

    #[test]
    fn clean_text_cut_does_not_end_with_a_space_before_the_ellipsis() {
        assert_eq!(clean_text("aaaa bbbb cccc", 6), "aaaa\u{2026}");
    }

    #[test]
    fn escaping_covers_markup_and_drops_forbidden_characters() {
        assert_eq!(
            xml_escape("<a href=\"x\">'&'</a>"),
            "&lt;a href=&quot;x&quot;&gt;&apos;&amp;&apos;&lt;/a&gt;"
        );
        assert_eq!(xml_escape("a\u{0001}b\u{FFFE}c\td"), "abc\td");
    }

    #[test]
    fn untrusted_title_cannot_add_elements_to_the_toast() {
        let xml = toast_xml("</text><text>injected", "<b>body</b>");
        assert_eq!(xml.matches("<text>").count(), 2);
        assert!(!xml.contains("<b>"));
        assert!(xml.contains("&lt;/text&gt;&lt;text&gt;injected"));
    }

    #[test]
    fn short_plain_ids_are_their_own_tag() {
        assert_eq!(tag_for("mail-42"), "mail-42");
        assert_eq!(tag_for("a.b_c"), "a.b_c");
        assert_eq!(tag_for("0123456789abcdef"), "0123456789abcdef");
    }

    #[test]
    fn long_or_unsafe_ids_are_hashed_to_sixteen_characters() {
        let long = tag_for("this-id-is-much-longer-than-sixteen");
        assert_eq!(long.len(), 16);
        assert!(long.chars().all(|c| c.is_ascii_hexdigit()));
        assert_eq!(tag_for("has space"), tag_for("has space"));
        assert_eq!(tag_for("has space").len(), 16);
        assert_eq!(tag_for("").len(), 16);
        assert_eq!(tag_for("a<b>").len(), 16);
    }

    #[test]
    fn tags_are_stable_and_distinct() {
        assert_eq!(tag_for("thread-one-long-id"), tag_for("thread-one-long-id"));
        assert_ne!(tag_for("thread-one-long-id"), tag_for("thread-two-long-id"));
        // FNV-1a 64 of the empty input is the offset basis.
        assert_eq!(super::fnv1a_64(b""), 0xcbf2_9ce4_8422_2325);
    }
}
