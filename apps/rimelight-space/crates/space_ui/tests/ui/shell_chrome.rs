//! SF.4 shell chrome: the title bar, the profile menu's rows and the sidebar's collapse. The window is
//! built with the desktop wiring (`app_shell::build`) on the headless testing backend and driven by real pointer events.
//! The profile menu's presence picker is tested on its own form, because a Popover's panel is a separate popup window.
//! One test function: the testing backend is installed once per process.

use slint::Model;
use space_ui::slint_ui::app_shell;
use space_ui::slint_ui::{Shell, WindowCtl};
use space_ui::theme::ThemeMode;

pub use space_ui_test_slint::*;

pub fn sf4_top_bar_status_bar_and_sidebar_sections_headless() {
    crate::support::init();

    // The presence picker, on its own: a click on a row sets the local presence. A person sets Online, Away or Busy
    // only; Offline is shown to others but is not in the picker.
    let form = ChromeProfileForm::new().expect("profile form builds");
    assert_eq!(form.get_presence(), UserPresence::Online);
    form.invoke_pick_presence(UserPresence::Busy);
    assert_eq!(form.get_presence(), UserPresence::Busy);
    form.invoke_pick_presence(UserPresence::Away);
    assert_eq!(form.get_presence(), UserPresence::Away);
    form.invoke_pick_presence(UserPresence::Online);
    assert_eq!(form.get_presence(), UserPresence::Online);
    // The picker has exactly these three rows: no Offline row and no Do not disturb row.
    let presence: Vec<String> = form
        .get_test_presence_labels()
        .iter()
        .map(|label| label.to_string())
        .collect();
    assert_eq!(
        presence,
        ["Online", "Away", "Busy"],
        "the picker has three rows: no Offline row and no Do not disturb row"
    );
    // The actions the skeleton shows, each with its full label.
    let actions: Vec<String> = form
        .get_test_action_labels()
        .iter()
        .map(|label| label.to_string())
        .collect();
    assert_eq!(
        actions,
        [
            "Profile",
            "About",
            "Give Feedback",
            "Report Issue",
            "Settings",
            "Sign out"
        ],
        "the profile menu has the Profile, About, Give Feedback, Report Issue, Settings and Sign out rows"
    );
    drop(form);

    let app = app_shell::build("/home", ThemeMode::Light).expect("window builds");
    let ui = &app.ui;

    assert!(
        ui.get_shell_probe().account_shown,
        "the title bar has the notifications button and the avatar"
    );
    assert!(
        ui.get_shell_probe().collapse_shown,
        "the tab row has the collapse button"
    );

    // The profile menu's About, Report Issue and Settings rows call the shell's callbacks; each opens its own shell
    // screen, and only one is open at a time.
    ui.global::<Shell>().invoke_report_issue_clicked();
    assert!(
        ui.global::<Shell>().get_report_open(),
        "Report Issue opens its screen"
    );
    ui.global::<Shell>().invoke_settings_clicked();
    assert!(
        ui.global::<Shell>().get_settings_open(),
        "Settings opens its screen"
    );
    assert!(
        !ui.global::<Shell>().get_report_open() && !ui.global::<Shell>().get_about_open(),
        "opening Settings closes the other shell screens"
    );
    ui.global::<Shell>().invoke_about_clicked();
    assert!(
        ui.global::<Shell>().get_about_open(),
        "About opens the About view"
    );
    assert!(
        !ui.global::<Shell>().get_settings_open(),
        "About closes Settings"
    );
    ui.global::<Shell>().invoke_submit_feedback_clicked();
    assert!(
        ui.global::<Shell>().get_feedback_open(),
        "Give Feedback opens its screen"
    );
    assert!(
        !ui.global::<Shell>().get_about_open(),
        "Give Feedback closes About"
    );

    // Collapse hides the sidebar; the top bar offers a button to bring it back.
    ui.global::<Shell>().set_about_open(false);
    ui.invoke_test_collapse_sidebar();
    assert!(
        ui.global::<Shell>().get_sidebar_collapsed(),
        "collapse closes the sidebar"
    );
    ui.invoke_test_show_sidebar();
    assert!(
        !ui.global::<Shell>().get_sidebar_collapsed(),
        "Show sidebar reopens the sidebar"
    );

    // The title bar has the window tools: Shortcuts, Language, Full screen, and the theme button, which shows the current mode.
    assert!(
        ui.get_shell_probe().tools_shown,
        "the title bar has the tools"
    );
    assert_eq!(
        ui.global::<WindowCtl>().get_theme_label().as_str(),
        "Theme: light",
        "the theme button shows the current mode"
    );
    ui.global::<WindowCtl>().invoke_theme_clicked();
    assert_eq!(
        ui.global::<WindowCtl>().get_theme_label().as_str(),
        "Theme: dark",
        "the theme button cycles to dark"
    );
    ui.global::<WindowCtl>().invoke_theme_clicked();
    assert_eq!(
        ui.global::<WindowCtl>().get_theme_label().as_str(),
        "Theme: system",
        "the theme button cycles to system after dark"
    );
}
