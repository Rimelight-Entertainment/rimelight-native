//! Admin > Users (SP.3e, U1..U4): the start date pickers, the edit dialog, the users table and the seat picker, on the real
//! window with results injected through the page's handle (no session).

use slint::{ComponentHandle as _, Model};
use space_area_admin::Reference;
use space_client::error::ClientError;
use space_page_kit::calendar::{self, Date};
use space_proto::people::{MailInbox, Page, Profile};
use space_ui::slint_ui::{AdminUsersState, app_shell};
use space_ui::theme::ThemeMode;

const USERS: &str = "/admin/users";
const ADA: &str = "f0000000-0000-4000-8000-000000000002";
const BEN: &str = "f0000000-0000-4000-8000-000000000003";

fn profile(id: &str, name: &str, start: Option<&str>) -> Profile {
    Profile {
        id: id.to_string(),
        email: format!("{}@example.com", name.to_lowercase().replace(' ', ".")),
        display_name: name.to_string(),
        preferred_name: None,
        pronouns: None,
        title: None,
        position_id: None,
        department_id: None,
        department_name: None,
        team_id: None,
        team_name: None,
        manager_id: None,
        location: None,
        timezone: None,
        work_phone: None,
        bio: None,
        skills: Vec::new(),
        start_date: start.map(str::to_string),
        avatar_url: None,
        is_active: true,
        roles: Vec::new(),
    }
}

/// The index of `date` in the 42-cell grid of its month (Sunday first).
fn cell_index(date: Date) -> i32 {
    calendar::month_grid(date.year, date.month, 0)
        .iter()
        .position(|cell| cell.date == date)
        .expect("the date is in its own month grid") as i32
}

pub fn users_start_date_picks_an_iso_date() {
    crate::support::init();
    let app = app_shell::build(USERS, ThemeMode::Light).expect("window builds");
    let state = app.ui.global::<AdminUsersState>();
    let generation = app.admin_users.generation();
    app.admin_users.deliver(
        generation,
        Ok(Some((
            Page {
                items: vec![profile(ADA, "Ada Lovelace", Some("2026-11-02"))],
                next_cursor: None,
            },
            Default::default(),
        ))),
    );

    // The add form: a picked day becomes the ISO start date, and the grid shows that month with 42 cells.
    state.set_add_open(true);
    state.set_add_start("2026-11-10".into());
    // Setting the start from the test does not run the month view's update, so a zero step redraws it on that month.
    state.invoke_add_month_step(0);
    assert_eq!(state.get_add_month_title(), "November 2026");
    assert_eq!(state.get_add_days().row_count(), 42);
    state.invoke_add_pick(cell_index(Date::new(2026, 11, 15).expect("a date")));
    assert_eq!(state.get_add_start(), "2026-11-15");
    // A day from the neighbouring month is not a pick.
    let outside = calendar::month_grid(2026, 11, 0)
        .iter()
        .position(|cell| !cell.in_month)
        .expect("a November grid has days from October or December") as i32;
    state.invoke_add_pick(outside);
    assert_eq!(state.get_add_start(), "2026-11-15");
    // Moving the month shows December; the chosen day stays set.
    state.invoke_add_month_step(1);
    assert_eq!(state.get_add_month_title(), "December 2026");
    assert_eq!(state.get_add_start(), "2026-11-15");

    // The detail panel: the person's start date is the chosen day, and a pick saves an ISO date.
    state.invoke_select(ADA.into());
    assert_eq!(state.get_d_start(), "2026-11-02");
    assert_eq!(state.get_d_month_title(), "November 2026");
    state.invoke_d_pick(cell_index(Date::new(2026, 11, 20).expect("a date")));
    assert_eq!(state.get_d_start(), "2026-11-20");
}

pub fn users_table_shows_one_row_per_person_with_seven_cells() {
    crate::support::init();
    let app = app_shell::build(USERS, ThemeMode::Light).expect("window builds");
    let state = app.ui.global::<AdminUsersState>();
    let generation = app.admin_users.generation();
    let mut ada = profile(ADA, "Ada Lovelace", None);
    ada.roles = vec!["admin".to_string(), "hr".to_string()];
    app.admin_users.deliver(
        generation,
        Ok(Some((
            Page {
                items: vec![ada, profile(BEN, "Ben Ito", None)],
                next_cursor: None,
            },
            Default::default(),
        ))),
    );
    // The page's rows carry the seven table columns: name, email, position, department, team, status and roles.
    let rows = state.get_rows();
    assert_eq!(rows.row_count(), 2);
    let first = rows.row_data(0).expect("row 0");
    let cells = [
        first.name.to_string(),
        first.email.to_string(),
        first.title.to_string(),
        first.department.to_string(),
        first.team.to_string(),
        first.status.to_string(),
        first.roles.to_string(),
    ];
    assert_eq!(
        cells,
        [
            "Ada Lovelace",
            "ada.lovelace@example.com",
            "",
            "",
            "",
            "Active",
            "Admin, HR",
        ]
    );
}

pub fn users_edit_opens_a_modal_for_the_picked_person() {
    crate::support::init();
    let app = app_shell::build(USERS, ThemeMode::Light).expect("window builds");
    let state = app.ui.global::<AdminUsersState>();
    let generation = app.admin_users.generation();
    app.admin_users.deliver(
        generation,
        Ok(Some((
            Page {
                items: vec![profile(ADA, "Ada Lovelace", None)],
                next_cursor: None,
            },
            Default::default(),
        ))),
    );
    // Picking a row opens the modal for that person; the list keeps its row. Closing clears the open state.
    assert!(!state.get_detail_open());
    state.invoke_select(ADA.into());
    assert!(state.get_detail_open());
    assert_eq!(state.get_detail_name(), "Ada Lovelace");
    assert_eq!(state.get_rows().row_count(), 1);
    state.set_detail_open(false);
    assert!(!state.get_detail_open());
}

const ADA_INBOX: &str = "a1000000-0000-4000-8000-000000000002";
const SUPPORT_INBOX: &str = "a1000000-0000-4000-8000-000000000003";
const SALES_INBOX: &str = "a1000000-0000-4000-8000-000000000004";

fn mail_inbox(
    id: &str,
    address: &str,
    kind: &str,
    user: Option<&str>,
    archived: bool,
) -> MailInbox {
    MailInbox {
        id: id.to_string(),
        address: address.to_string(),
        display_name: "Inbox".to_string(),
        kind: kind.to_string(),
        user_id: user.map(str::to_string),
        user_name: None,
        team_ids: Vec::new(),
        archived_at: archived.then(|| "2026-01-01T00:00:00Z".to_string()),
    }
}

pub fn users_delete_offers_the_other_active_inboxes_as_the_forward() {
    crate::support::init();
    let app = app_shell::build(USERS, ThemeMode::Light).expect("window builds");
    let state = app.ui.global::<AdminUsersState>();
    let generation = app.admin_users.generation();
    app.admin_users.deliver(
        generation,
        Ok(Some((
            Page {
                items: vec![profile(ADA, "Ada Lovelace", None)],
                next_cursor: None,
            },
            Reference {
                is_admin: true,
                ..Default::default()
            },
        ))),
    );
    state.invoke_select(ADA.into());
    // Delete opens the dialog with the mail inboxes still loading.
    state.invoke_delete_request();
    assert!(state.get_delete_open());
    assert!(state.get_delete_loading());
    let request = app
        .admin_users
        .delete_generation()
        .expect("the dialog's request");
    app.admin_users.deliver_delete_inboxes(
        request,
        Ok(vec![
            mail_inbox(ADA_INBOX, "ada@rimelight.com", "user", Some(ADA), false),
            mail_inbox(
                SUPPORT_INBOX,
                "support@rimelight.com",
                "shared",
                None,
                false,
            ),
        ]),
    );
    // Ada has an active inbox, so the picker lists the other active inbox only.
    assert!(!state.get_delete_loading());
    assert!(state.get_delete_needs_forward());
    assert!(!state.get_delete_no_target());
    assert_eq!(state.get_delete_options().row_count(), 1);
    assert_eq!(
        state
            .get_delete_options()
            .row_data(0)
            .expect("option 0")
            .value
            .as_str(),
        SUPPORT_INBOX
    );
}

pub fn users_delete_with_no_other_inbox_asks_for_a_shared_inbox_first() {
    crate::support::init();
    let app = app_shell::build(USERS, ThemeMode::Light).expect("window builds");
    let state = app.ui.global::<AdminUsersState>();
    let generation = app.admin_users.generation();
    app.admin_users.deliver(
        generation,
        Ok(Some((
            Page {
                items: vec![profile(ADA, "Ada Lovelace", None)],
                next_cursor: None,
            },
            Reference {
                is_admin: true,
                ..Default::default()
            },
        ))),
    );
    state.invoke_select(ADA.into());
    state.invoke_delete_request();
    let request = app
        .admin_users
        .delete_generation()
        .expect("the dialog's request");
    // The only other inbox is archived, so there is no target: the dialog says so and offers no picker.
    app.admin_users.deliver_delete_inboxes(
        request,
        Ok(vec![
            mail_inbox(ADA_INBOX, "ada@rimelight.com", "user", Some(ADA), false),
            mail_inbox(SALES_INBOX, "sales@rimelight.com", "shared", None, true),
        ]),
    );
    assert!(state.get_delete_no_target());
    assert!(!state.get_delete_needs_forward());
    assert_eq!(state.get_delete_options().row_count(), 0);
}

pub fn users_delete_without_an_active_inbox_needs_no_forward() {
    crate::support::init();
    let app = app_shell::build(USERS, ThemeMode::Light).expect("window builds");
    let state = app.ui.global::<AdminUsersState>();
    let generation = app.admin_users.generation();
    app.admin_users.deliver(
        generation,
        Ok(Some((
            Page {
                items: vec![profile(ADA, "Ada Lovelace", None)],
                next_cursor: None,
            },
            Reference {
                is_admin: true,
                ..Default::default()
            },
        ))),
    );
    state.invoke_select(ADA.into());
    state.invoke_delete_request();
    let request = app
        .admin_users
        .delete_generation()
        .expect("the dialog's request");
    // Her own inbox is archived: nothing is forwarded and no id is sent, so the dialog offers no picker and no block.
    app.admin_users.deliver_delete_inboxes(
        request,
        Ok(vec![mail_inbox(
            ADA_INBOX,
            "ada@rimelight.com",
            "user",
            Some(ADA),
            true,
        )]),
    );
    assert!(!state.get_delete_loading());
    assert!(!state.get_delete_needs_forward());
    assert!(!state.get_delete_no_target());
    assert_eq!(state.get_delete_load_error(), "");
}

pub fn users_delete_load_failure_is_shown_with_retry() {
    crate::support::init();
    let app = app_shell::build(USERS, ThemeMode::Light).expect("window builds");
    let state = app.ui.global::<AdminUsersState>();
    let generation = app.admin_users.generation();
    app.admin_users.deliver(
        generation,
        Ok(Some((
            Page {
                items: vec![profile(ADA, "Ada Lovelace", None)],
                next_cursor: None,
            },
            Reference {
                is_admin: true,
                ..Default::default()
            },
        ))),
    );
    state.invoke_select(ADA.into());
    state.invoke_delete_request();
    let request = app
        .admin_users
        .delete_generation()
        .expect("the dialog's request");
    app.admin_users
        .deliver_delete_inboxes(request, Err(ClientError::Network("refused".to_string())));
    // The error is shown and Delete stays disabled (the dialog enables it only with no load error).
    assert!(!state.get_delete_loading());
    assert_ne!(state.get_delete_load_error(), "");
    assert!(!state.get_delete_needs_forward());
}

pub fn users_delete_stale_replies_are_dropped() {
    crate::support::init();
    let app = app_shell::build(USERS, ThemeMode::Light).expect("window builds");
    let state = app.ui.global::<AdminUsersState>();
    let generation = app.admin_users.generation();
    app.admin_users.deliver(
        generation,
        Ok(Some((
            Page {
                items: vec![profile(ADA, "Ada Lovelace", None)],
                next_cursor: None,
            },
            Reference {
                is_admin: true,
                ..Default::default()
            },
        ))),
    );
    let forwardable = || {
        vec![
            mail_inbox(ADA_INBOX, "ada@rimelight.com", "user", Some(ADA), false),
            mail_inbox(
                SUPPORT_INBOX,
                "support@rimelight.com",
                "shared",
                None,
                false,
            ),
        ]
    };
    state.invoke_select(ADA.into());
    state.invoke_delete_request();
    let first = app
        .admin_users
        .delete_generation()
        .expect("the first request");

    // The dialog closes: its late reply is dropped.
    state.set_delete_open(false);
    state.invoke_delete_closed();
    assert_eq!(app.admin_users.delete_generation(), None);
    app.admin_users
        .deliver_delete_inboxes(first, Ok(forwardable()));
    assert!(
        !state.get_delete_needs_forward(),
        "a reply for a closed dialog is dropped"
    );
    assert!(
        state.get_delete_loading(),
        "nothing was applied to the closed dialog"
    );

    // The dialog is opened again: the first request's reply does not apply to the second.
    state.invoke_delete_request();
    let second = app
        .admin_users
        .delete_generation()
        .expect("the second request");
    assert_ne!(first, second);
    app.admin_users
        .deliver_delete_inboxes(first, Ok(forwardable()));
    assert!(
        !state.get_delete_needs_forward(),
        "a reply for a replaced dialog is dropped"
    );
    app.admin_users
        .deliver_delete_inboxes(second, Ok(forwardable()));
    assert!(state.get_delete_needs_forward());
}

pub fn users_delete_retry_drops_the_earlier_reply() {
    crate::support::init();
    let app = app_shell::build(USERS, ThemeMode::Light).expect("window builds");
    let state = app.ui.global::<AdminUsersState>();
    let generation = app.admin_users.generation();
    app.admin_users.deliver(
        generation,
        Ok(Some((
            Page {
                items: vec![profile(ADA, "Ada Lovelace", None)],
                next_cursor: None,
            },
            Reference {
                is_admin: true,
                ..Default::default()
            },
        ))),
    );
    state.invoke_select(ADA.into());
    state.invoke_delete_request();
    let first = app
        .admin_users
        .delete_generation()
        .expect("the first request");
    // Retry sends a new load. The first load's late failure is dropped: the dialog is still loading.
    state.invoke_delete_retry();
    let second = app.admin_users.delete_generation().expect("the retry");
    assert_ne!(first, second);
    app.admin_users
        .deliver_delete_inboxes(first, Err(ClientError::Network("refused".to_string())));
    assert!(state.get_delete_loading());
    assert_eq!(state.get_delete_load_error(), "");
    app.admin_users.deliver_delete_inboxes(
        second,
        Ok(vec![mail_inbox(
            SUPPORT_INBOX,
            "support@rimelight.com",
            "shared",
            None,
            false,
        )]),
    );
    assert!(!state.get_delete_loading());
    assert!(
        !state.get_delete_needs_forward(),
        "Ada has no active inbox of her own"
    );
}
