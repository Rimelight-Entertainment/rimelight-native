//! S8 Dialog interaction tests, driven by real key and pointer events through
//! `Window::dispatch_event` and the forms' `click-*` hooks, which run the same callbacks a pointer click does. Nothing is
//! drawn; the testing backend holds the window. One test function, because the testing backend is installed once per
//! process.

use slint::ComponentHandle as _;
use slint::LogicalPosition;
use slint::SharedString;
use slint::platform::{Key, PointerEventButton, WindowEvent};

pub use rimelight_ui_test_slint::dialog::*;

// Slint runs `changed` handlers (here `opened` and `closed`, which count through `changed is-open`) on the next
// update, not inside the call that changes the property. Each step runs one before its counters are read.
fn settle() {
    slint::platform::update_timers_and_animations();
}

/// Wires the `MenuNav` callbacks of this test window to the plain-Rust rules in `rimelight_ui_kit::menu`, as `menu.rs` does
/// (the help menu lists no rows until the Rust side flattens its items).
fn wire_nav(nav: &MenuNav) {
    use rimelight_ui_kit::menu::{self as rules, Entry, Kind, Row};
    use slint::Model as _;

    fn entries(items: &slint::ModelRc<MenuItem>) -> Vec<Entry> {
        let list: Vec<MenuItem> = items.iter().collect();
        list.iter()
            .map(|item| Entry {
                id: item.id.to_string(),
                kind: match item.kind {
                    MenuItemKind::Separator => Kind::Separator,
                    MenuItemKind::Group => Kind::Heading,
                    _ if !item.id.is_empty()
                        && list.iter().any(|other| other.parent == item.id) =>
                    {
                        Kind::Submenu
                    }
                    _ => Kind::Item,
                },
                disabled: item.disabled,
                parent: item.parent.to_string(),
            })
            .collect()
    }
    fn rows(rows: &slint::ModelRc<MenuRow>) -> Vec<Row> {
        rows.iter()
            .map(|row| Row {
                index: row.index,
                depth: row.depth,
                expanded: row.expanded,
                submenu: row.submenu,
            })
            .collect()
    }

    nav.on_flatten(|items, expanded| {
        let out: Vec<MenuRow> = rules::flatten(&entries(&items), expanded.as_str())
            .into_iter()
            .map(|row| MenuRow {
                index: row.index,
                depth: row.depth,
                expanded: row.expanded,
                submenu: row.submenu,
            })
            .collect();
        slint::ModelRc::new(slint::VecModel::from(out))
    });
    nav.on_next_row(|items, rs, from, dir| {
        rules::next_row(&entries(&items), &rows(&rs), from, dir)
    });
    nav.on_row_of_id(|items, rs, id| rules::row_of_id(&entries(&items), &rows(&rs), id.as_str()));
    nav.on_first_child_row(|items, rs, parent| {
        rules::first_child_row(&entries(&items), &rows(&rs), parent)
    });
    nav.on_list_height(|items, rs, item_height, rule_height| {
        rules::list_height(&entries(&items), &rows(&rs), item_height, rule_height)
    });
}

pub fn press_special<C: slint::ComponentHandle>(ui: &C, key: Key) {
    let text: SharedString = key.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
    settle();
}

pub fn click_at<C: slint::ComponentHandle>(ui: &C, at: LogicalPosition) {
    ui.window().dispatch_event(WindowEvent::PointerPressed {
        position: at,
        button: PointerEventButton::Left,
    });
    ui.window().dispatch_event(WindowEvent::PointerReleased {
        position: at,
        button: PointerEventButton::Left,
    });
    settle();
}

pub fn dialog_focus_dismiss_and_confirm_with_real_events() {
    crate::support::init();

    // Open moves focus inside; Tab cycles through the stops and never reaches the page behind.
    let ui = DialogForm::new().expect("create the form");
    style::install_ui(&ui, |_| {});
    style::install_ui_strings(&ui, false);
    ui.show().expect("show the form");
    assert!(!ui.get_open(), "the dialog starts closed");

    ui.invoke_click_open();
    settle();
    assert!(ui.get_open(), "the trigger opens the dialog");
    assert_eq!(ui.get_opens(), 1, "opened fires once");
    assert!(!ui.get_trigger_focused(), "focus moved inside on open");
    assert!(
        ui.get_keys_focused(),
        "focus is on the first stop after open"
    );

    // Seven stops: the first stop, close, First, Second, Cancel, Save and the last stop. Two laps of Tab.
    let mut saw_end = false;
    for _ in 0..14 {
        press_special(&ui, Key::Tab);
        assert!(
            !ui.get_behind_focused(),
            "Tab never reaches the page behind"
        );
        saw_end |= ui.get_end_focused();
    }
    assert!(saw_end, "Tab reaches the last stop, then wraps");
    assert!(
        ui.get_keys_focused(),
        "after two laps focus is back on the first stop"
    );
    assert!(ui.get_open(), "Tab keeps the dialog open");

    // Shift+Tab on the first stop wraps to the last stop, and then walks backwards.
    press_special(&ui, Key::Backtab);
    assert!(
        ui.get_end_focused(),
        "Shift+Tab on the first stop wraps to the last"
    );
    assert!(
        !ui.get_behind_focused(),
        "Shift+Tab never reaches the page behind"
    );

    // Focus into First with a real Tab from the first stop, then Enter on it works.
    press_special(&ui, Key::Tab);
    press_special(&ui, Key::Tab);
    press_special(&ui, Key::Tab);
    press_special(&ui, Key::Return);
    assert_eq!(
        ui.get_first_clicks(),
        1,
        "Enter on the focused body control fires once"
    );

    // Escape closes, and focus returns to the opener.
    press_special(&ui, Key::Escape);
    assert!(!ui.get_open(), "Escape closes a dismissible dialog");
    assert_eq!(ui.get_closes(), 1, "closed fires once");
    assert!(
        ui.get_trigger_focused(),
        "focus returns to the opener on close"
    );

    // A scrim click closes a dismissible dialog, and the page behind takes no click.
    ui.invoke_click_open();
    settle();
    assert!(ui.get_open());
    click_at(&ui, LogicalPosition::new(20.0, 560.0));
    assert!(!ui.get_open(), "a scrim click closes a dismissible dialog");
    assert_eq!(
        ui.get_behind_clicks(),
        0,
        "the press did not reach the page behind"
    );
    assert_eq!(ui.get_closes(), 2);

    // A press on the panel does not close it.
    ui.invoke_click_open();
    settle();
    assert!(ui.get_open());
    click_at(&ui, LogicalPosition::new(400.0, 300.0));
    assert!(ui.get_open(), "a press on the panel does not close it");

    // A footer action reports its index; the dialog stays open until the caller closes it.
    click_labelled(&ui, "Save");
    settle();
    assert_eq!(ui.get_last_action(), 1, "Save reports index 1");
    assert!(
        ui.get_open(),
        "a footer action does not close the dialog by itself"
    );
    ui.invoke_close_dlg();
    settle();
    assert!(!ui.get_open(), "the caller closes the dialog from Rust");
    assert!(ui.get_trigger_focused(), "focus returns to the opener");

    // dismissible(false): Escape and a scrim click do nothing, and the close control is hidden; close() still closes.
    let locked = DialogForm::new().expect("create the locked form");
    style::install_ui(&locked, |_| {});
    style::install_ui_strings(&locked, false);
    locked.show().expect("show the locked form");
    locked.set_dismissible(false);
    locked.invoke_click_open();
    settle();
    assert!(locked.get_open());
    press_special(&locked, Key::Escape);
    assert!(
        locked.get_open(),
        "Escape does not close a non-dismissible dialog"
    );
    click_at(&locked, LogicalPosition::new(20.0, 560.0));
    assert!(
        locked.get_open(),
        "a scrim click does not close a non-dismissible dialog"
    );
    assert_eq!(locked.get_closes(), 0);
    locked.invoke_close_dlg();
    settle();
    assert!(
        !locked.get_open(),
        "close() closes even when not dismissible"
    );
    assert_eq!(locked.get_closes(), 1);

    // Confirm runs in the same process: the testing backend is installed once per process.
    confirm_dialog_fires_once_and_cancel_does_not_confirm();
    dialog_from_a_menu_reopens_after_a_scrim_click();
    app_menu_dialogs_reopen_after_closing();
    default_host_size_keeps_the_panel_in_the_window();
}

// The help-menu path: trigger, Popover row, Dialog, scrim click, and the same again. The second open must show the
// dialog, like the first.
fn dialog_from_a_menu_reopens_after_a_scrim_click() {
    let ui = MenuDialogForm::new().expect("create the menu form");
    style::install_ui(&ui, |_| {});
    style::install_ui_strings(&ui, false);
    ui.show().expect("show the menu form");
    let trigger = LogicalPosition::new(60.0, 35.0);
    let row = LogicalPosition::new(100.0, 90.0);
    let scrim = LogicalPosition::new(20.0, 560.0);
    for round in 1..=3 {
        click_at(&ui, trigger);
        assert!(
            ui.get_menu_open(),
            "round {round}: the trigger opens the menu"
        );
        click_at(&ui, row);
        assert_eq!(
            ui.get_row_clicks(),
            round,
            "round {round}: the row takes the click"
        );
        assert!(
            !ui.get_menu_open(),
            "round {round}: the row closes the menu"
        );
        assert!(ui.get_open(), "round {round}: the row opens the dialog");
        click_at(&ui, scrim);
        assert!(
            !ui.get_open(),
            "round {round}: a scrim click closes the dialog"
        );
    }
}

// A click on the centre of the element labelled `label`. ElementHandle reports popup elements relative to their popup, so
// `origin` is the popup's top left in the window (zero for the Dialog, which covers the window from its top left).
fn click_labelled_in<C: slint::ComponentHandle + 'static>(ui: &C, label: &str, origin: (f32, f32)) {
    let element = i_slint_backend_testing::ElementHandle::find_by_accessible_label(ui, label)
        .find(|e| e.size().width > 0.0)
        .unwrap_or_else(|| panic!("no element labelled {label}"));
    let (p, s) = (element.absolute_position(), element.size());
    click_at(
        ui,
        LogicalPosition::new(
            origin.0 + p.x + s.width / 2.0,
            origin.1 + p.y + s.height / 2.0,
        ),
    );
}

fn click_labelled<C: slint::ComponentHandle + 'static>(ui: &C, label: &str) {
    click_labelled_in(ui, label, (0.0, 0.0));
}

// A click on a row of the AppMenuDialogForm help menu. The Popover sits at x 936 (window width 1200 - 8 - 36 - 220) and
// its popup opens at the top bar's height (48). The panel's x inside the popup is the popup's shadow room.
fn click_menu_row(ui: &AppMenuDialogForm, label: &str) {
    let panel = i_slint_backend_testing::ElementHandle::find_by_accessible_label(ui, "Menu")
        .find(|e| e.size().width == 220.0)
        .expect("the open menu panel");
    click_labelled_in(ui, label, (936.0 - panel.absolute_position().x, 48.0));
}

// The Media help-menu shape (AppMenuDialogForm): the menu dialogs must open again after a scrim click or the close
// control, as many times as the user asks.
fn app_menu_dialogs_reopen_after_closing() {
    let ui = AppMenuDialogForm::new().expect("create the app menu form");
    style::install_ui(&ui, |_| {});
    style::install_ui_strings(&ui, false);
    wire_nav(&ui.global::<MenuNav>());
    ui.show().expect("show the app menu form");
    let scrim = LogicalPosition::new(20.0, 760.0);
    for round in 1..=3 {
        click_labelled(&ui, "Menu");
        assert!(
            ui.get_menu_open(),
            "round {round}: the trigger opens the menu"
        );
        click_menu_row(&ui, "About");
        assert!(!ui.get_menu_open(), "round {round}: About closes the menu");
        assert!(ui.get_about_open(), "round {round}: About opens");
        click_at(&ui, scrim);
        assert!(
            !ui.get_about_open(),
            "round {round}: a scrim click closes About"
        );
        click_labelled(&ui, "Menu");
        assert!(
            ui.get_menu_open(),
            "round {round}: the trigger opens the menu again"
        );
        click_menu_row(&ui, "Give Feedback");
        assert!(ui.get_feedback_open(), "round {round}: Give Feedback opens");
        click_labelled(&ui, "Close Give Feedback");
        assert!(
            !ui.get_feedback_open(),
            "round {round}: the close control closes Give Feedback"
        );
    }
}

// A Dialog with no host-width in a window that sets TooltipBounds: the default is the window size, so the panel is
// centred inside the window. (A 10000px default put it off screen.)
fn default_host_size_keeps_the_panel_in_the_window() {
    let ui = DefaultSizeForm::new().expect("create the default-size form");
    style::install_ui(&ui, |_| {});
    style::install_ui_strings(&ui, false);
    ui.show().expect("show the default-size form");
    ui.invoke_open_dlg();
    settle();
    assert!(ui.get_open(), "the dialog opens");
    assert!(
        ui.get_panel_inside(),
        "the panel lies inside the window when host-width is not passed"
    );
}

fn confirm_dialog_fires_once_and_cancel_does_not_confirm() {
    let ui = ConfirmForm::new().expect("create the confirm form");
    style::install_ui(&ui, |_| {});
    style::install_ui_strings(&ui, false);
    ui.show().expect("show the confirm form");

    // Confirm fires once and closes.
    ui.invoke_click_open();
    assert!(ui.get_open());
    ui.invoke_click_confirm();
    assert_eq!(ui.get_confirms(), 1, "confirm fires once");
    assert_eq!(ui.get_cancels(), 0, "confirm does not cancel");
    assert!(!ui.get_open(), "confirm closes the dialog");

    // Cancel fires cancelled once, never confirmed.
    ui.invoke_click_open();
    ui.invoke_click_cancel();
    assert_eq!(ui.get_cancels(), 1, "cancel fires once");
    assert_eq!(ui.get_confirms(), 1, "cancel does not confirm");
    assert!(!ui.get_open());

    // Escape is a cancel too, and fires it once (the close after a choice does not add one).
    ui.invoke_click_open();
    press_special(&ui, Key::Escape);
    assert_eq!(ui.get_cancels(), 2, "Escape cancels once");
    assert_eq!(ui.get_confirms(), 1);
}
