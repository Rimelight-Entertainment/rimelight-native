//! Glue for the Report Issue route (`ui/pages/report.slint`). The area list and its labels are in the .slint file. Sending
//! opens a new GitHub issue labelled `bug` in the browser, with the area's route name and the details in the body, and the
//! page reports whether the browser opened.

use slint::ComponentHandle as _;

use super::feedback::{new_issue_url, open_in_browser, short_title};
use crate::generated::{AppWindow, ReportState};

/// The label every reported issue gets on GitHub.
const LABEL: &str = "bug";

/// The Report Issue page of the shell. Holds nothing: the form lives in the ReportState global.
pub struct Report;

impl Report {
    /// Connects `ui` to the form (its area list is in the .slint file) and opens an issue on a submit.
    pub fn new(ui: &AppWindow) -> Self {
        ui.global::<ReportState>().set_area("other".into());

        let weak = ui.as_weak();
        ui.global::<ReportState>()
            .on_submit_requested(move |title, area, description| {
                if title.trim().is_empty() || description.trim().is_empty() {
                    return;
                }
                // The area is the route name (for example "todos"), so the issue reads the same in every language.
                let body = format!("Area: {area}\n\n{description}");
                let url = new_issue_url(&short_title(&title), &body, LABEL);

                let Some(ui) = weak.upgrade() else { return };
                let state = ui.global::<ReportState>();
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
