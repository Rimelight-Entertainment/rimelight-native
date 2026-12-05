//! Drive admin controllers shared by Rimelight Space and Rimelight Personal: the tag list, and the custom roles and the
//! per-drive role assignments (Space only). Plain Rust with no Slint types. Each app maps the views onto its own
//! generated Slint structs and composes the parts in `ui/admin.slint`.
//!
//! Paths are full paths from the transport's origin. Space passes `/v1/admin/drive/tags`, `/v1/admin/drive/roles` and
//! `/v1/admin/drive/assignments`; Personal passes `/api/admin/tags`. A transport used for these controllers is therefore
//! rooted at the origin, not at a drive API root.
//!
//! Server differences, handled here: a tag colour is required on Personal and optional (null) on Space, so [`Tag`]
//! keeps it optional and every write sends a `#rrggbb` colour. A tag delete answers 204 on Space and `{ "ok": true }`
//! on Personal; both are accepted. Personal has no roles or assignments routes.
//!
//! Threading follows `DriveController`: a transport may answer on another thread or inside `request`, the state lock is
//! never held across a transport call or an `on_change` call, and a listing reply that arrives after a newer drive was
//! picked is ignored.

use std::sync::{Arc, Mutex, MutexGuard};

use serde_json::{Value, json};

use crate::{DriveError, DriveTransport};

/// The longest tag name both servers accept (Space allows 32, Personal 40).
pub const TAG_NAME_MAX: usize = 32;
/// The longest role name Space accepts.
pub const ROLE_NAME_MAX: usize = 40;
/// The highest tag sort position Space accepts.
pub const TAG_SORT_MAX: i64 = 10_000;

const BUILT_IN_READ_ONLY: &str = "Built-in roles are read-only.";
const NOT_SAVED: &str = "The change was not saved.";

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn malformed() -> DriveError {
    DriveError::new(None, None, "Unexpected reply from the server.")
}

fn send(
    transport: &Arc<dyn DriveTransport>,
    method: &str,
    path: &str,
    body: Option<Value>,
    reply: impl FnOnce(Result<Value, DriveError>) + Send + 'static,
) {
    transport.request(method, path, body, Box::new(reply));
}

/// The message shown for a failed write.
fn explain(e: &DriveError) -> String {
    if e.is_name_taken() {
        return "That name is already taken.".to_owned();
    }
    if e.message.trim().is_empty() {
        NOT_SAVED.to_owned()
    } else {
        e.message.clone()
    }
}

/// Percent-encodes a path segment or query value: unreserved characters stay, everything else becomes `%XX`.
pub fn encode(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for b in raw.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// A tag name the servers accept: 1 to [`TAG_NAME_MAX`] characters after trimming.
pub fn valid_tag_name(name: &str) -> bool {
    let n = name.trim().chars().count();
    (1..=TAG_NAME_MAX).contains(&n)
}

/// A `#rrggbb` colour.
pub fn valid_color(color: &str) -> bool {
    color.len() == 7
        && color.starts_with('#')
        && color.bytes().skip(1).all(|b| b.is_ascii_hexdigit())
}

/// The colour as the servers store it: trimmed and lower case.
fn normalize_color(color: &str) -> String {
    color.trim().to_ascii_lowercase()
}

// ---------------------------------------------------------------------------------------------------------------------
// Permission labels
// ---------------------------------------------------------------------------------------------------------------------

/// A drive permission with the words the matrix shows. The order is [`DRIVE_PERMISSIONS`]'s order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PermissionInfo {
    pub key: &'static str,
    pub label: &'static str,
    pub description: &'static str,
}

pub const PERMISSION_INFO: [PermissionInfo; 14] = [
    PermissionInfo {
        key: "drive.view",
        label: "View",
        description: "See the drive and open folders. Nothing shows without it.",
    },
    PermissionInfo {
        key: "drive.download",
        label: "Download",
        description: "Download files to this device.",
    },
    PermissionInfo {
        key: "drive.upload",
        label: "Upload",
        description: "Add files to the drive.",
    },
    PermissionInfo {
        key: "drive.folder.create",
        label: "Create folders",
        description: "Make new folders.",
    },
    PermissionInfo {
        key: "drive.rename",
        label: "Rename",
        description: "Rename files and folders.",
    },
    PermissionInfo {
        key: "drive.move",
        label: "Move",
        description: "Move files and folders into other folders.",
    },
    PermissionInfo {
        key: "drive.copy_out",
        label: "Copy to another drive",
        description: "Copy files to a different drive.",
    },
    PermissionInfo {
        key: "drive.tag",
        label: "Tag",
        description: "Add and remove tags on files.",
    },
    PermissionInfo {
        key: "drive.trash",
        label: "Move to trash",
        description: "Send files and folders to the trash.",
    },
    PermissionInfo {
        key: "drive.restore",
        label: "Restore",
        description: "Take items back out of the trash.",
    },
    PermissionInfo {
        key: "drive.purge",
        label: "Delete forever",
        description: "Permanently delete items in the trash.",
    },
    PermissionInfo {
        key: "drive.public_link",
        label: "Public links",
        description: "Create links that open without signing in.",
    },
    PermissionInfo {
        key: "drive.permissions.manage",
        label: "Manage access",
        description: "Give people roles on this drive.",
    },
    PermissionInfo {
        key: "drive.quota.view",
        label: "See storage",
        description: "See how much storage the drive uses.",
    },
];

// ---------------------------------------------------------------------------------------------------------------------
// Tags
// ---------------------------------------------------------------------------------------------------------------------

/// One tag. `color` is `None` only when Space has no colour for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tag {
    pub id: String,
    pub name: String,
    pub color: Option<String>,
    pub sort: i64,
}

/// What the tags editor shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TagsView {
    /// In the server's order: by `sort`, then name.
    pub tags: Vec<Tag>,
    pub loading: bool,
    /// True while a create, rename, recolour, reorder or delete is in flight.
    pub busy: bool,
    pub error: String,
}

fn tag_from(v: &Value) -> Option<Tag> {
    Some(Tag {
        id: v.get("id")?.as_str()?.to_owned(),
        name: v.get("name")?.as_str()?.to_owned(),
        color: v.get("color").and_then(Value::as_str).map(str::to_owned),
        sort: v.get("sort")?.as_i64()?,
    })
}

fn tags_of(value: &Value) -> Result<Vec<Tag>, DriveError> {
    let list = value
        .get("tags")
        .and_then(Value::as_array)
        .ok_or_else(malformed)?;
    list.iter()
        .map(tag_from)
        .collect::<Option<Vec<Tag>>>()
        .ok_or_else(malformed)
}

/// One write of a batch: a method, a full path and an optional body.
struct Write {
    method: &'static str,
    path: String,
    body: Option<Value>,
}

struct TagsState {
    tags: Vec<Tag>,
    loading: bool,
    pending: usize,
    error: String,
}

/// The tags editor controller. `base` is the tags collection: `/v1/admin/drive/tags` on Space, `/api/admin/tags` on
/// Personal.
#[derive(Clone)]
pub struct TagsAdmin {
    transport: Arc<dyn DriveTransport>,
    base: String,
    on_change: Arc<dyn Fn() + Send + Sync>,
    state: Arc<Mutex<TagsState>>,
}

impl TagsAdmin {
    pub fn new(
        transport: Arc<dyn DriveTransport>,
        base: impl Into<String>,
        on_change: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        Self {
            transport,
            base: base.into().trim_end_matches('/').to_owned(),
            on_change,
            state: Arc::new(Mutex::new(TagsState {
                tags: Vec::new(),
                loading: false,
                pending: 0,
                error: String::new(),
            })),
        }
    }

    pub fn view(&self) -> TagsView {
        let s = lock(&self.state);
        TagsView {
            tags: s.tags.clone(),
            loading: s.loading,
            busy: s.pending > 0,
            error: s.error.clone(),
        }
    }

    /// Reloads the list.
    pub fn load(&self) {
        self.update(|s| s.loading = true);
        let ctl = self.clone();
        send(&self.transport, "GET", &self.base, None, move |res| {
            let parsed = res.and_then(|v| tags_of(&v));
            ctl.update(|s| {
                s.loading = false;
                match parsed {
                    Ok(tags) => s.tags = tags,
                    Err(e) => s.error = explain(&e),
                }
            });
        });
    }

    /// Creates a tag at the end of the list. Refused locally when the name or colour is malformed.
    pub fn create(&self, name: &str, color: &str) {
        let name = name.trim().to_owned();
        if !valid_tag_name(&name) {
            self.set_error(format!("A tag name is 1 to {TAG_NAME_MAX} characters."));
            return;
        }
        if !valid_color(color) {
            self.set_error("A colour is #rrggbb.");
            return;
        }
        let sort = self.read(|s| {
            s.tags
                .iter()
                .map(|t| t.sort)
                .max()
                .map_or(0, |m| (m + 1).min(TAG_SORT_MAX))
        });
        self.run_writes(vec![Write {
            method: "POST",
            path: self.base.clone(),
            body: Some(json!({ "name": name, "color": normalize_color(color), "sort": sort })),
        }]);
    }

    /// Renames a tag.
    pub fn rename(&self, id: &str, name: &str) {
        let name = name.trim().to_owned();
        if !valid_tag_name(&name) {
            self.set_error(format!("A tag name is 1 to {TAG_NAME_MAX} characters."));
            return;
        }
        self.run_writes(vec![Write {
            method: "PATCH",
            path: self.item_path(id),
            body: Some(json!({ "name": name })),
        }]);
    }

    /// Sets a tag's colour (`#rrggbb`).
    pub fn recolor(&self, id: &str, color: &str) {
        if !valid_color(color) {
            self.set_error("A colour is #rrggbb.");
            return;
        }
        self.run_writes(vec![Write {
            method: "PATCH",
            path: self.item_path(id),
            body: Some(json!({ "color": normalize_color(color) })),
        }]);
    }

    /// Sets the order to `ordered_ids`: each tag's `sort` becomes its index. Only tags whose `sort` changes are sent.
    /// Unknown ids are skipped.
    pub fn reorder(&self, ordered_ids: &[String]) {
        let jobs = self.read(|s| {
            ordered_ids
                .iter()
                .enumerate()
                .filter_map(|(index, id)| {
                    let tag = s.tags.iter().find(|t| t.id == *id)?;
                    let sort = index as i64;
                    if tag.sort == sort {
                        return None;
                    }
                    Some(Write {
                        method: "PATCH",
                        path: self.item_path(id),
                        body: Some(json!({ "sort": sort })),
                    })
                })
                .collect::<Vec<Write>>()
        });
        self.run_writes(jobs);
    }

    /// Moves a tag one place up (`delta` -1) or down (`delta` 1). A move past either end does nothing.
    pub fn move_by(&self, id: &str, delta: i64) {
        let mut ids: Vec<String> = self.read(|s| s.tags.iter().map(|t| t.id.clone()).collect());
        let Some(from) = ids.iter().position(|x| x.as_str() == id) else {
            return;
        };
        let to = from as i64 + delta;
        if to < 0 || to >= ids.len() as i64 {
            return;
        }
        ids.swap(from, to as usize);
        self.reorder(&ids);
    }

    /// Deletes a tag. Files that still carry it keep its id until they are edited (the server's rule).
    pub fn delete(&self, id: &str) {
        self.run_writes(vec![Write {
            method: "DELETE",
            path: self.item_path(id),
            body: None,
        }]);
    }

    // --- Plumbing ---------------------------------------------------------------------------------------------------

    fn item_path(&self, id: &str) -> String {
        format!("{}/{}", self.base, encode(id))
    }

    fn read<R>(&self, f: impl FnOnce(&TagsState) -> R) -> R {
        let guard = lock(&self.state);
        f(&guard)
    }

    /// Mutates the state, releases the lock, then notifies.
    fn update<R>(&self, f: impl FnOnce(&mut TagsState) -> R) -> R {
        let result = {
            let mut guard = lock(&self.state);
            f(&mut guard)
        };
        (self.on_change)();
        result
    }

    fn set_error(&self, message: impl Into<String>) {
        let message = message.into();
        self.update(move |s| s.error = message);
    }

    /// Sends a batch of writes, then reloads once after the last reply. The first failure becomes the error.
    fn run_writes(&self, jobs: Vec<Write>) {
        if jobs.is_empty() {
            return;
        }
        let total = jobs.len();
        self.update(|s| {
            s.pending += total;
            s.error.clear();
        });
        let batch = Arc::new(Mutex::new(WriteBatch {
            left: total,
            failure: None,
        }));
        for job in jobs {
            let ctl = self.clone();
            let batch = Arc::clone(&batch);
            send(
                &self.transport,
                job.method,
                &job.path,
                job.body,
                move |res| {
                    let (done, failure) = {
                        let mut b = lock(&batch);
                        if let Err(e) = res
                            && b.failure.is_none()
                        {
                            b.failure = Some(e);
                        }
                        b.left -= 1;
                        if b.left == 0 {
                            (true, b.failure.take())
                        } else {
                            (false, None)
                        }
                    };
                    if done {
                        ctl.finish_writes(total, failure);
                    }
                },
            );
        }
    }

    fn finish_writes(&self, total: usize, failure: Option<DriveError>) {
        self.update(|s| {
            s.pending -= total;
            if let Some(e) = &failure {
                s.error = explain(e);
            }
        });
        self.load();
    }
}

struct WriteBatch {
    left: usize,
    failure: Option<DriveError>,
}

// ---------------------------------------------------------------------------------------------------------------------
// Roles (Space)
// ---------------------------------------------------------------------------------------------------------------------

/// A role as the server lists it. Built-in roles cannot be changed or deleted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Role {
    pub id: String,
    pub name: String,
    pub permissions: Vec<String>,
    pub built_in: bool,
}

/// The role being edited. `granted` is parallel to [`PERMISSION_INFO`]. `id` is `None` for a role not yet created.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleDraft {
    pub id: Option<String>,
    pub name: String,
    pub granted: Vec<bool>,
    pub built_in: bool,
}

impl RoleDraft {
    fn from_role(role: &Role) -> Self {
        let granted: Vec<bool> = PERMISSION_INFO
            .iter()
            .map(|p| role.permissions.iter().any(|k| k == p.key))
            .collect();
        Self {
            id: Some(role.id.clone()),
            name: role.name.clone(),
            granted,
            built_in: role.built_in,
        }
    }

    /// The granted keys in catalog order.
    fn granted_keys(&self) -> Vec<&'static str> {
        PERMISSION_INFO
            .iter()
            .zip(self.granted.iter())
            .filter(|(_, on)| **on)
            .map(|(p, _)| p.key)
            .collect()
    }
}

/// One row of the permission matrix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionRow {
    pub key: String,
    pub label: String,
    pub description: String,
    pub granted: bool,
    /// False for a built-in role.
    pub editable: bool,
}

/// What the roles editor shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RolesView {
    pub roles: Vec<Role>,
    /// The selected role's id, or `None` when a new role is being drafted or nothing is open.
    pub selected: Option<String>,
    pub draft: Option<RoleDraft>,
    /// The matrix for the draft, in [`PERMISSION_INFO`] order. Empty when there is no draft.
    pub matrix: Vec<PermissionRow>,
    pub loading: bool,
    pub busy: bool,
    pub error: String,
}

fn role_from(v: &Value) -> Option<Role> {
    Some(Role {
        id: v.get("id")?.as_str()?.to_owned(),
        name: v.get("name")?.as_str()?.to_owned(),
        permissions: v
            .get("permissions")?
            .as_array()?
            .iter()
            .map(|p| p.as_str().map(str::to_owned))
            .collect::<Option<Vec<String>>>()?,
        built_in: v.get("built_in")?.as_bool()?,
    })
}

fn roles_of(value: &Value) -> Result<Vec<Role>, DriveError> {
    let list = value
        .get("roles")
        .and_then(Value::as_array)
        .ok_or_else(malformed)?;
    list.iter()
        .map(role_from)
        .collect::<Option<Vec<Role>>>()
        .ok_or_else(malformed)
}

fn matrix_of(draft: &RoleDraft) -> Vec<PermissionRow> {
    PERMISSION_INFO
        .iter()
        .zip(draft.granted.iter())
        .map(|(p, on)| PermissionRow {
            key: p.key.to_owned(),
            label: p.label.to_owned(),
            description: p.description.to_owned(),
            granted: *on,
            editable: !draft.built_in,
        })
        .collect()
}

struct RolesState {
    roles: Vec<Role>,
    selected: Option<String>,
    draft: Option<RoleDraft>,
    loading: bool,
    pending: usize,
    error: String,
}

/// The custom roles controller. `path` is the roles collection, `/v1/admin/drive/roles`.
#[derive(Clone)]
pub struct RolesAdmin {
    transport: Arc<dyn DriveTransport>,
    path: String,
    on_change: Arc<dyn Fn() + Send + Sync>,
    state: Arc<Mutex<RolesState>>,
}

impl RolesAdmin {
    pub fn new(
        transport: Arc<dyn DriveTransport>,
        path: impl Into<String>,
        on_change: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        Self {
            transport,
            path: path.into().trim_end_matches('/').to_owned(),
            on_change,
            state: Arc::new(Mutex::new(RolesState {
                roles: Vec::new(),
                selected: None,
                draft: None,
                loading: false,
                pending: 0,
                error: String::new(),
            })),
        }
    }

    pub fn view(&self) -> RolesView {
        let s = lock(&self.state);
        RolesView {
            roles: s.roles.clone(),
            selected: s.selected.clone(),
            draft: s.draft.clone(),
            matrix: s.draft.as_ref().map(matrix_of).unwrap_or_default(),
            loading: s.loading,
            busy: s.pending > 0,
            error: s.error.clone(),
        }
    }

    /// Reloads the roles. A selected role that no longer exists is deselected.
    pub fn load(&self) {
        self.update(|s| s.loading = true);
        let ctl = self.clone();
        send(&self.transport, "GET", &self.path, None, move |res| {
            let parsed = res.and_then(|v| roles_of(&v));
            ctl.update(|s| {
                s.loading = false;
                match parsed {
                    Ok(roles) => {
                        let selected = s
                            .selected
                            .take()
                            .filter(|id| roles.iter().any(|r| r.id == *id));
                        s.selected = selected;
                        let draft_gone = s
                            .draft
                            .as_ref()
                            .and_then(|d| d.id.as_ref())
                            .is_some_and(|id| !roles.iter().any(|r| r.id == *id));
                        if draft_gone {
                            s.draft = None;
                        }
                        s.roles = roles;
                    }
                    Err(e) => s.error = explain(&e),
                }
            });
        });
    }

    /// Opens a role for editing. A built-in role opens read-only.
    pub fn select(&self, id: &str) {
        self.update(|s| match s.roles.iter().find(|r| r.id == id).cloned() {
            Some(role) => {
                s.draft = Some(RoleDraft::from_role(&role));
                s.selected = Some(role.id.clone());
                s.error.clear();
            }
            None => s.error = "There is no such role.".to_owned(),
        });
    }

    /// Starts a new custom role with only `drive.view` granted.
    pub fn start_new(&self) {
        self.update(|s| {
            let granted: Vec<bool> = PERMISSION_INFO
                .iter()
                .map(|p| p.key == "drive.view")
                .collect();
            s.draft = Some(RoleDraft {
                id: None,
                name: String::new(),
                granted,
                built_in: false,
            });
            s.selected = None;
            s.error.clear();
        });
    }

    /// Sets one matrix cell by its index in [`PERMISSION_INFO`]. Refused for a built-in role.
    pub fn set_granted(&self, index: usize, on: bool) {
        let refusal = self.update(|s| match s.draft.as_mut() {
            None => Some("Open a role first.".to_owned()),
            Some(d) if d.built_in => Some(BUILT_IN_READ_ONLY.to_owned()),
            Some(d) => {
                if let Some(cell) = d.granted.get_mut(index) {
                    *cell = on;
                }
                None
            }
        });
        if let Some(message) = refusal {
            self.set_error(message);
        }
    }

    pub fn set_name(&self, name: &str) {
        self.update(|s| {
            if let Some(d) = s.draft.as_mut() {
                d.name = name.to_owned();
            }
        });
    }

    /// Throws away unsaved edits: the selected role's saved values, or no draft.
    pub fn revert(&self) {
        let selected = self.read(|s| s.selected.clone());
        match selected {
            Some(id) => self.select(&id),
            None => self.update(|s| s.draft = None),
        }
    }

    /// Creates the drafted role (POST) or updates the selected custom role (PATCH). Built-in roles are refused, and so
    /// is a role with no permissions.
    pub fn save(&self) {
        let draft = self.read(|s| s.draft.clone());
        let Some(draft) = draft else {
            self.set_error("Open a role or start a new one first.");
            return;
        };
        if draft.built_in {
            self.set_error(BUILT_IN_READ_ONLY);
            return;
        }
        let name = draft.name.trim().to_owned();
        if name.is_empty() || name.chars().count() > ROLE_NAME_MAX {
            self.set_error(format!("The name is 1 to {ROLE_NAME_MAX} characters."));
            return;
        }
        let permissions = draft.granted_keys();
        if permissions.is_empty() {
            self.set_error("Grant at least one permission.");
            return;
        }
        let body = json!({ "name": name, "permissions": permissions });
        let (method, path) = match &draft.id {
            Some(id) => ("PATCH", format!("{}/{}", self.path, encode(id))),
            None => ("POST", self.path.clone()),
        };
        let is_new = draft.id.is_none();

        self.update(|s| s.pending += 1);
        let ctl = self.clone();
        send(&self.transport, method, &path, Some(body), move |res| {
            let outcome = res.map(|value| {
                if is_new {
                    value
                        .get("role")
                        .and_then(|r| r.get("id"))
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                } else {
                    None
                }
            });
            ctl.update(|s| {
                s.pending -= 1;
                match outcome {
                    Ok(new_id) => {
                        if let Some(id) = new_id {
                            s.selected = Some(id.clone());
                            if let Some(d) = s.draft.as_mut() {
                                d.id = Some(id);
                            }
                        }
                        s.error.clear();
                    }
                    Err(e) => s.error = explain(&e),
                }
            });
            ctl.load();
        });
    }

    /// Deletes the selected custom role. The server refuses while assignments still use it; its message is shown.
    pub fn delete(&self) {
        let target = self.read(|s| {
            s.draft
                .as_ref()
                .and_then(|d| d.id.clone().map(|id| (id, d.built_in)))
        });
        let Some((id, built_in)) = target else {
            self.set_error("Open a custom role to delete it.");
            return;
        };
        if built_in {
            self.set_error(BUILT_IN_READ_ONLY);
            return;
        }
        let path = format!("{}/{}", self.path, encode(&id));
        self.update(|s| s.pending += 1);
        let ctl = self.clone();
        send(&self.transport, "DELETE", &path, None, move |res| {
            ctl.update(|s| {
                s.pending -= 1;
                match res {
                    Ok(_) => {
                        s.selected = None;
                        s.draft = None;
                        s.error.clear();
                    }
                    Err(e) => s.error = explain(&e),
                }
            });
            ctl.load();
        });
    }

    fn read<R>(&self, f: impl FnOnce(&RolesState) -> R) -> R {
        let guard = lock(&self.state);
        f(&guard)
    }

    fn update<R>(&self, f: impl FnOnce(&mut RolesState) -> R) -> R {
        let result = {
            let mut guard = lock(&self.state);
            f(&mut guard)
        };
        (self.on_change)();
        result
    }

    fn set_error(&self, message: impl Into<String>) {
        let message = message.into();
        self.update(move |s| s.error = message);
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Assignments (Space)
// ---------------------------------------------------------------------------------------------------------------------

/// One person's role on the drive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assignment {
    pub employee_id: String,
    /// Absent when the employee has no name on record.
    pub employee_name: Option<String>,
    pub email: String,
    pub role_id: String,
    pub role_name: String,
}

/// What the assignments editor shows for the picked drive.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AssignmentsView {
    /// The drive id, such as `project:<uuid>`. Empty until a drive is picked.
    pub drive: String,
    pub rows: Vec<Assignment>,
    pub loading: bool,
    pub busy: bool,
    pub error: String,
}

fn assignment_from(v: &Value) -> Option<Assignment> {
    let employee = v.get("employee")?;
    let role = v.get("role")?;
    Some(Assignment {
        employee_id: employee.get("id")?.as_str()?.to_owned(),
        employee_name: employee
            .get("name")
            .and_then(Value::as_str)
            .map(str::to_owned),
        email: employee.get("email")?.as_str()?.to_owned(),
        role_id: role.get("id")?.as_str()?.to_owned(),
        role_name: role.get("name")?.as_str()?.to_owned(),
    })
}

fn assignments_of(value: &Value) -> Result<Vec<Assignment>, DriveError> {
    let list = value
        .get("assignments")
        .and_then(Value::as_array)
        .ok_or_else(malformed)?;
    list.iter()
        .map(assignment_from)
        .collect::<Option<Vec<Assignment>>>()
        .ok_or_else(malformed)
}

struct AssignmentsState {
    drive: String,
    rows: Vec<Assignment>,
    loading: bool,
    pending: usize,
    error: String,
    /// Bumped on every drive pick. A listing reply from an older generation is dropped.
    generation: u64,
}

/// The per-drive role assignments controller. `base` is `/v1/admin/drive/assignments`; the drive goes in `?drive=`.
#[derive(Clone)]
pub struct AssignmentsAdmin {
    transport: Arc<dyn DriveTransport>,
    base: String,
    on_change: Arc<dyn Fn() + Send + Sync>,
    state: Arc<Mutex<AssignmentsState>>,
}

impl AssignmentsAdmin {
    pub fn new(
        transport: Arc<dyn DriveTransport>,
        base: impl Into<String>,
        on_change: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        Self {
            transport,
            base: base.into().trim_end_matches('/').to_owned(),
            on_change,
            state: Arc::new(Mutex::new(AssignmentsState {
                drive: String::new(),
                rows: Vec::new(),
                loading: false,
                pending: 0,
                error: String::new(),
                generation: 0,
            })),
        }
    }

    pub fn view(&self) -> AssignmentsView {
        let s = lock(&self.state);
        AssignmentsView {
            drive: s.drive.clone(),
            rows: s.rows.clone(),
            loading: s.loading,
            busy: s.pending > 0,
            error: s.error.clone(),
        }
    }

    /// Picks the drive and loads its assignments. Replies for the drive picked before are ignored.
    pub fn select_drive(&self, drive: &str) {
        let drive = drive.trim().to_owned();
        let generation = self.update(|s| {
            s.drive = drive;
            s.rows.clear();
            s.error.clear();
            s.generation += 1;
            s.generation
        });
        self.fetch(generation);
    }

    /// Reloads the picked drive.
    pub fn load(&self) {
        let generation = self.read(|s| s.generation);
        self.fetch(generation);
    }

    /// Gives `employee_id` the role `role_id` on the picked drive, adding or replacing their role.
    pub fn set_role(&self, employee_id: &str, role_id: &str) {
        let Some(path) = self.drive_path() else {
            return;
        };
        self.write(
            "PUT",
            path,
            Some(json!({ "employee_id": employee_id, "role_id": role_id })),
        );
    }

    /// Removes `employee_id`'s role on the picked drive.
    pub fn remove(&self, employee_id: &str) {
        let Some(path) = self.drive_path() else {
            return;
        };
        let path = format!("{path}&employee={}", encode(employee_id));
        self.write("DELETE", path, None);
    }

    /// The collection path with the picked drive in its query, or `None` (and an error) when no drive is picked.
    fn drive_path(&self) -> Option<String> {
        let drive = self.read(|s| s.drive.clone());
        if drive.is_empty() {
            self.set_error("Pick a drive first.");
            return None;
        }
        Some(format!("{}?drive={}", self.base, encode(&drive)))
    }

    fn fetch(&self, generation: u64) {
        let Some(path) = self.drive_path() else {
            return;
        };
        self.update(|s| s.loading = true);
        let ctl = self.clone();
        send(&self.transport, "GET", &path, None, move |res| {
            let parsed = res.and_then(|v| assignments_of(&v));
            ctl.update(|s| {
                if s.generation != generation {
                    return;
                }
                s.loading = false;
                match parsed {
                    Ok(rows) => s.rows = rows,
                    Err(e) => s.error = explain(&e),
                }
            });
        });
    }

    fn write(&self, method: &str, path: String, body: Option<Value>) {
        self.update(|s| {
            s.pending += 1;
            s.error.clear();
        });
        let ctl = self.clone();
        send(&self.transport, method, &path, body, move |res| {
            let failure = res.err().map(|e| explain(&e));
            ctl.update(|s| {
                s.pending -= 1;
                if let Some(message) = failure {
                    s.error = message;
                }
            });
            ctl.load();
        });
    }

    fn read<R>(&self, f: impl FnOnce(&AssignmentsState) -> R) -> R {
        let guard = lock(&self.state);
        f(&guard)
    }

    fn update<R>(&self, f: impl FnOnce(&mut AssignmentsState) -> R) -> R {
        let result = {
            let mut guard = lock(&self.state);
            f(&mut guard)
        };
        (self.on_change)();
        result
    }

    fn set_error(&self, message: impl Into<String>) {
        let message = message.into();
        self.update(move |s| s.error = message);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DRIVE_PERMISSIONS;
    use std::collections::VecDeque;

    type Answer = Result<Value, DriveError>;
    type Reply = Box<dyn FnOnce(Answer) + Send>;

    struct Rule {
        method: String,
        /// A full path (with its query) or a bare path. A full path matches only that query.
        path: String,
        answers: VecDeque<Answer>,
    }

    #[derive(Default)]
    struct Fake {
        rules: Mutex<Vec<Rule>>,
        /// Method, full path, body, for every request.
        log: Mutex<Vec<(String, String, Option<Value>)>>,
        /// When true, replies are held until `release_held`.
        hold: Mutex<bool>,
        held: Mutex<Vec<(Reply, Answer)>>,
    }

    impl Fake {
        fn answer(&self, method: &str, path: &str, answers: Vec<Answer>) {
            self.rules.lock().unwrap().push(Rule {
                method: method.to_owned(),
                path: path.to_owned(),
                answers: answers.into(),
            });
        }

        fn ok(&self, method: &str, path: &str, value: Value) {
            self.answer(method, path, vec![Ok(value)]);
        }

        fn err(&self, method: &str, path: &str, status: u16, code: &str, message: &str) {
            self.answer(
                method,
                path,
                vec![Err(DriveError::new(Some(status), Some(code), message))],
            );
        }

        fn respond(&self, method: &str, path: &str) -> Answer {
            let base = path.split('?').next().unwrap_or(path);
            let mut rules = self.rules.lock().unwrap();
            for rule in rules.iter_mut().rev() {
                let matches = rule.method == method && (rule.path == path || rule.path == base);
                if matches && !rule.answers.is_empty() {
                    return if rule.answers.len() > 1 {
                        rule.answers.pop_front().unwrap()
                    } else {
                        rule.answers.front().cloned().unwrap()
                    };
                }
            }
            Err(DriveError::new(
                Some(404),
                None,
                format!("no rule for {method} {path}"),
            ))
        }

        fn requests(&self, method: &str) -> Vec<(String, Option<Value>)> {
            self.log
                .lock()
                .unwrap()
                .iter()
                .filter(|(m, _, _)| m.as_str() == method)
                .map(|(_, p, b)| (p.clone(), b.clone()))
                .collect()
        }

        fn all_methods(&self) -> Vec<String> {
            self.log
                .lock()
                .unwrap()
                .iter()
                .map(|(m, _, _)| m.clone())
                .collect()
        }

        fn release_held(&self) {
            let held = std::mem::take(&mut *self.held.lock().unwrap());
            for (reply, answer) in held.into_iter().rev() {
                reply(answer);
            }
        }
    }

    impl DriveTransport for Fake {
        fn request(&self, method: &str, path: &str, body: Option<Value>, reply: Reply) {
            self.log
                .lock()
                .unwrap()
                .push((method.to_owned(), path.to_owned(), body));
            let answer = self.respond(method, path);
            let hold = *self.hold.lock().unwrap();
            if hold {
                self.held.lock().unwrap().push((reply, answer));
            } else {
                reply(answer);
            }
        }

        fn put_bytes(&self, _path: &str, _bytes: Vec<u8>, reply: Reply) {
            reply(Ok(json!({})));
        }

        fn content_url(&self, path: &str) -> String {
            format!("https://fake.invalid{path}")
        }

        fn download(
            &self,
            _path: &str,
            _dest: std::path::PathBuf,
            _progress: Box<dyn Fn(u64, u64) + Send>,
            reply: Box<dyn FnOnce(Result<(), DriveError>) + Send>,
        ) {
            reply(Err(DriveError::new(
                None,
                None,
                "downloads are not faked here",
            )));
        }
    }

    fn fake() -> Arc<Fake> {
        Arc::new(Fake::default())
    }

    fn dyn_of(f: &Arc<Fake>) -> Arc<dyn DriveTransport> {
        f.clone()
    }

    fn noop() -> Arc<dyn Fn() + Send + Sync> {
        Arc::new(|| {})
    }

    fn space_tag(id: &str, name: &str, sort: i64) -> Value {
        json!({ "id": id, "name": name, "color": null, "sort": sort })
    }

    fn personal_tag(id: &str, name: &str, sort: i64) -> Value {
        json!({ "id": id, "name": name, "color": "#112233", "sort": sort })
    }

    const TAGS: &str = "/api/admin/tags";

    #[test]
    fn encode_keeps_unreserved_and_escapes_the_rest() {
        assert_eq!(encode("project:1"), "project%3A1");
        assert_eq!(encode("a-b_c.d~e"), "a-b_c.d~e");
        assert_eq!(encode("a b"), "a%20b");
    }

    #[test]
    fn tags_load_accepts_null_and_string_colours() {
        let f = fake();
        f.ok(
            "GET",
            TAGS,
            json!({ "tags": [personal_tag("t1", "Work", 0), space_tag("t2", "Home", 1)] }),
        );
        let admin = TagsAdmin::new(dyn_of(&f), TAGS, noop());
        admin.load();
        let view = admin.view();
        assert_eq!(view.tags.len(), 2);
        assert_eq!(view.tags[0].color.as_deref(), Some("#112233"));
        assert_eq!(view.tags[1].color, None);
        assert!(!view.loading);
        assert!(view.error.is_empty());
    }

    #[test]
    fn tag_create_is_refused_locally_when_invalid() {
        let f = fake();
        let admin = TagsAdmin::new(dyn_of(&f), TAGS, noop());
        admin.create("   ", "#000000");
        assert!(admin.view().error.contains("name"));
        admin.create("Work", "red");
        assert!(admin.view().error.contains("#rrggbb"));
        admin.create(&"x".repeat(TAG_NAME_MAX + 1), "#000000");
        assert!(admin.view().error.contains("characters"));
        assert!(f.all_methods().is_empty(), "no request for invalid input");
    }

    #[test]
    fn tag_create_posts_at_the_end_then_reloads() {
        let f = fake();
        f.ok(
            "GET",
            TAGS,
            json!({ "tags": [personal_tag("t1", "Work", 4)] }),
        );
        f.ok(
            "POST",
            TAGS,
            json!({ "tag": personal_tag("t2", "Trips", 5) }),
        );
        let admin = TagsAdmin::new(dyn_of(&f), TAGS, noop());
        admin.load();
        admin.create("  Trips ", "#ABCDEF");
        let posts = f.requests("POST");
        assert_eq!(posts.len(), 1);
        let body = posts[0].1.clone().unwrap();
        assert_eq!(body["name"], "Trips");
        assert_eq!(body["color"], "#abcdef");
        assert_eq!(body["sort"], 5);
        assert_eq!(f.requests("GET").len(), 2, "reloads after the write");
    }

    #[test]
    fn rename_and_recolor_send_only_the_changed_field() {
        let f = fake();
        f.ok(
            "PATCH",
            "/api/admin/tags/t1",
            json!({ "tag": personal_tag("t1", "Play", 0) }),
        );
        f.ok("GET", TAGS, json!({ "tags": [] }));
        let admin = TagsAdmin::new(dyn_of(&f), TAGS, noop());
        admin.rename("t1", "Play");
        admin.recolor("t1", "#00FF00");
        let patches = f.requests("PATCH");
        assert_eq!(patches.len(), 2);
        assert_eq!(patches[0].0, "/api/admin/tags/t1");
        assert_eq!(patches[0].1, Some(json!({ "name": "Play" })));
        assert_eq!(patches[1].1, Some(json!({ "color": "#00ff00" })));
    }

    #[test]
    fn reorder_patches_only_the_tags_whose_sort_changed() {
        let f = fake();
        f.ok(
            "GET",
            TAGS,
            json!({ "tags": [
                personal_tag("a", "A", 0),
                personal_tag("b", "B", 1),
                personal_tag("c", "C", 2),
            ] }),
        );
        f.ok("PATCH", "/api/admin/tags/a", json!({}));
        f.ok("PATCH", "/api/admin/tags/b", json!({}));
        let admin = TagsAdmin::new(dyn_of(&f), TAGS, noop());
        admin.load();
        admin.reorder(&["b".to_owned(), "a".to_owned(), "c".to_owned()]);
        let patches = f.requests("PATCH");
        assert_eq!(patches.len(), 2);
        assert_eq!(
            patches[0],
            ("/api/admin/tags/b".to_owned(), Some(json!({ "sort": 0 })))
        );
        assert_eq!(
            patches[1],
            ("/api/admin/tags/a".to_owned(), Some(json!({ "sort": 1 })))
        );
    }

    #[test]
    fn move_by_swaps_with_the_neighbour_and_ignores_the_ends() {
        let f = fake();
        f.ok(
            "GET",
            TAGS,
            json!({ "tags": [personal_tag("a", "A", 0), personal_tag("b", "B", 1)] }),
        );
        f.ok("PATCH", "/api/admin/tags/a", json!({}));
        f.ok("PATCH", "/api/admin/tags/b", json!({}));
        let admin = TagsAdmin::new(dyn_of(&f), TAGS, noop());
        admin.load();
        admin.move_by("a", -1);
        assert!(f.requests("PATCH").is_empty(), "already first");
        admin.move_by("a", 1);
        let patches = f.requests("PATCH");
        assert_eq!(patches.len(), 2);
        // b moves to position 0, a to position 1.
        assert_eq!(
            patches[0],
            ("/api/admin/tags/b".to_owned(), Some(json!({ "sort": 0 })))
        );
        assert_eq!(
            patches[1],
            ("/api/admin/tags/a".to_owned(), Some(json!({ "sort": 1 })))
        );
    }

    #[test]
    fn delete_accepts_both_servers_replies() {
        let f = fake();
        f.ok("DELETE", "/api/admin/tags/t1", Value::Null);
        f.ok("GET", TAGS, json!({ "tags": [] }));
        let admin = TagsAdmin::new(dyn_of(&f), TAGS, noop());
        admin.delete("t1");
        assert!(admin.view().error.is_empty());
        assert_eq!(f.requests("DELETE").len(), 1);

        let g = fake();
        g.ok("DELETE", "/api/admin/tags/t1", json!({ "ok": true }));
        g.ok("GET", TAGS, json!({ "tags": [] }));
        let admin = TagsAdmin::new(dyn_of(&g), TAGS, noop());
        admin.delete("t1");
        assert!(admin.view().error.is_empty());
    }

    #[test]
    fn a_name_clash_from_the_server_is_explained() {
        let f = fake();
        f.err("PATCH", "/api/admin/tags/t1", 409, "name_taken", "");
        f.ok("GET", TAGS, json!({ "tags": [] }));
        let admin = TagsAdmin::new(dyn_of(&f), TAGS, noop());
        admin.rename("t1", "Work");
        assert_eq!(admin.view().error, "That name is already taken.");
        assert!(!admin.view().busy);
    }

    fn built_in_role(id: &str, name: &str, perms: &[&str]) -> Value {
        json!({ "id": id, "name": name, "permissions": perms, "built_in": true })
    }

    fn custom_role(id: &str, name: &str, perms: &[&str]) -> Value {
        json!({ "id": id, "name": name, "permissions": perms, "built_in": false })
    }

    const ROLES: &str = "/v1/admin/drive/roles";

    #[test]
    fn permission_catalog_matches_drive_permissions_in_order() {
        assert_eq!(PERMISSION_INFO.len(), DRIVE_PERMISSIONS.len());
        for (info, key) in PERMISSION_INFO.iter().zip(DRIVE_PERMISSIONS.iter()) {
            assert_eq!(info.key, *key);
            assert!(!info.label.is_empty());
            assert!(!info.description.is_empty());
        }
    }

    #[test]
    fn selecting_a_role_builds_the_matrix_with_labels() {
        let f = fake();
        f.ok(
            "GET",
            ROLES,
            json!({ "roles": [custom_role("r1", "Auditor", &["drive.view", "drive.download"])] }),
        );
        let admin = RolesAdmin::new(dyn_of(&f), ROLES, noop());
        admin.load();
        admin.select("r1");
        let view = admin.view();
        assert_eq!(view.selected.as_deref(), Some("r1"));
        assert_eq!(view.matrix.len(), PERMISSION_INFO.len());
        assert_eq!(view.matrix[0].key, "drive.view");
        assert!(view.matrix[0].granted);
        assert_eq!(view.matrix[0].label, "View");
        assert!(!view.matrix[2].granted, "drive.upload is not granted");
        assert!(view.matrix.iter().all(|r| r.editable));
    }

    #[test]
    fn built_in_roles_are_read_only() {
        let f = fake();
        f.ok(
            "GET",
            ROLES,
            json!({ "roles": [built_in_role("b1", "Viewer", &["drive.view"])] }),
        );
        let admin = RolesAdmin::new(dyn_of(&f), ROLES, noop());
        admin.load();
        admin.select("b1");

        admin.set_granted(1, true);
        assert_eq!(admin.view().error, BUILT_IN_READ_ONLY);
        assert!(!admin.view().draft.unwrap().granted[1]);

        admin.save();
        assert_eq!(admin.view().error, BUILT_IN_READ_ONLY);

        admin.delete();
        assert_eq!(admin.view().error, BUILT_IN_READ_ONLY);

        assert!(
            f.all_methods().iter().all(|m| m == "GET"),
            "nothing written"
        );
    }

    #[test]
    fn a_new_role_posts_permissions_in_catalog_order_and_is_selected_after() {
        let f = fake();
        // The first load sees no roles; the reload after the save sees the new one.
        f.answer(
            "GET",
            ROLES,
            vec![
                Ok(json!({ "roles": [] })),
                Ok(json!({ "roles": [custom_role("r9", "Editor", &["drive.view", "drive.purge"])] })),
            ],
        );
        f.ok(
            "POST",
            ROLES,
            json!({ "role": custom_role("r9", "Editor", &["drive.view", "drive.purge"]) }),
        );
        let admin = RolesAdmin::new(dyn_of(&f), ROLES, noop());
        admin.load();
        admin.start_new();
        admin.set_name("  Editor ");
        // Index 10 is drive.purge.
        admin.set_granted(10, true);
        admin.save();

        let posts = f.requests("POST");
        assert_eq!(posts.len(), 1);
        assert_eq!(
            posts[0].1,
            Some(json!({ "name": "Editor", "permissions": ["drive.view", "drive.purge"] }))
        );
        let view = admin.view();
        assert_eq!(view.selected.as_deref(), Some("r9"));
        assert_eq!(view.draft.unwrap().id.as_deref(), Some("r9"));
        assert!(view.error.is_empty());
    }

    #[test]
    fn saving_an_existing_custom_role_patches_it() {
        let f = fake();
        f.ok(
            "GET",
            ROLES,
            json!({ "roles": [custom_role("r1", "Auditor", &["drive.view"])] }),
        );
        f.ok(
            "PATCH",
            "/v1/admin/drive/roles/r1",
            json!({ "role": custom_role("r1", "Audit", &["drive.view", "drive.download"]) }),
        );
        let admin = RolesAdmin::new(dyn_of(&f), ROLES, noop());
        admin.load();
        admin.select("r1");
        admin.set_name("Audit");
        admin.set_granted(1, true);
        admin.save();
        let patches = f.requests("PATCH");
        assert_eq!(patches.len(), 1);
        assert_eq!(patches[0].0, "/v1/admin/drive/roles/r1");
        assert_eq!(
            patches[0].1,
            Some(json!({ "name": "Audit", "permissions": ["drive.view", "drive.download"] }))
        );
    }

    #[test]
    fn save_refuses_a_role_with_no_permissions() {
        let f = fake();
        let admin = RolesAdmin::new(dyn_of(&f), ROLES, noop());
        admin.start_new();
        admin.set_name("Empty");
        admin.set_granted(0, false);
        admin.save();
        assert!(admin.view().error.contains("at least one permission"));
        assert!(f.all_methods().is_empty());
    }

    #[test]
    fn deleting_a_role_in_use_keeps_it_and_shows_the_server_message() {
        let f = fake();
        f.ok(
            "GET",
            ROLES,
            json!({ "roles": [custom_role("r1", "Auditor", &["drive.view"])] }),
        );
        f.answer(
            "DELETE",
            "/v1/admin/drive/roles/r1",
            vec![Err(DriveError::new(
                Some(409),
                Some("in_use"),
                "2 assignments use this role. Move them to another role first.",
            ))],
        );
        let admin = RolesAdmin::new(dyn_of(&f), ROLES, noop());
        admin.load();
        admin.select("r1");
        admin.delete();
        assert_eq!(
            admin.view().error,
            "2 assignments use this role. Move them to another role first."
        );
        assert_eq!(admin.view().selected.as_deref(), Some("r1"));
    }

    const DRIVE_A: &str = "/v1/admin/drive/assignments?drive=project%3Aaaa";
    const DRIVE_B: &str = "/v1/admin/drive/assignments?drive=project%3Abbb";
    const ASSIGN: &str = "/v1/admin/drive/assignments";

    fn assignment_row(employee: &str, name: Value, role: &str) -> Value {
        json!({
            "employee": { "id": employee, "name": name, "email": format!("{employee}@example.test") },
            "role": { "id": role, "name": "Editor" },
        })
    }

    #[test]
    fn picking_a_drive_queries_with_the_encoded_drive() {
        let f = fake();
        f.ok(
            "GET",
            DRIVE_A,
            json!({ "assignments": [assignment_row("e1", json!("Ada"), "r1")] }),
        );
        let admin = AssignmentsAdmin::new(dyn_of(&f), ASSIGN, noop());
        admin.select_drive("project:aaa");
        let view = admin.view();
        assert_eq!(view.drive, "project:aaa");
        assert_eq!(view.rows.len(), 1);
        assert_eq!(view.rows[0].employee_name.as_deref(), Some("Ada"));
        assert_eq!(f.requests("GET")[0].0, DRIVE_A);
    }

    #[test]
    fn a_null_employee_name_is_allowed() {
        let f = fake();
        f.ok(
            "GET",
            DRIVE_A,
            json!({ "assignments": [assignment_row("e2", Value::Null, "r1")] }),
        );
        let admin = AssignmentsAdmin::new(dyn_of(&f), ASSIGN, noop());
        admin.select_drive("project:aaa");
        assert_eq!(admin.view().rows[0].employee_name, None);
    }

    #[test]
    fn set_role_puts_the_body_then_reloads() {
        let f = fake();
        f.ok("GET", DRIVE_A, json!({ "assignments": [] }));
        f.ok("PUT", DRIVE_A, json!({ "assignment": {} }));
        let admin = AssignmentsAdmin::new(dyn_of(&f), ASSIGN, noop());
        admin.select_drive("project:aaa");
        admin.set_role("e1", "r1");
        let puts = f.requests("PUT");
        assert_eq!(puts.len(), 1);
        assert_eq!(puts[0].0, DRIVE_A);
        assert_eq!(
            puts[0].1,
            Some(json!({ "employee_id": "e1", "role_id": "r1" }))
        );
        assert_eq!(f.requests("GET").len(), 2);
    }

    #[test]
    fn remove_deletes_with_the_employee_in_the_query() {
        let f = fake();
        f.ok("GET", DRIVE_A, json!({ "assignments": [] }));
        f.ok("DELETE", ASSIGN, Value::Null);
        let admin = AssignmentsAdmin::new(dyn_of(&f), ASSIGN, noop());
        admin.select_drive("project:aaa");
        admin.remove("e1");
        let deletes = f.requests("DELETE");
        assert_eq!(deletes.len(), 1);
        assert_eq!(deletes[0].0, format!("{DRIVE_A}&employee=e1"));
    }

    #[test]
    fn a_listing_for_a_drive_left_behind_is_ignored() {
        let f = fake();
        f.ok(
            "GET",
            DRIVE_A,
            json!({ "assignments": [assignment_row("ea", json!("A"), "r1")] }),
        );
        f.ok(
            "GET",
            DRIVE_B,
            json!({ "assignments": [assignment_row("eb", json!("B"), "r1")] }),
        );
        let admin = AssignmentsAdmin::new(dyn_of(&f), ASSIGN, noop());

        *f.hold.lock().unwrap() = true;
        admin.select_drive("project:aaa");
        admin.select_drive("project:bbb");
        // Reply for B first, then for A. A's reply is older and must not win.
        f.release_held();

        let view = admin.view();
        assert_eq!(view.drive, "project:bbb");
        assert_eq!(view.rows.len(), 1);
        assert_eq!(view.rows[0].employee_id, "eb");
    }

    #[test]
    fn a_failed_write_shows_the_message() {
        let f = fake();
        f.ok("GET", DRIVE_A, json!({ "assignments": [] }));
        f.err("PUT", DRIVE_A, 404, "not_found", "There is no such role.");
        let admin = AssignmentsAdmin::new(dyn_of(&f), ASSIGN, noop());
        admin.select_drive("project:aaa");
        admin.set_role("e1", "gone");
        assert_eq!(admin.view().error, "There is no such role.");
    }

    #[test]
    fn writes_need_a_picked_drive() {
        let f = fake();
        let admin = AssignmentsAdmin::new(dyn_of(&f), ASSIGN, noop());
        admin.set_role("e1", "r1");
        assert_eq!(admin.view().error, "Pick a drive first.");
        assert!(f.all_methods().is_empty());
    }
}
