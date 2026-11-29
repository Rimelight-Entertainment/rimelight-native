//! Admin > Mail domains and routing (`/admin/mail`): the shared inboxes with the teams that read each one, and the aliases
//! that deliver into an inbox. Admins manage the addresses here and never read mail. Only admins see the page: the load asks
//! `GET /v1/me/profile` first and shows "You need the admin role" otherwise. The data is `GET /v1/admin/mail/inboxes`,
//! `GET /v1/admin/mail/aliases` and `GET /v1/teams`, on the page data pattern (`space_page_kit::page_data`).
//!
//! Each write takes a write number, and a result for an older write is dropped. A user's own inbox offers only its display
//! name: the API refuses its teams and its archiving. The markup is `ui/mail.slint`.
//!
//! Plain Rust. The window side is [`MailWindow`], which `wire_admin!` implements for the generated window.

use std::sync::{Arc, Mutex};

use rimelight_ui_kit::toast::{self, Tone};
use slint::Weak;
use space_client::error::ClientError;
use space_page_kit::load::LoadState;
use space_page_kit::lock::lock;
use space_page_kit::page_data::{self, DataCell, DataSource};
use space_page_kit::picker::{Choice, choice};
use space_proto::people::{
    MailAlias, MailAliasCreate, MailInbox, MailInboxCreate, MailInboxUpdate, PersonProfile,
    ROLE_ADMIN, Team,
};

/// The domain every inbox and alias address is on. The server checks the same.
pub const COMPANY_MAIL_DOMAIN: &str = "rimelight.com";

/// Whether the caller may open the page: admin only (the API enforces it on every route).
fn is_admin(me: &PersonProfile) -> bool {
    me.profile.roles.iter().any(|role| role == ROLE_ADMIN)
}

/// What a full load brings back: the inboxes, the aliases and the teams. `None` when the caller is not an admin.
#[derive(Debug, Clone, Default)]
pub struct MailData {
    pub inboxes: Vec<MailInbox>,
    pub aliases: Vec<MailAlias>,
    pub teams: Vec<Team>,
}

/// The result of a full load.
pub type Loaded = Option<MailData>;

/// The dialogs of the page. One is open at a time.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MailDialog {
    #[default]
    None,
    CreateInbox,
    EditInbox,
    CreateAlias,
    EditAlias,
}

/// One inbox row as the window draws it. `summary` is the kind, display name, owner or teams, and status.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InboxRowView {
    pub id: String,
    pub address: String,
    pub summary: String,
    pub archived: bool,
}

/// One alias row as the window draws it: the alias address and the address of the inbox it delivers into.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AliasRowView {
    pub id: String,
    pub address: String,
    pub target: String,
}

/// A team checkbox of the inbox dialogs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TeamPick {
    pub id: String,
    pub name: String,
    pub on: bool,
}

/// What an open dialog shows: its fields as they start, and what kind of inbox it edits.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FormView {
    pub address: String,
    pub name: String,
    pub target: String,
    /// True for a shared inbox: it has teams and can be archived. A user's inbox has neither.
    pub shared: bool,
    pub archived: bool,
    /// The owner of a user's inbox, shown as text.
    pub owner: String,
}

/// The dialog's typed fields, as the user has them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MailForm {
    pub address: String,
    pub name: String,
    pub target: String,
}

/// The window side of the mail page. `wire_admin!` implements it for the generated window.
pub trait MailWindow: slint::ComponentHandle + 'static {
    fn show_state(&self, state: LoadState);
    fn show_denied(&self, denied: bool);
    fn show_error(&self, text: &str);
    fn show_inboxes(&self, rows: Vec<InboxRowView>);
    fn show_aliases(&self, rows: Vec<AliasRowView>);
    /// The active inboxes an alias can deliver into.
    fn show_targets(&self, targets: Vec<Choice>);
    fn show_team_picks(&self, teams: Vec<TeamPick>);
    fn show_saving(&self, on: bool);
    fn show_form(&self, form: FormView);
    fn show_dialog_error(&self, text: &str);
    fn show_dialog(&self, dialog: MailDialog);
    /// The dialog's typed fields.
    fn form(&self) -> MailForm;
    fn on_opened(&self, f: impl Fn() + 'static);
    fn on_retry(&self, f: impl Fn() + 'static);
    fn on_new_inbox(&self, f: impl Fn() + 'static);
    fn on_pick_inbox(&self, f: impl Fn(String) + 'static);
    fn on_new_alias(&self, f: impl Fn() + 'static);
    fn on_pick_alias(&self, f: impl Fn(String) + 'static);
    fn on_submit(&self, f: impl Fn() + 'static);
    fn on_archive(&self, f: impl Fn(bool) + 'static);
    fn on_toggle_team(&self, f: impl Fn(String) + 'static);
    fn on_delete_alias(&self, f: impl Fn() + 'static);
    fn on_dialog_closed(&self, f: impl Fn() + 'static);
}

/// The page's request state. Behind a `Mutex`, because a worker's result reads and writes it.
#[derive(Default)]
struct Shared {
    /// Bumped by each load. A load's result for an older number is dropped.
    generation: u64,
    /// Bumped by each write. A write's result for an older number is dropped.
    writes: u64,
    loading: bool,
    /// True while a write is on its way (the dialog's buttons show loading).
    saving: bool,
    error: Option<String>,
    denied: bool,
    inboxes: Vec<MailInbox>,
    aliases: Vec<MailAlias>,
    teams: Vec<Team>,
    dialog: MailDialog,
    selected_inbox: Option<String>,
    selected_alias: Option<String>,
    /// The team ids checked in the inbox dialog.
    team_picks: Vec<String>,
}

/// What a request needs to reach the window and the session. Cloned into each worker's callbacks.
struct Hub<W: MailWindow> {
    ui: Weak<W>,
    shared: Arc<Mutex<Shared>>,
    source: Option<Arc<DataSource>>,
}

impl<W: MailWindow> Clone for Hub<W> {
    fn clone(&self) -> Self {
        Self {
            ui: self.ui.clone(),
            shared: self.shared.clone(),
            source: self.source.clone(),
        }
    }
}

/// The mail page: its state and the window it draws in. Built by [`wire`]. Clones share the state.
pub struct Page<W: MailWindow> {
    ui: Weak<W>,
    data: DataCell,
    shared: Arc<Mutex<Shared>>,
}

impl<W: MailWindow> Clone for Page<W> {
    fn clone(&self) -> Self {
        Self {
            ui: self.ui.clone(),
            data: self.data.clone(),
            shared: self.shared.clone(),
        }
    }
}

/// Wires the page's callbacks on the window. `data` is the slot the session driver fills; until it is set, requests do nothing.
pub fn wire<W: MailWindow>(ui: &W, data: DataCell) -> Page<W> {
    let page = Page {
        ui: ui.as_weak(),
        data,
        shared: Arc::new(Mutex::new(Shared::default())),
    };

    let target = page.clone();
    ui.on_opened(move || target.load());

    let target = page.clone();
    ui.on_retry(move || target.load());

    let target = page.clone();
    ui.on_new_inbox(move || target.new_inbox());

    let target = page.clone();
    ui.on_pick_inbox(move |id| target.pick_inbox(&id));

    let target = page.clone();
    ui.on_new_alias(move || target.new_alias());

    let target = page.clone();
    ui.on_pick_alias(move |id| target.pick_alias(&id));

    let target = page.clone();
    ui.on_submit(move || target.submit());

    let target = page.clone();
    ui.on_archive(move |archive| target.archive(archive));

    let target = page.clone();
    ui.on_toggle_team(move |id| target.toggle_team(&id));

    let target = page.clone();
    ui.on_delete_alias(move || target.delete_alias());

    let target = page.clone();
    ui.on_dialog_closed(move || target.dialog_closed());

    page
}

impl<W: MailWindow> Page<W> {
    fn hub(&self) -> Hub<W> {
        Hub {
            ui: self.ui.clone(),
            shared: self.shared.clone(),
            source: self.data.borrow().clone(),
        }
    }

    /// Loads the inboxes, the aliases and the teams, and the caller's role. Every load starts from the loading state.
    fn load(&self) {
        let Some(ui) = self.ui.upgrade() else {
            return;
        };
        let generation = {
            let mut s = lock(&self.shared);
            s.generation += 1;
            s.loading = true;
            s.error = None;
            draw(&ui, &s);
            s.generation
        };
        let hub = self.hub();
        let Some(source) = hub.source.clone() else {
            return;
        };
        let done = hub.clone();
        source.fetch(
            &hub.ui,
            move |api, token| async move {
                let me = api.my_profile(&token).await?;
                if !is_admin(&me) {
                    return Ok(None);
                }
                let inboxes = api.admin_mail_inboxes(&token).await?;
                let aliases = api.admin_mail_aliases(&token).await?;
                let teams = api.teams(&token).await?;
                Ok(Some(MailData {
                    inboxes,
                    aliases,
                    teams,
                }))
            },
            move |ui, result| apply_load(ui, &done, generation, result),
        );
    }

    /// Opens the "New shared inbox" dialog with empty fields.
    fn new_inbox(&self) {
        let Some(ui) = self.ui.upgrade() else {
            return;
        };
        let picks = {
            let mut s = lock(&self.shared);
            s.dialog = MailDialog::CreateInbox;
            s.selected_inbox = None;
            s.selected_alias = None;
            s.team_picks.clear();
            team_picks(&s)
        };
        ui.show_form(FormView {
            ..FormView::default()
        });
        ui.show_team_picks(picks);
        ui.show_dialog_error("");
        ui.show_dialog(MailDialog::CreateInbox);
    }

    /// Opens an inbox's dialog. A user's inbox shows its name only; a shared inbox also shows its teams and archiving.
    fn pick_inbox(&self, id: &str) {
        let Some(ui) = self.ui.upgrade() else {
            return;
        };
        let (form, picks) = {
            let mut s = lock(&self.shared);
            let Some(inbox) = s.inboxes.iter().find(|i| i.id == id).cloned() else {
                return;
            };
            let shared = inbox.kind == "shared";
            s.dialog = MailDialog::EditInbox;
            s.selected_inbox = Some(inbox.id.clone());
            s.selected_alias = None;
            s.team_picks = if shared {
                inbox.team_ids.clone()
            } else {
                Vec::new()
            };
            let form = FormView {
                address: inbox.address.clone(),
                name: inbox.display_name.clone(),
                target: String::new(),
                shared,
                archived: inbox.archived_at.is_some(),
                owner: inbox.user_name.clone().unwrap_or_default(),
            };
            (form, team_picks(&s))
        };
        ui.show_form(form);
        ui.show_team_picks(picks);
        ui.show_dialog_error("");
        ui.show_dialog(MailDialog::EditInbox);
    }

    /// Opens the "New alias" dialog with empty fields.
    fn new_alias(&self) {
        let Some(ui) = self.ui.upgrade() else {
            return;
        };
        {
            let mut s = lock(&self.shared);
            s.dialog = MailDialog::CreateAlias;
            s.selected_inbox = None;
            s.selected_alias = None;
            s.team_picks.clear();
        }
        ui.show_form(FormView {
            ..FormView::default()
        });
        ui.show_dialog_error("");
        ui.show_dialog(MailDialog::CreateAlias);
    }

    /// Opens an alias's dialog: its target can change, and it can be deleted.
    fn pick_alias(&self, id: &str) {
        let Some(ui) = self.ui.upgrade() else {
            return;
        };
        let form = {
            let mut s = lock(&self.shared);
            let Some(alias) = s.aliases.iter().find(|a| a.id == id).cloned() else {
                return;
            };
            s.dialog = MailDialog::EditAlias;
            s.selected_alias = Some(alias.id.clone());
            s.selected_inbox = None;
            s.team_picks.clear();
            FormView {
                address: alias.address.clone(),
                target: alias.inbox_id.clone(),
                ..FormView::default()
            }
        };
        ui.show_form(form);
        ui.show_dialog_error("");
        ui.show_dialog(MailDialog::EditAlias);
    }

    /// Saves the open dialog: creates the inbox or alias, or saves the inbox's name and teams, or moves the alias. The
    /// fields are checked here first; the server checks the rest, and its error shows in the dialog.
    fn submit(&self) {
        let Some(ui) = self.ui.upgrade() else {
            return;
        };
        let form = ui.form();
        let (dialog, inbox_id, alias_id, teams, shared) = {
            let s = lock(&self.shared);
            let shared = s
                .selected_inbox
                .as_ref()
                .and_then(|id| s.inboxes.iter().find(|i| &i.id == id))
                .is_some_and(|i| i.kind == "shared");
            (
                s.dialog,
                s.selected_inbox.clone(),
                s.selected_alias.clone(),
                s.team_picks.clone(),
                shared,
            )
        };
        let hub = self.hub();
        let name = form.name.trim().to_string();
        let target = form.target.trim().to_lowercase();
        match dialog {
            MailDialog::None => (),
            MailDialog::CreateInbox => {
                if let Some(problem) = address_problem(&form.address) {
                    ui.show_dialog_error(problem);
                    return;
                }
                if name.is_empty() {
                    ui.show_dialog_error("Enter a display name.");
                    return;
                }
                let body = MailInboxCreate {
                    address: form.address.trim().to_lowercase(),
                    display_name: name,
                    team_ids: teams,
                };
                ui.show_dialog_error("");
                let write = begin_write(&hub);
                let Some(source) = hub.source.clone() else {
                    return;
                };
                let done = hub.clone();
                source.fetch(
                    &hub.ui,
                    move |api, token| async move { api.admin_create_mail_inbox(&token, &body).await },
                    move |ui, result| apply_inbox(ui, &done, write, result),
                );
            }
            MailDialog::EditInbox => {
                let Some(id) = inbox_id else {
                    return;
                };
                if name.is_empty() {
                    ui.show_dialog_error("Enter a display name.");
                    return;
                }
                let body = MailInboxUpdate {
                    display_name: Some(name),
                    archived: None,
                    // Only a shared inbox has teams; the server refuses them on a user's inbox.
                    team_ids: if shared { Some(teams) } else { None },
                };
                ui.show_dialog_error("");
                let write = begin_write(&hub);
                let Some(source) = hub.source.clone() else {
                    return;
                };
                let done = hub.clone();
                source.fetch(
                    &hub.ui,
                    move |api, token| async move {
                        api.admin_update_mail_inbox(&token, &id, &body).await
                    },
                    move |ui, result| apply_inbox(ui, &done, write, result),
                );
            }
            MailDialog::CreateAlias => {
                if let Some(problem) = address_problem(&form.address) {
                    ui.show_dialog_error(problem);
                    return;
                }
                if target.is_empty() {
                    ui.show_dialog_error("Choose the inbox the alias delivers to.");
                    return;
                }
                let body = MailAliasCreate {
                    address: form.address.trim().to_lowercase(),
                    inbox_id: target,
                };
                ui.show_dialog_error("");
                let write = begin_write(&hub);
                let Some(source) = hub.source.clone() else {
                    return;
                };
                let done = hub.clone();
                source.fetch(
                    &hub.ui,
                    move |api, token| async move { api.admin_create_mail_alias(&token, &body).await },
                    move |ui, result| apply_alias(ui, &done, write, result),
                );
            }
            MailDialog::EditAlias => {
                let Some(id) = alias_id else {
                    return;
                };
                if target.is_empty() {
                    ui.show_dialog_error("Choose the inbox the alias delivers to.");
                    return;
                }
                ui.show_dialog_error("");
                let write = begin_write(&hub);
                let Some(source) = hub.source.clone() else {
                    return;
                };
                let done = hub.clone();
                source.fetch(
                    &hub.ui,
                    move |api, token| async move {
                        api.admin_move_mail_alias(&token, &id, &target).await
                    },
                    move |ui, result| apply_alias(ui, &done, write, result),
                );
            }
        }
    }

    /// Archives (or unarchives) the selected shared inbox. A user's inbox is never offered this.
    fn archive(&self, archive: bool) {
        let Some(ui) = self.ui.upgrade() else {
            return;
        };
        let Some(id) = ({
            let s = lock(&self.shared);
            s.selected_inbox
                .clone()
                .filter(|id| s.inboxes.iter().any(|i| &i.id == id && i.kind == "shared"))
        }) else {
            return;
        };
        ui.show_dialog_error("");
        let hub = self.hub();
        let write = begin_write(&hub);
        let Some(source) = hub.source.clone() else {
            return;
        };
        let done = hub.clone();
        let body = MailInboxUpdate {
            archived: Some(archive),
            ..MailInboxUpdate::default()
        };
        source.fetch(
            &hub.ui,
            move |api, token| async move { api.admin_update_mail_inbox(&token, &id, &body).await },
            move |ui, result| apply_inbox(ui, &done, write, result),
        );
    }

    /// Checks or unchecks a team in the inbox dialog.
    fn toggle_team(&self, id: &str) {
        let Some(ui) = self.ui.upgrade() else {
            return;
        };
        let picks = {
            let mut s = lock(&self.shared);
            match s.team_picks.iter().position(|t| t == id) {
                Some(index) => {
                    s.team_picks.remove(index);
                }
                None => s.team_picks.push(id.to_string()),
            }
            team_picks(&s)
        };
        ui.show_team_picks(picks);
    }

    /// Deletes the selected alias (the window asks first). The dialog closes when it succeeds.
    fn delete_alias(&self) {
        let Some(ui) = self.ui.upgrade() else {
            return;
        };
        let Some(id) = lock(&self.shared).selected_alias.clone() else {
            return;
        };
        ui.show_dialog_error("");
        let hub = self.hub();
        let write = begin_write(&hub);
        let Some(source) = hub.source.clone() else {
            return;
        };
        let done = hub.clone();
        let alias = id.clone();
        source.fetch(
            &hub.ui,
            move |api, token| async move { api.admin_delete_mail_alias(&token, &id).await },
            move |ui, result| apply_alias_delete(ui, &done, write, &alias, result),
        );
    }

    /// The dialog closed (by its controls, Escape or a scrim click). Its selection is cleared.
    fn dialog_closed(&self) {
        let mut s = lock(&self.shared);
        s.dialog = MailDialog::None;
        s.selected_inbox = None;
        s.selected_alias = None;
        s.team_picks.clear();
    }
}

/// Starts a write: its number, and the dialog's buttons show saving until its result comes back.
fn begin_write<W: MailWindow>(hub: &Hub<W>) -> u64 {
    let write = {
        let mut s = lock(&hub.shared);
        s.writes += 1;
        s.saving = true;
        s.writes
    };
    if let Some(ui) = hub.ui.upgrade() {
        ui.show_saving(true);
    }
    write
}

/// Keeps a load's result if it is the latest, then draws the page.
fn apply_load<W: MailWindow>(
    ui: &W,
    hub: &Hub<W>,
    generation: u64,
    result: Result<Loaded, ClientError>,
) {
    let mut s = lock(&hub.shared);
    if s.generation != generation {
        return;
    }
    s.loading = false;
    match result {
        Ok(None) => {
            s.denied = true;
            s.inboxes.clear();
            s.aliases.clear();
            s.error = None;
        }
        Ok(Some(data)) => {
            s.denied = false;
            s.error = None;
            s.inboxes = data.inboxes;
            s.aliases = data.aliases;
            s.teams = data.teams;
        }
        Err(error) => {
            s.error = Some(page_data::error_text(&error));
        }
    }
    draw(ui, &s);
}

/// Keeps an inbox write's result if it is the latest write. The inbox replaces its row (or is added), and the dialog
/// closes. An error shows in the dialog, which keeps what was typed.
fn apply_inbox<W: MailWindow>(
    ui: &W,
    hub: &Hub<W>,
    write: u64,
    result: Result<MailInbox, ClientError>,
) {
    let mut s = lock(&hub.shared);
    if s.writes != write {
        return;
    }
    s.saving = false;
    match result {
        Ok(inbox) => {
            let message = format!("Saved {}.", inbox.address);
            match s.inboxes.iter_mut().find(|i| i.id == inbox.id) {
                Some(slot) => *slot = inbox,
                None => s.inboxes.push(inbox),
            }
            s.dialog = MailDialog::None;
            s.selected_inbox = None;
            s.team_picks.clear();
            draw(ui, &s);
            // The lock is released before the dialog closes: its closed callback takes it.
            drop(s);
            toast::announce(Tone::Success, message);
            ui.show_dialog(MailDialog::None);
        }
        Err(error) => {
            let text = page_data::error_text(&error);
            drop(s);
            ui.show_saving(false);
            ui.show_dialog_error(&text);
        }
    }
}

/// Keeps an alias write's result if it is the latest write. The alias replaces its row (or is added), and the dialog closes.
fn apply_alias<W: MailWindow>(
    ui: &W,
    hub: &Hub<W>,
    write: u64,
    result: Result<MailAlias, ClientError>,
) {
    let mut s = lock(&hub.shared);
    if s.writes != write {
        return;
    }
    s.saving = false;
    match result {
        Ok(alias) => {
            let message = format!("Saved {}.", alias.address);
            match s.aliases.iter_mut().find(|a| a.id == alias.id) {
                Some(slot) => *slot = alias,
                None => s.aliases.push(alias),
            }
            s.dialog = MailDialog::None;
            s.selected_alias = None;
            draw(ui, &s);
            drop(s);
            toast::announce(Tone::Success, message);
            ui.show_dialog(MailDialog::None);
        }
        Err(error) => {
            let text = page_data::error_text(&error);
            drop(s);
            ui.show_saving(false);
            ui.show_dialog_error(&text);
        }
    }
}

/// Keeps an alias delete's result if it is the latest write. The alias leaves the list and the dialog closes.
fn apply_alias_delete<W: MailWindow>(
    ui: &W,
    hub: &Hub<W>,
    write: u64,
    alias_id: &str,
    result: Result<(), ClientError>,
) {
    let mut s = lock(&hub.shared);
    if s.writes != write {
        return;
    }
    s.saving = false;
    match result {
        Ok(()) => {
            s.aliases.retain(|a| a.id != alias_id);
            s.dialog = MailDialog::None;
            s.selected_alias = None;
            draw(ui, &s);
            drop(s);
            toast::announce(Tone::Success, "Deleted the alias.");
            ui.show_dialog(MailDialog::None);
        }
        Err(error) => {
            let text = page_data::error_text(&error);
            drop(s);
            ui.show_saving(false);
            ui.show_dialog_error(&text);
        }
    }
}

/// Draws the page from the request state: the state line, both lists, the targets and the team checkboxes.
fn draw<W: MailWindow>(ui: &W, s: &Shared) {
    ui.show_denied(s.denied);
    let state = if s.denied {
        LoadState::Loaded
    } else if s.loading {
        LoadState::Loading
    } else if s.error.is_some() {
        LoadState::Error
    } else {
        LoadState::Loaded
    };
    ui.show_state(state);
    ui.show_error(s.error.as_deref().unwrap_or_default());
    ui.show_saving(s.saving);
    ui.show_inboxes(inbox_rows(s));
    ui.show_aliases(alias_rows(s));
    ui.show_targets(target_choices(s));
    ui.show_team_picks(team_picks(s));
}

/// The inboxes, by address, as rows.
fn inbox_rows(s: &Shared) -> Vec<InboxRowView> {
    let mut inboxes: Vec<&MailInbox> = s.inboxes.iter().collect();
    inboxes.sort_by(|a, b| a.address.cmp(&b.address));
    inboxes
        .into_iter()
        .map(|inbox| InboxRowView {
            id: inbox.id.clone(),
            address: inbox.address.clone(),
            summary: inbox_summary(inbox, &s.teams),
            archived: inbox.archived_at.is_some(),
        })
        .collect()
}

/// The aliases, by address, as rows.
fn alias_rows(s: &Shared) -> Vec<AliasRowView> {
    let mut aliases: Vec<&MailAlias> = s.aliases.iter().collect();
    aliases.sort_by(|a, b| a.address.cmp(&b.address));
    aliases
        .into_iter()
        .map(|alias| AliasRowView {
            id: alias.id.clone(),
            address: alias.address.clone(),
            target: alias.inbox_address.clone(),
        })
        .collect()
}

/// The active inboxes, by address, as alias targets. An archived inbox takes no new alias.
fn target_choices(s: &Shared) -> Vec<Choice> {
    let mut active: Vec<&MailInbox> = s
        .inboxes
        .iter()
        .filter(|i| i.archived_at.is_none())
        .collect();
    active.sort_by(|a, b| a.address.cmp(&b.address));
    active
        .into_iter()
        .map(|i| choice(&i.id, &i.address))
        .collect()
}

/// Every team as a checkbox, checked when the inbox dialog has it picked.
fn team_picks(s: &Shared) -> Vec<TeamPick> {
    s.teams
        .iter()
        .map(|team| TeamPick {
            id: team.id.clone(),
            name: team.name.clone(),
            on: s.team_picks.contains(&team.id),
        })
        .collect()
}

/// An inbox's row summary: its kind, its display name, its owner (a person's name, or the teams that read it) and its status.
pub fn inbox_summary(inbox: &MailInbox, teams: &[Team]) -> String {
    let personal = inbox.kind == "user";
    let kind = if personal { "Person" } else { "Shared" };
    let owner = if personal {
        inbox.user_name.clone().unwrap_or_default()
    } else {
        team_names(&inbox.team_ids, teams)
    };
    let status = if inbox.archived_at.is_some() {
        "Archived"
    } else {
        "Active"
    };
    let mut parts = vec![kind.to_string()];
    if !inbox.display_name.trim().is_empty() {
        parts.push(inbox.display_name.clone());
    }
    if !owner.is_empty() {
        parts.push(owner);
    }
    parts.push(status.to_string());
    parts.join(" · ")
}

/// The names of the teams with these ids, in their order, joined with commas. Unknown ids are left out.
fn team_names(ids: &[String], teams: &[Team]) -> String {
    ids.iter()
        .filter_map(|id| teams.iter().find(|team| &team.id == id))
        .map(|team| team.name.clone())
        .collect::<Vec<_>>()
        .join(", ")
}

/// Why an address cannot be saved, or `None` when it is an address on the company domain (checked here, the server checks it too).
pub fn address_problem(address: &str) -> Option<&'static str> {
    let address = address.trim();
    let parts: Vec<&str> = address.split('@').collect();
    let valid = parts.len() == 2
        && !parts[0].is_empty()
        && !address.chars().any(char::is_whitespace)
        && parts[1].eq_ignore_ascii_case(COMPANY_MAIL_DOMAIN);
    (!valid).then_some("Enter an address on rimelight.com, for example team@rimelight.com.")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inbox(id: &str, address: &str, kind: &str, archived: bool) -> MailInbox {
        MailInbox {
            id: id.to_string(),
            address: address.to_string(),
            display_name: "Support".to_string(),
            kind: kind.to_string(),
            user_id: None,
            user_name: None,
            team_ids: Vec::new(),
            archived_at: archived.then(|| "2026-01-01T00:00:00Z".to_string()),
        }
    }

    #[test]
    fn addresses_must_be_on_the_company_domain() {
        assert_eq!(address_problem("support@rimelight.com"), None);
        assert_eq!(address_problem(" Support@Rimelight.com "), None);
        assert!(address_problem("support@example.com").is_some());
        assert!(address_problem("support@rimelight.com.evil.com").is_some());
        assert!(address_problem("@rimelight.com").is_some());
        assert!(address_problem("sup port@rimelight.com").is_some());
        assert!(address_problem("").is_some());
    }

    #[test]
    fn a_shared_inbox_summary_names_its_teams_and_status() {
        let teams = [Team {
            id: "t1".to_string(),
            name: "Gameplay".to_string(),
            department_id: "d1".to_string(),
            lead_id: None,
            member_count: 1,
        }];
        let mut shared = inbox("i1", "support@rimelight.com", "shared", false);
        shared.team_ids = vec!["t1".to_string(), "unknown".to_string()];
        assert_eq!(
            inbox_summary(&shared, &teams),
            "Shared · Support · Gameplay · Active"
        );
        let archived = inbox("i2", "old@rimelight.com", "shared", true);
        assert_eq!(
            inbox_summary(&archived, &teams),
            "Shared · Support · Archived"
        );
    }

    #[test]
    fn a_user_inbox_summary_names_its_owner() {
        let mut personal = inbox("i3", "ada@rimelight.com", "user", false);
        personal.user_name = Some("Ada Lovelace".to_string());
        assert_eq!(
            inbox_summary(&personal, &[]),
            "Person · Support · Ada Lovelace · Active"
        );
    }
}
