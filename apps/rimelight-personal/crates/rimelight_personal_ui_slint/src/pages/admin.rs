//! Glue for the Admin routes (`ui/pages/admin.slint`): Asset tags and the Audit log.
//!
//! The asset tags are `drive_ui::admin::TagsAdmin` over `/api/admin/tags`. The audit log is `audit_ui::AuditController`
//! over `/api/admin/audit`; Personal's server ignores the actor and scope filters, so the page has no actor field. Both
//! controllers answer on worker threads and call `notify` after each change. The notify posts a re-render to the event
//! loop, where the views map onto `AdminState`. The page's actions go back to the controllers.
//!
//! A re-render sets the rows, the paging and the errors, never the filter text the person is typing. The filter is read
//! from `AdminState` only when Apply or Clear is pressed.

use std::sync::{Arc, OnceLock};

use audit_ui::{AuditController, AuditFilter, AuditRow, AuditView};
use drive_ui::admin::{Tag, TagsAdmin, TagsView};
use rimelight_personal_feature_storage::PersonalOriginTransport;
use slint::{ComponentHandle as _, ModelRc, VecModel};

use crate::AppWindow;
use crate::generated::{AdminState, AuditRowItem, DriveTagItem};

/// The tags collection, as an origin-rooted path (`PersonalOriginTransport` drops the `/api` prefix when it sends it).
const TAGS_PATH: &str = "/api/admin/tags";
/// The audit route, as an origin-rooted path.
const AUDIT_PATH: &str = "/api/admin/audit";

/// The Admin routes: the asset tags and the audit log.
pub struct Admin {
    tags: TagsAdmin,
    audit: AuditController,
}

/// The two controllers, filled right after they are built. The notify closures read them through this slot, so a change
/// is never reported before both exist.
#[derive(Default)]
struct Slots {
    tags: OnceLock<TagsAdmin>,
    audit: OnceLock<AuditController>,
}

impl Slots {
    /// Re-renders both routes from their controllers' views.
    fn render(&self, ui: &AppWindow) {
        if let Some(tags) = self.tags.get() {
            show_tags(ui, &tags.view());
        }
        if let Some(audit) = self.audit.get() {
            show_audit(ui, &audit.view());
        }
    }
}

impl Admin {
    /// Connects `ui` to the two controllers. `transport` is built on the instance's API (`<origin>/api`). Nothing is
    /// fetched until [`Admin::activate_tags`] or [`Admin::activate_audit`].
    pub fn new(ui: &AppWindow, transport: Arc<PersonalOriginTransport>) -> Self {
        let slots = Arc::new(Slots::default());
        let weak = ui.as_weak();
        let notify: Arc<dyn Fn() + Send + Sync> = {
            let slots = slots.clone();
            Arc::new(move || {
                let slots = slots.clone();
                let _ = weak.upgrade_in_event_loop(move |ui| slots.render(&ui));
            })
        };

        let tags = TagsAdmin::new(transport.clone(), TAGS_PATH, notify.clone());
        let audit = AuditController::new(transport, AUDIT_PATH, notify);
        let _ = slots.tags.set(tags.clone());
        let _ = slots.audit.set(audit.clone());

        wire(ui, &tags, &audit);
        Self { tags, audit }
    }

    /// The shell calls this when the Asset tags route is shown: the list is read again.
    pub fn activate_tags(&self) {
        self.tags.load();
    }

    /// The shell calls this when the Audit log route is shown: the first page loads with the filter in effect.
    pub fn activate_audit(&self) {
        self.audit.refresh();
    }
}

/// Connects the page's callbacks to the controllers. Tag writes take the row's id and the typed text.
fn wire(ui: &AppWindow, tags: &TagsAdmin, audit: &AuditController) {
    let state = ui.global::<AdminState>();

    let t = tags.clone();
    state.on_tag_create(move |name, color| {
        t.create(name.as_str(), color.as_str());
    });

    let t = tags.clone();
    state.on_tag_rename(move |id, name| {
        t.rename(id.as_str(), name.as_str());
    });

    let t = tags.clone();
    state.on_tag_recolor(move |id, color| {
        t.recolor(id.as_str(), color.as_str());
    });

    let t = tags.clone();
    state.on_tag_move(move |id, step| {
        t.move_by(id.as_str(), i64::from(step));
    });

    let t = tags.clone();
    state.on_tag_delete(move |id| {
        t.delete(id.as_str());
    });

    let a = audit.clone();
    let weak = ui.as_weak();
    state.on_audit_apply(move || {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        let fields = ui.global::<AdminState>();
        a.set_filter(AuditFilter {
            area: fields.get_audit_area().to_string(),
            action: fields.get_audit_action().to_string(),
            // Personal's audit route ignores the actor filter, so the page does not offer it.
            actor: String::new(),
            before: fields.get_audit_before().to_string(),
        });
    });

    let a = audit.clone();
    let weak = ui.as_weak();
    state.on_audit_clear(move || {
        let Some(ui) = weak.upgrade() else {
            return;
        };
        let fields = ui.global::<AdminState>();
        fields.set_audit_area("".into());
        fields.set_audit_action("".into());
        fields.set_audit_before("".into());
        a.set_filter(AuditFilter::default());
    });

    let a = audit.clone();
    state.on_audit_load_more(move || {
        a.load_more();
    });
}

fn model<T: Clone + 'static>(rows: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(rows))
}

/// Shows the tag list: the rows in server order, and whether a load or write is running.
fn show_tags(ui: &AppWindow, view: &TagsView) {
    let state = ui.global::<AdminState>();
    let rows = view
        .tags
        .iter()
        .map(tag_item)
        .collect::<Vec<DriveTagItem>>();
    state.set_tags(model(rows));
    state.set_tags_busy(view.busy || view.loading);
    state.set_tags_error(view.error.as_str().into());
}

fn tag_item(tag: &Tag) -> DriveTagItem {
    DriveTagItem {
        id: tag.id.as_str().into(),
        name: tag.name.as_str().into(),
        color: tag.color.as_deref().unwrap_or_default().into(),
        sort: i32::try_from(tag.sort).unwrap_or(i32::MAX),
    }
}

/// Shows the audit rows, the paging state and the error. The filter fields are left as the person typed them.
fn show_audit(ui: &AppWindow, view: &AuditView) {
    let state = ui.global::<AdminState>();
    let rows = view
        .rows
        .iter()
        .map(audit_item)
        .collect::<Vec<AuditRowItem>>();
    state.set_audit_rows(model(rows));
    state.set_audit_has_more(view.has_more);
    state.set_audit_loading(view.loading);
    state.set_audit_error(view.error.as_str().into());
}

fn audit_item(row: &AuditRow) -> AuditRowItem {
    AuditRowItem {
        id: row.id.as_str().into(),
        at: row.at.as_str().into(),
        actor: row.actor.as_str().into(),
        area: row.area.as_str().into(),
        action: row.action.as_str().into(),
        target: row.target.as_str().into(),
        scope: row.scope.as_str().into(),
        detail: row.detail.as_str().into(),
    }
}
