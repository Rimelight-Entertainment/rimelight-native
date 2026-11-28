//! Glue for the Give Feedback route (`ui/pages/feedback.slint`). Sending opens a new GitHub issue for the repository in the
//! browser, with the message in the title and body, and the page reports whether the browser opened. The repository is the
//! `repository` field of the workspace Cargo.toml. [`new_issue_url`] is shared with the Report Issue page.

use rimelight_personal_core::auth::percent_encode;
use slint::ComponentHandle as _;

use crate::generated::{AppWindow, FeedbackState};

/// The repository the issues go to: the `repository` field of the workspace Cargo.toml.
pub const REPOSITORY: &str = "https://github.com/Rimelight-Entertainment/rimelight-native";

/// Longest title taken from a message, in characters. GitHub titles are short.
const TITLE_CHARS: usize = 72;

/// The address of GitHub's new-issue form, with the title, body and label filled in. Each value is percent-encoded.
pub fn new_issue_url(title: &str, body: &str, label: &str) -> String {
    format!(
        "{REPOSITORY}/issues/new?title={}&body={}&labels={}",
        percent_encode(title),
        percent_encode(body),
        percent_encode(label),
    )
}

/// Opens `url` in the browser. Returns the reason when it could not be opened.
#[cfg(not(target_arch = "wasm32"))]
pub fn open_in_browser(url: &str) -> Result<(), String> {
    rimelight_personal_core::signin::open_system_browser(url)
}

/// Opens `url` in a new browser tab. Returns the reason when it could not be opened.
#[cfg(target_arch = "wasm32")]
pub fn open_in_browser(url: &str) -> Result<(), String> {
    let window = web_sys::window().ok_or("no browser window")?;
    match window.open_with_url_and_target(url, "_blank") {
        Ok(Some(_)) => Ok(()),
        _ => Err("the browser blocked the new tab".to_owned()),
    }
}

/// The first [`TITLE_CHARS`] characters of `text`, on one line.
pub fn short_title(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    line.chars().take(TITLE_CHARS).collect()
}

/// The Give Feedback page of the shell. Holds nothing: the form lives in the FeedbackState global.
pub struct Feedback;

impl Feedback {
    /// Connects `ui` to the form (its kind list is in the .slint file) and opens an issue on a submit.
    pub fn new(ui: &AppWindow) -> Self {
        ui.global::<FeedbackState>().set_kind("idea".into());

        let weak = ui.as_weak();
        ui.global::<FeedbackState>()
            .on_submit_requested(move |kind, message| {
                if message.trim().is_empty() {
                    return;
                }
                let title = format!("Feedback ({kind}): {}", short_title(&message));
                let url = new_issue_url(&title, &message, "feedback");
                let Some(ui) = weak.upgrade() else { return };
                let state = ui.global::<FeedbackState>();
                match open_in_browser(&url) {
                    Ok(()) => {
                        state.set_status_detail("".into());
                        state.set_status_code(1);
                    }
                    Err(reason) => {
                        state.set_status_detail(reason.into());
                        state.set_status_code(2);
                    }
                }
            });
        Self
    }
}
