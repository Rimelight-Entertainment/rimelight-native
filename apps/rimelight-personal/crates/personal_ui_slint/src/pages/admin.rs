//! Glue for the Admin routes (`ui/pages/admin.slint`): Asset tags and the Audit log.
//!
//! The asset tags are `drive_ui::admin::TagsAdmin` over `/api/admin/tags`. The audit log is `audit_ui::AuditController` over
//! `/api/admin/audit`. Its saved filters are kept in Personal's settings file, beside the instance. Both controllers answer
//! on worker threads and call `notify` after each change. The notify posts a re-render to the event loop, where the views
//! map onto the Slint globals. The page's actions go back to the controllers.
//!
//! A re-render never sets the filter fields the person is typing. They are set only when a filter arrives from outside
//! them: a saved filter, a row's history, Clear. The audit page's Slint glue is `audit_ui::audit_panel_glue!`, shared with
//! Space.

use std::cell::RefCell;
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use audit_ui::AuditController;
#[cfg(not(target_arch = "wasm32"))]
use audit_ui::{AuditFilter, SavedFilters};
use drive_ui::admin::{Tag, TagsAdmin, TagsView};
#[cfg(not(target_arch = "wasm32"))]
use personal_core::settings;
use personal_storage::PersonalOriginTransport;
use slint::{ComponentHandle as _, ModelRc, VecModel};

use crate::AppWindow;
use crate::generated::{
    AdminState, AuditBucketItem, AuditEventItem, AuditPanel, AuditRetentionItem, AuditRowItem,
    AuditRuleItem, AuditScheduleItem, DriveTagItem, SelectItem,
};

/// The tags collection, as an origin-rooted path (`PersonalOriginTransport` drops the `/api` prefix when it sends it).
const TAGS_PATH: &str = "/api/admin/tags";
/// The audit route, as an origin-rooted path.
const AUDIT_PATH: &str = "/api/admin/audit";

thread_local! {
    /// The audit controller the page's callbacks reach. Set by [`Admin::new`] on the UI thread.
    static AUDIT: RefCell<Option<AuditController>> = const { RefCell::new(None) };
}

/// Runs `f` with the audit controller, on the UI thread. Does nothing before [`Admin::new`].
fn with_audit(f: impl FnOnce(&AuditController)) {
    AUDIT.with(|cell| {
        if let Some(audit) = cell.borrow().as_ref() {
            f(audit);
        }
    });
}

audit_ui::audit_panel_glue!(AppWindow, with_audit);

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
            push_audit(ui, &audit.view());
        }
    }
}

/// The saved audit filters, kept in Personal's settings file (desktop only). A save reads the file, replaces the filters and writes it
/// back, so the rest of the settings are kept.
#[cfg(not(target_arch = "wasm32"))]
struct SettingsFile(PathBuf);

#[cfg(not(target_arch = "wasm32"))]
impl SavedFilters for SettingsFile {
    fn load(&self) -> Vec<(String, AuditFilter)> {
        match settings::load(&self.0) {
            Ok(Some(saved)) => audit_ui::saved_from_json(&saved.audit_filters),
            _ => Vec::new(),
        }
    }

    fn save(&self, filters: &[(String, AuditFilter)]) {
        let Ok(Some(mut saved)) = settings::load(&self.0) else {
            return;
        };
        saved.audit_filters = audit_ui::saved_to_json(filters);
        if let Err(error) = settings::save(&self.0, &saved) {
            eprintln!("could not save the audit filters: {error}");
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
        // Only native builds change it (saved filters).
        #[cfg_attr(target_arch = "wasm32", allow(unused_mut))]
        let mut audit = AuditController::new(transport, AUDIT_PATH, notify);
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(path) = settings::settings_path() {
            audit = audit.with_saved_filters(Arc::new(SettingsFile(path)));
        }
        let _ = slots.tags.set(tags.clone());
        let _ = slots.audit.set(audit.clone());
        AUDIT.with(|cell| *cell.borrow_mut() = Some(audit.clone()));

        wire(ui, &tags);
        wire_audit(ui);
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

/// Connects the tag callbacks to the tags controller. Tag writes take the row's id and the typed text.
fn wire(ui: &AppWindow, tags: &TagsAdmin) {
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
