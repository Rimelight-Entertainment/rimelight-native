//! Page types admin (CMS.6, `/admin/content/page-types`): the page types pages are made from, for the selected collection
//! (wiki, blog, docs or legal; the selector is at the top). List, create, edit (label, plural label, icon, colour, routable
//! path pattern, taxonomies feature, and the field list), delete (the 409 "pages still use it" error is shown as a sentence).
//!
//! Field types are the CMS's `FieldType` (`rimelight/packages/cms/src/core/collections/types.ts`), the ones that suit page
//! types. The form offers those; a stored field of another type (json, reference, ...) keeps its type string and shows as
//! an extra choice in its Type picker, so saving never converts it (see `FieldDraft`).
//!
//! The fields go to the server as the CMS field schema: `{"fields": {"<name>": {type, label, required, options?}}, "groups":
//! {...}}`, always sent (an empty `{"fields": {}}` for no fields). The groups come back untouched from the server.
//!
//! The path pattern is the CMS's `features.routable`: a string with `{slug}` and `{collection}`. Empty sends `true` (the
//! default `/<collection>/{slug}`); a non-string loads as empty.
//!
//! The list returns each collection's fields and features, so an edit opens the whole form. Saving sends the whole collection
//! (PATCH), fields included, and the slug only when it changed.

use serde_json::{Value, json};
use space_client::content::{PageType, PageTypeInput, PageTypePatch, Taxonomy};
use space_client::error::ClientError;
use space_page_kit::load::LoadState;
use space_page_kit::lock::lock;
use space_page_kit::page_data::{DataCell, DataSource, error_text};
use std::sync::{Arc, Mutex};

use crate::routes::Collection;
use crate::view::{parse_hex, valid_slug};

/// The collection the selector starts on (the first segment).
const DEFAULT_COLLECTION: Collection = Collection::Wiki;

/// The field types a page type's field can have (the CMS `FieldType` names that suit page types).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    Text,
    Textarea,
    Richtext,
    Number,
    Boolean,
    Select,
    Multiselect,
    Date,
    Datetime,
    Url,
    Email,
    Tags,
    Color,
    Media,
}

impl FieldKind {
    /// Every kind, in the order the picker shows them.
    pub const ALL: [FieldKind; 14] = [
        FieldKind::Text,
        FieldKind::Textarea,
        FieldKind::Richtext,
        FieldKind::Number,
        FieldKind::Boolean,
        FieldKind::Select,
        FieldKind::Multiselect,
        FieldKind::Date,
        FieldKind::Datetime,
        FieldKind::Url,
        FieldKind::Email,
        FieldKind::Tags,
        FieldKind::Color,
        FieldKind::Media,
    ];

    /// The name the server stores (`type` in the field JSON).
    pub fn name(self) -> &'static str {
        match self {
            FieldKind::Text => "text",
            FieldKind::Textarea => "textarea",
            FieldKind::Richtext => "richtext",
            FieldKind::Number => "number",
            FieldKind::Boolean => "boolean",
            FieldKind::Select => "select",
            FieldKind::Multiselect => "multiselect",
            FieldKind::Date => "date",
            FieldKind::Datetime => "datetime",
            FieldKind::Url => "url",
            FieldKind::Email => "email",
            FieldKind::Tags => "tags",
            FieldKind::Color => "color",
            FieldKind::Media => "media",
        }
    }

    /// Whether the kind takes options (`select` and `multiselect`).
    pub fn has_options(self) -> bool {
        matches!(self, FieldKind::Select | FieldKind::Multiselect)
    }

    /// Parses a stored or picked name. Unknown names are `None`.
    pub fn from_name(name: &str) -> Option<FieldKind> {
        FieldKind::ALL.into_iter().find(|k| k.name() == name)
    }

    /// The label the Type picker shows for the kind.
    pub fn label(self) -> &'static str {
        match self {
            FieldKind::Text => "Text",
            FieldKind::Textarea => "Long text",
            FieldKind::Richtext => "Rich text",
            FieldKind::Number => "Number",
            FieldKind::Boolean => "Yes or no",
            FieldKind::Select => "Choice (one)",
            FieldKind::Multiselect => "Choice (several)",
            FieldKind::Date => "Date",
            FieldKind::Datetime => "Date and time",
            FieldKind::Url => "Link",
            FieldKind::Email => "Email",
            FieldKind::Tags => "Tags",
            FieldKind::Color => "Colour",
            FieldKind::Media => "Media",
        }
    }
}

/// One field of a collection, as the editor holds it.
#[derive(Debug, Clone, PartialEq)]
pub struct FieldDraft {
    pub name: String,
    /// The CMS field type name (`text`, `select`, ...). A type the form does not offer (json, reference...) is kept as it
    /// is: it shows as an extra choice and saves unchanged.
    pub kind: String,
    pub label: String,
    pub required: bool,
    /// Select options, one per line in the form (the option's value, which is also its label in the form).
    pub options: Vec<String>,
    /// The definition as the server sent it, without its name (the map key). What the form does not edit (group,
    /// description, default, an unknown type's other keys) and the locales of the label and options come back out of it.
    pub raw: serde_json::Map<String, Value>,
}

/// Whether a field type takes options (`select` and `multiselect`).
fn takes_options(kind: &str) -> bool {
    FieldKind::from_name(kind).is_some_and(FieldKind::has_options)
}

impl FieldDraft {
    /// Checks one field: a lowercase name (letters, digits, underscore, starting with a letter), a label, and at least one
    /// option for a select.
    pub fn validate(&self) -> Result<(), String> {
        let name = &self.name;
        let ok_name = name.chars().next().is_some_and(|c| c.is_ascii_lowercase())
            && name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if !ok_name {
            return Err(format!(
                "Field name \"{name}\" must start with a letter and use lowercase letters, digits and _."
            ));
        }
        if self.label.trim().is_empty() {
            return Err(format!("Field \"{name}\" needs a label."));
        }
        if takes_options(&self.kind) && self.options.iter().all(|o| o.trim().is_empty()) {
            return Err(format!(
                "Select field \"{name}\" needs at least one option."
            ));
        }
        Ok(())
    }

    /// Reads one field of the server's field map: `value` is its definition with the map key added as `name` (the shape
    /// `space_client` gives). `None` when it has no name.
    pub fn from_json(value: &Value) -> Option<FieldDraft> {
        let name = value.get("name")?.as_str()?.to_string();
        let mut raw = value.as_object()?.clone();
        raw.remove("name");
        let kind = raw
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or("text")
            .to_string();
        let label = localized_label(raw.get("label")).unwrap_or_default();
        let options = raw
            .get("options")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|o| o.get("value").and_then(Value::as_str).map(str::to_string))
                    .collect()
            })
            .unwrap_or_default();
        Some(FieldDraft {
            name,
            kind,
            label,
            required: raw
                .get("required")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            options,
            raw,
        })
    }

    /// The field's definition as the server stores it, in the map under its name (no `name` key: the key is the name).
    /// Every key the form does not edit comes back as it was loaded. A select keeps the options' own labels when their
    /// values are unchanged; a new option's label is its value.
    pub fn to_json(&self) -> Value {
        let mut def = self.raw.clone();
        def.insert("type".into(), json!(self.kind));
        def.insert("label".into(), self.label_value());
        def.insert("required".into(), json!(self.required));
        if takes_options(&self.kind) {
            let loaded: &[Value] = self
                .raw
                .get("options")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default();
            let options: Vec<Value> = self
                .options
                .iter()
                .map(|o| o.trim())
                .filter(|o| !o.is_empty())
                .map(|o| {
                    loaded
                        .iter()
                        .find(|l| l.get("value").and_then(Value::as_str) == Some(o))
                        .cloned()
                        .unwrap_or_else(|| json!({ "value": o, "label": { "en": o } }))
                })
                .collect();
            def.insert("options".into(), Value::Array(options));
        } else if FieldKind::from_name(&self.kind).is_some() {
            // A known type that takes no options: a select's options do not follow it.
            def.remove("options");
        }
        // An unknown type keeps its options as they were loaded (the form does not edit them).
        Value::Object(def)
    }

    /// The label as the server stores it: the loaded value when the text is unchanged (so a per-locale label keeps its
    /// other locales), else `{"en": label}`.
    fn label_value(&self) -> Value {
        match self.raw.get("label") {
            Some(loaded)
                if localized_label(Some(loaded)).as_deref() == Some(self.label.as_str()) =>
            {
                loaded.clone()
            }
            _ => json!({ "en": self.label }),
        }
    }
}

/// A label as text: the English text of a per-locale label, or a plain string.
fn localized_label(label: Option<&Value>) -> Option<String> {
    let label = label?;
    label
        .get("en")
        .and_then(Value::as_str)
        .or_else(|| label.as_str())
        .map(str::to_string)
}

/// The page type as the admin form holds it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CollectionDraft {
    /// The collection the page type belongs to (its slug, for example `wiki`).
    pub collection: String,
    /// Set for an existing page type (its slug cannot change).
    pub editing: Option<String>,
    pub slug: String,
    pub label: String,
    pub label_plural: String,
    pub icon: String,
    pub color: String,
    /// The public path pattern (the CMS `routable` string), for example `/wiki/{slug}`. Empty means the default path.
    pub path_pattern: String,
    /// The names of the taxonomies pages of this type can be tagged with.
    pub taxonomies: Vec<String>,
    pub fields: Vec<FieldDraft>,
    /// The field groups as the server sent them (an object). Sent back untouched.
    pub groups: Value,
}

impl CollectionDraft {
    /// Whether the slug differs from the one the page type was loaded with. A new page type always counts.
    fn slug_changed(&self) -> bool {
        self.editing.as_deref() != Some(self.slug.trim())
    }

    /// The choices of the field Type picker: every kind the form offers, then any other type the fields use (shown as
    /// its own name, so it stays selectable and saves unchanged).
    pub fn kind_choices(&self) -> Vec<(String, String)> {
        let mut choices: Vec<(String, String)> = FieldKind::ALL
            .into_iter()
            .map(|k| (k.name().to_string(), k.label().to_string()))
            .collect();
        for field in &self.fields {
            if FieldKind::from_name(&field.kind).is_none()
                && !choices.iter().any(|(value, _)| value == &field.kind)
            {
                choices.push((field.kind.clone(), field.kind.clone()));
            }
        }
        choices
    }

    /// Checks the whole form before any request.
    pub fn validate(&self) -> Result<(), String> {
        if self.label.trim().is_empty() {
            return Err("Give the collection a label.".to_string());
        }
        if self.slug_changed() && !valid_slug(self.slug.trim()) {
            return Err(
                "The slug may use lowercase letters, digits and single hyphens.".to_string(),
            );
        }
        if !self.color.trim().is_empty() && parse_hex(self.color.trim()).is_none() {
            return Err("The colour must be #rrggbb.".to_string());
        }
        let mut names: Vec<&str> = self.fields.iter().map(|f| f.name.as_str()).collect();
        names.sort_unstable();
        if names.windows(2).any(|w| w[0] == w[1]) {
            return Err("Two fields have the same name.".to_string());
        }
        for field in &self.fields {
            field.validate()?;
        }
        Ok(())
    }

    /// The CMS `features.routable` value: the pattern as typed, or `true` (the default path) when it is empty.
    pub fn routable_value(&self) -> Value {
        let pattern = self.path_pattern.trim();
        if pattern.is_empty() {
            json!(true)
        } else {
            json!(pattern)
        }
    }

    /// The request body of a create: every field of the form, the optional ones as set.
    pub fn to_input(&self) -> PageTypeInput {
        let patch = self.to_patch();
        PageTypeInput {
            collection: self.collection.clone(),
            slug: self.slug.clone(),
            label: patch.label.unwrap_or_default(),
            label_plural: patch.label_plural,
            icon: patch.icon,
            color: patch.color,
            features: patch.features,
            fields: patch.fields,
        }
    }

    /// The request body of an update: the whole form (fields included). The collection and the old slug are in the path;
    /// the new slug is sent only when it changed.
    pub fn to_patch(&self) -> PageTypePatch {
        PageTypePatch {
            slug: self.slug_changed().then(|| self.slug.trim().to_string()),
            label: Some(self.label.trim().to_string()),
            label_plural: Some(if self.label_plural.trim().is_empty() {
                self.label.trim().to_string()
            } else {
                self.label_plural.trim().to_string()
            }),
            icon: Some(if self.icon.trim().is_empty() {
                "file-text".to_string()
            } else {
                self.icon.trim().to_string()
            }),
            color: (!self.color.trim().is_empty()).then(|| self.color.trim().to_string()),
            features: Some(json!({
                "routable": self.routable_value(),
                "taxonomies": self.taxonomies,
            })),
            fields: Some(self.field_schema()),
        }
    }

    /// The CMS field schema the server takes: the fields as a map by name (in the form's order) and the groups as loaded.
    /// Always present, so a page type with no fields sends `{"fields": {}, "groups": {}}`.
    fn field_schema(&self) -> Value {
        let mut fields = serde_json::Map::new();
        for field in &self.fields {
            fields.insert(field.name.clone(), field.to_json());
        }
        let groups = if self.groups.is_object() {
            self.groups.clone()
        } else {
            json!({})
        };
        json!({ "fields": fields, "groups": groups })
    }
}

/// The message for a failed delete or save. A 409 on delete means pages still use the page type.
pub fn admin_error(error: &ClientError) -> String {
    match error {
        ClientError::Api { status: 409, .. } => {
            "Pages still use this page type. Move or delete them first.".to_string()
        }
        other => error_text(other),
    }
}

/// One row of the page types list: the page type's name, slug, field count and path pattern (the Table's cells), and its
/// icon name (the Table draws the icon from it).
#[derive(Debug, Clone, PartialEq)]
pub struct CollectionRow {
    pub slug: String,
    pub label: String,
    pub icon: String,
    pub fields: usize,
    pub path: String,
}

/// Maps the list to its rows. The path is the routable pattern; the default `/<collection>/{slug}` when it is on but has
/// no pattern; empty when pages of the type have no public route.
pub fn rows(page_types: &[PageType]) -> Vec<CollectionRow> {
    page_types
        .iter()
        .map(|c| CollectionRow {
            slug: c.slug.clone(),
            label: c.name.clone(),
            icon: c.icon.clone(),
            fields: c.schema.fields.len(),
            path: match &c.routable_path {
                Some(pattern) => pattern.clone(),
                None if c.routable => format!("/{}/{{slug}}", c.collection),
                None => String::new(),
            },
        })
        .collect()
}

/// Every icon name the Slint `Icons.icon-for` maps (packages/ui/rimelight_ui/ui/icons.slint). The picker offers these.
pub const ICON_NAMES: &[&str] = &[
    "activity",
    "app-window",
    "arrow-down",
    "arrow-left",
    "arrow-left-right",
    "arrow-right",
    "arrow-up",
    "at-sign",
    "ban",
    "banknote",
    "bell",
    "book-marked",
    "book-open",
    "archive",
    "book-user",
    "bookmark",
    "bot",
    "newspaper",
    "box",
    "boxes",
    "briefcase",
    "briefcase-business",
    "bring-to-front",
    "bug",
    "building",
    "building-2",
    "calendar",
    "calendar-check",
    "calendar-days",
    "calendar-plus",
    "calendar-range",
    "chart-column",
    "chart-pie",
    "check",
    "chevron-down",
    "chevron-left",
    "chevron-right",
    "chevrons-up-down",
    "circle",
    "circle-check",
    "circle-dot",
    "circle-question-mark",
    "circle-x",
    "clipboard-check",
    "clipboard-list",
    "clock",
    "columns-2",
    "compass",
    "concierge-bell",
    "contact",
    "copy",
    "copy-plus",
    "credit-card",
    "database",
    "diamond",
    "door-open",
    "ellipsis",
    "ellipsis-vertical",
    "eraser",
    "external-link",
    "eye",
    "eye-off",
    "file-chart-column",
    "file-chart-line",
    "file-check",
    "file-pen",
    "file-pen-line",
    "file-signature",
    "file-spreadsheet",
    "file-text",
    "flag",
    "flip-horizontal-2",
    "flip-vertical-2",
    "folder",
    "folder-kanban",
    "folder-open",
    "folders",
    "frame",
    "funnel",
    "gamepad-2",
    "gantt-chart",
    "gauge",
    "git-branch",
    "git-merge",
    "git-pull-request",
    "graduation-cap",
    "hand",
    "hand-coins",
    "handshake",
    "hash",
    "headset",
    "heart-handshake",
    "history",
    "house",
    "id-card",
    "image",
    "image-plus",
    "info",
    "kanban",
    "key-round",
    "keyboard",
    "landmark",
    "languages",
    "laptop",
    "layers",
    "layout-dashboard",
    "layout-panel-top",
    "link",
    "list",
    "list-checks",
    "list-todo",
    "lock",
    "lock-open",
    "log-out",
    "mail",
    "map",
    "map-pin",
    "maximize",
    "megaphone",
    "message-circle",
    "message-square",
    "message-square-reply",
    "messages-square",
    "mic",
    "mic-off",
    "minus",
    "monitor",
    "moon",
    "mouse-pointer-2",
    "move-up-right",
    "music",
    "network",
    "notebook",
    "notebook-pen",
    "package",
    "package-check",
    "palm-tree",
    "panel-left",
    "paperclip",
    "pause",
    "pen-tool",
    "pencil",
    "percent",
    "phone-call",
    "phone-off",
    "pie-chart",
    "pin",
    "pipette",
    "plane",
    "play",
    "plug",
    "plug-zap",
    "plus",
    "presentation",
    "receipt",
    "receipt-text",
    "redo-2",
    "repeat",
    "rocket",
    "rotate-cw",
    "scale",
    "scan",
    "school",
    "scroll-text",
    "search",
    "send",
    "send-to-back",
    "settings",
    "share-2",
    "shield",
    "shield-check",
    "shopping-cart",
    "slash",
    "smartphone",
    "square",
    "square-check",
    "stamp",
    "star",
    "sun",
    "table-properties",
    "tag",
    "target",
    "thumbs-up",
    "ticket",
    "timer",
    "trash",
    "triangle-alert",
    "truck",
    "type",
    "type-mono",
    "type-sans",
    "type-serif",
    "undo-2",
    "upload",
    "user-check",
    "user-cog",
    "user-minus",
    "user-plus",
    "user-round",
    "user-search",
    "users",
    "users-round",
    "video",
    "volume-2",
    "volume-x",
    "wallet",
    "warehouse",
    "webhook",
    "workflow",
    "x",
    "zap",
    "zoom-in",
    "zoom-out",
    "align-left",
    "arrow-down-a-z",
    "arrow-down-left",
    "audio-lines",
    "brush",
    "camera",
    "cast",
    "chevron-up",
    "cloud",
    "crop",
    "disc",
    "download",
    "dumbbell",
    "file-code",
    "file-plus",
    "film",
    "fit",
    "folder-plus",
    "folder-search",
    "fullscreen",
    "gift",
    "grid-3x3",
    "heart",
    "highlighter",
    "inbox",
    "indent-increase",
    "lasso",
    "list-indent",
    "list-tree",
    "md-editor",
    "minimize-2",
    "move",
    "music-2",
    "paint-bucket",
    "printer",
    "radio",
    "record",
    "resize",
    "ruler",
    "save",
    "save-as",
    "scissors",
    "skip-forward",
    "step-back",
    "step-forward",
    "sparkles",
    "square-check-big",
    "square-dashed",
    "square-stop",
    "sticky-note",
    "subtitles",
    "text-scan",
    "text-wrap",
    "tv",
];

/// One taxonomy the form offers, and whether the page type uses it.
#[derive(Debug, Clone, PartialEq)]
pub struct TaxonomyChoice {
    pub name: String,
    pub label: String,
    pub checked: bool,
}

/// The icon names the picker may offer that match `query` (a case-insensitive substring; empty matches all). Every name is
/// in the Slint `Icons` set; the window drops any that has no image.
pub fn icon_names(query: &str) -> Vec<String> {
    let q = query.trim().to_lowercase();
    ICON_NAMES
        .iter()
        .filter(|name| q.is_empty() || name.contains(q.as_str()))
        .map(|name| name.to_string())
        .collect()
}

/// The window side of the page types admin page.
pub trait CollectionsWindow: slint::ComponentHandle + 'static {
    fn show_state(&self, state: LoadState);
    fn show_error(&self, text: &str);
    fn show_rows(&self, rows: Vec<CollectionRow>);
    /// The form: `None` closes it.
    fn show_form(&self, draft: Option<CollectionDraft>);
    /// The taxonomy choices of the open form, with the summary the field shows.
    fn show_taxonomies(&self, choices: Vec<TaxonomyChoice>, summary: &str);
    /// The icons the picker offers (names in the `Icons` set).
    fn show_icons(&self, names: Vec<String>);
    /// The icon picker's search text changed.
    fn on_icon_search(&self, f: impl Fn(String) + 'static);
    fn show_form_error(&self, text: &str);
    fn show_notice(&self, text: &str);
    fn ask_reload(&self);
    fn on_reload(&self, f: impl Fn() + 'static);
    /// The selector chose a collection (its slug: wiki, blog, docs or legal).
    fn on_select(&self, f: impl Fn(String) + 'static);
    fn on_new(&self, f: impl Fn() + 'static);
    fn on_edit(&self, f: impl Fn(String) + 'static);
    fn on_cancel(&self, f: impl Fn() + 'static);
    fn on_save(&self, f: impl Fn() + 'static);
    fn on_delete(&self, f: impl Fn(String) + 'static);
    /// A form value changed: index -1 is the page type's own field; otherwise the field at that index. `key` names it.
    fn on_form_field(&self, f: impl Fn(i32, String, String) + 'static);
    fn on_field_add(&self, f: impl Fn() + 'static);
    fn on_field_remove(&self, f: impl Fn(i32) + 'static);
}

struct Shared {
    generation: u64,
    /// The selected collection; the list and the form act on it.
    collection: Collection,
    page_types: Vec<PageType>,
    /// The taxonomies of the site, loaded with the page types.
    taxonomies: Vec<Taxonomy>,
    loaded: bool,
    error: Option<String>,
    draft: Option<CollectionDraft>,
}

impl Default for Shared {
    fn default() -> Self {
        Self {
            generation: 0,
            collection: DEFAULT_COLLECTION,
            page_types: Vec::new(),
            taxonomies: Vec::new(),
            loaded: false,
            error: None,
            draft: None,
        }
    }
}

/// The page types admin page. Clones share the state.
pub struct Collections<W: CollectionsWindow> {
    ui: slint::Weak<W>,
    data: DataCell,
    shared: Arc<Mutex<Shared>>,
}

impl<W: CollectionsWindow> Clone for Collections<W> {
    fn clone(&self) -> Self {
        Self {
            ui: self.ui.clone(),
            data: self.data.clone(),
            shared: self.shared.clone(),
        }
    }
}

/// Wires the page's callbacks on `ui`. `data` is the session's slot, as the other pages use it.
pub fn wire<W: CollectionsWindow>(ui: &W, data: DataCell) -> Collections<W> {
    let page = Collections {
        ui: ui.as_weak(),
        data,
        shared: Arc::new(Mutex::new(Shared::default())),
    };
    let p = page.clone();
    ui.on_reload(move || p.load());
    let p = page.clone();
    ui.on_select(move |slug| p.select(&slug));
    let p = page.clone();
    ui.on_new(move || p.open_form(None));
    let p = page.clone();
    ui.on_edit(move |slug| p.open_form(Some(slug)));
    let p = page.clone();
    ui.on_cancel(move || p.close_form());
    let p = page.clone();
    ui.on_save(move || p.save());
    let p = page.clone();
    ui.on_delete(move |slug| p.delete(&slug));
    let p = page.clone();
    ui.on_form_field(move |index, key, value| p.set_field(index, &key, &value));
    let p = page.clone();
    ui.on_field_add(move || p.add_field());
    let p = page.clone();
    ui.on_field_remove(move |index| p.remove_field(index));
    let p = page.clone();
    ui.on_icon_search(move |query| ui_show_icons(&p, &query));
    page
}

/// Sends the icons whose names match `query` to the picker.
fn ui_show_icons<W: CollectionsWindow>(page: &Collections<W>, query: &str) {
    if let Some(ui) = page.ui.upgrade() {
        ui.show_icons(icon_names(query));
    }
}

/// Shows the open form, with its taxonomy choices and the summary of the chosen ones.
fn push_form<W: CollectionsWindow>(ui: &W, draft: &CollectionDraft, taxonomies: &[Taxonomy]) {
    ui.show_form(Some(draft.clone()));
    let choices: Vec<TaxonomyChoice> = taxonomies
        .iter()
        .map(|t| TaxonomyChoice {
            name: t.name.clone(),
            label: t.label.clone(),
            checked: draft.taxonomies.contains(&t.name),
        })
        .collect();
    let summary = choices
        .iter()
        .filter(|c| c.checked)
        .map(|c| c.label.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    ui.show_taxonomies(choices, &summary);
}

impl<W: CollectionsWindow> Collections<W> {
    fn run<T, F, Fut, D>(&self, work: F, done: D)
    where
        T: Send + 'static,
        F: FnOnce(Arc<space_client::api::ApiClient>, String) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = Result<T, ClientError>>,
        D: FnOnce(&W, Result<T, ClientError>) + Send + 'static,
    {
        let source: Option<Arc<DataSource>> = self.data.borrow().clone();
        if let Some(source) = source {
            source.fetch(&self.ui, work, done);
        }
    }

    /// Chooses the collection the list and the form act on, then reloads the list. An open form is closed (it was for
    /// the old collection). An unknown slug is ignored.
    fn select(&self, slug: &str) {
        let Some(collection) = Collection::from_slug(slug) else {
            return;
        };
        let Some(ui) = self.ui.upgrade() else { return };
        {
            let mut s = lock(&self.shared);
            if s.collection == collection {
                return;
            }
            s.collection = collection;
            s.draft = None;
        }
        ui.show_form(None);
        self.load();
    }

    /// Loads the page types of the selected collection. The shell calls it when the page types route opens.
    pub fn load(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let (generation, collection) = {
            let mut s = lock(&self.shared);
            s.generation += 1;
            s.loaded = false;
            s.error = None;
            ui.show_state(LoadState::Loading);
            (s.generation, s.collection)
        };
        let shared = self.shared.clone();
        self.run(
            move |api, token| async move {
                let page_types = api.content_page_types(&token, collection.slug()).await?;
                // The taxonomy list only fills the Taxonomies picker; when it fails the page types still load.
                let taxonomies = api.content_taxonomies(&token).await.unwrap_or_default();
                Ok((page_types, taxonomies))
            },
            move |ui, result| {
                let mut s = lock(&shared);
                if s.generation != generation {
                    return;
                }
                match result {
                    Ok((page_types, taxonomies)) => {
                        s.page_types = page_types;
                        s.taxonomies = taxonomies;
                        s.loaded = true;
                        ui.show_rows(rows(&s.page_types));
                        ui.show_state(if s.page_types.is_empty() {
                            LoadState::Empty
                        } else {
                            LoadState::Loaded
                        });
                    }
                    Err(e) => {
                        let text = error_text(&e);
                        s.error = Some(text.clone());
                        ui.show_state(LoadState::Error);
                        ui.show_error(&text);
                    }
                }
            },
        );
    }

    /// Opens the form: blank for a new page type of the selected collection, else the list's labels for `slug`.
    fn open_form(&self, slug: Option<String>) {
        let Some(ui) = self.ui.upgrade() else { return };
        let (selected, taxonomies) = {
            let s = lock(&self.shared);
            (s.collection, s.taxonomies.clone())
        };
        ui.show_icons(icon_names(""));
        let draft = match slug {
            None => CollectionDraft {
                collection: selected.slug().to_string(),
                path_pattern: format!("/{}/{{slug}}", selected.slug()),
                ..CollectionDraft::default()
            },
            Some(slug) => {
                let s = lock(&self.shared);
                let Some(c) = s.page_types.iter().find(|c| c.slug == slug) else {
                    return;
                };
                CollectionDraft {
                    collection: c.collection.clone(),
                    editing: Some(c.slug.clone()),
                    slug: c.slug.clone(),
                    label: c.name.clone(),
                    label_plural: c.label_plural.clone().unwrap_or_else(|| c.name.clone()),
                    icon: c.icon.clone(),
                    color: c.color.clone().unwrap_or_default(),
                    // A non-string `routable` (true, or the old boolean) is the default path: an empty field.
                    path_pattern: c
                        .features
                        .get("routable")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    taxonomies: c
                        .features
                        .get("taxonomies")
                        .and_then(Value::as_array)
                        .map(|names| {
                            names
                                .iter()
                                .filter_map(|n| n.as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default(),
                    fields: c
                        .schema
                        .fields
                        .iter()
                        .filter_map(FieldDraft::from_json)
                        .collect(),
                    groups: c.schema.groups.clone(),
                }
            }
        };
        lock(&self.shared).draft = Some(draft.clone());
        push_form(&ui, &draft, &taxonomies);
    }

    fn close_form(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        lock(&self.shared).draft = None;
        ui.show_form(None);
    }

    /// One field of the form changed. `index` -1 is the page type's own field; `key` names it.
    fn set_field(&self, index: i32, key: &str, value: &str) {
        let Some(ui) = self.ui.upgrade() else { return };
        let mut s = lock(&self.shared);
        let taxonomies = s.taxonomies.clone();
        let Some(draft) = s.draft.as_mut() else {
            return;
        };
        if index < 0 {
            match key {
                "slug" => draft.slug = value.to_string(),
                "label" => draft.label = value.to_string(),
                "plural" => draft.label_plural = value.to_string(),
                "icon" => draft.icon = value.to_string(),
                "color" => draft.color = value.to_string(),
                "path" => draft.path_pattern = value.to_string(),
                // Toggles one taxonomy (its name) in the page type's list.
                "taxonomy" => {
                    if let Some(at) = draft.taxonomies.iter().position(|n| n == value) {
                        draft.taxonomies.remove(at);
                    } else {
                        draft.taxonomies.push(value.to_string());
                    }
                }
                _ => {}
            }
        } else if let Some(field) = usize::try_from(index)
            .ok()
            .and_then(|i| draft.fields.get_mut(i))
        {
            match key {
                "name" => field.name = value.to_string(),
                "kind" => field.kind = value.to_string(),
                "label" => field.label = value.to_string(),
                "required" => field.required = value == "true",
                "options" => field.options = value.lines().map(str::to_string).collect(),
                _ => {}
            }
        }
        push_form(&ui, draft, &taxonomies);
    }

    fn add_field(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let mut s = lock(&self.shared);
        let taxonomies = s.taxonomies.clone();
        let Some(draft) = s.draft.as_mut() else {
            return;
        };
        draft.fields.push(FieldDraft {
            name: format!("field_{}", draft.fields.len() + 1),
            kind: FieldKind::Text.name().to_string(),
            label: String::new(),
            required: false,
            options: Vec::new(),
            raw: serde_json::Map::new(),
        });
        push_form(&ui, draft, &taxonomies);
    }

    fn remove_field(&self, index: i32) {
        let Some(ui) = self.ui.upgrade() else { return };
        let mut s = lock(&self.shared);
        let taxonomies = s.taxonomies.clone();
        let Some(draft) = s.draft.as_mut() else {
            return;
        };
        if let Ok(i) = usize::try_from(index)
            && i < draft.fields.len()
        {
            draft.fields.remove(i);
        }
        push_form(&ui, draft, &taxonomies);
    }

    /// Saves the form. A new page type is created; an existing one is updated with its whole form (fields included).
    fn save(&self) {
        let Some(ui) = self.ui.upgrade() else { return };
        let draft = lock(&self.shared).draft.clone();
        let Some(draft) = draft else { return };
        if let Err(text) = draft.validate() {
            ui.show_form_error(&text);
            return;
        }
        let done = move |ui: &W, result: Result<PageType, ClientError>| match result {
            Ok(_) => {
                ui.show_form(None);
                ui.ask_reload();
            }
            Err(e) => ui.show_form_error(&admin_error(&e)),
        };
        match draft.editing.clone() {
            Some(slug) => {
                let collection = draft.collection.clone();
                let patch = draft.to_patch();
                self.run(
                    move |api, token| async move {
                        api.update_content_page_type(&token, &collection, &slug, &patch)
                            .await
                    },
                    done,
                )
            }
            None => {
                let input = draft.to_input();
                self.run(
                    move |api, token| async move { api.create_content_page_type(&token, &input).await },
                    done,
                )
            }
        }
    }

    fn delete(&self, slug: &str) {
        let collection = lock(&self.shared).collection.slug();
        let slug = slug.to_string();
        self.run(
            move |api, token| async move {
                api.delete_content_page_type(&token, collection, &slug)
                    .await
            },
            move |ui, result| match result {
                Ok(_) => ui.ask_reload(),
                Err(e) => ui.show_notice(&admin_error(&e)),
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(name: &str, kind: &str, label: &str) -> FieldDraft {
        FieldDraft {
            name: name.into(),
            kind: kind.into(),
            label: label.into(),
            required: false,
            options: Vec::new(),
            raw: serde_json::Map::new(),
        }
    }

    /// A field as `space_client` hands it over: the server's definition with its map key as `name`.
    fn loaded(def: Value) -> FieldDraft {
        FieldDraft::from_json(&def).expect("a field with a name")
    }

    fn draft() -> CollectionDraft {
        CollectionDraft {
            collection: "wiki".into(),
            slug: "guide".into(),
            label: "Guide".into(),
            ..CollectionDraft::default()
        }
    }

    #[test]
    fn field_kinds_round_trip_their_names() {
        for kind in FieldKind::ALL {
            assert_eq!(FieldKind::from_name(kind.name()), Some(kind));
        }
        assert_eq!(FieldKind::from_name("json"), None);
        assert_eq!(FieldKind::from_name("date"), Some(FieldKind::Date));
    }

    #[test]
    fn the_path_pattern_is_the_routable_string_or_true_when_empty() {
        let mut d = draft();
        assert_eq!(d.to_patch().features.unwrap()["routable"], true);
        d.path_pattern = " /wiki/{slug} ".into();
        assert_eq!(d.to_patch().features.unwrap()["routable"], "/wiki/{slug}");
    }

    #[test]
    fn taxonomies_are_sent_as_names() {
        let mut d = draft();
        d.taxonomies = vec!["tags".into(), "categories".into()];
        let features = d.to_patch().features.expect("features");
        assert_eq!(features["taxonomies"], json!(["tags", "categories"]));
        assert!(features.get("pathPattern").is_none());
        assert!(features["taxonomies"].is_array());
    }

    #[test]
    fn icon_search_is_a_substring_match_over_the_known_names() {
        let names = icon_names("file");
        assert!(names.iter().all(|n| n.contains("file")));
        assert!(names.contains(&"file-text".to_string()));
        assert_eq!(icon_names("").len(), ICON_NAMES.len());
    }

    #[test]
    fn a_good_form_validates_and_builds_the_input() {
        let mut d = draft();
        d.fields.push(field("summary", "textarea", "Summary"));
        assert_eq!(d.validate(), Ok(()));
        let input = d.to_input();
        assert_eq!(input.collection, "wiki");
        assert_eq!(input.slug, "guide");
        assert_eq!(input.label_plural.as_deref(), Some("Guide"));
        assert_eq!(input.icon.as_deref(), Some("file-text"));
        assert_eq!(input.color, None);
        let fields = input.fields.expect("fields are sent on create");
        assert_eq!(fields["fields"]["summary"]["type"], "textarea");
        assert_eq!(
            fields["fields"]["summary"]["label"],
            json!({ "en": "Summary" })
        );
        assert!(fields["fields"]["summary"].get("name").is_none());
        assert_eq!(fields["groups"], json!({}));
    }

    /// The server takes the field schema as a map by name and always wants it, even with no fields.
    #[test]
    fn fields_are_sent_as_a_map_by_name_and_always_present() {
        let empty = draft().to_patch();
        assert_eq!(empty.fields, Some(json!({ "fields": {}, "groups": {} })));

        let mut d = draft();
        d.fields.push(field("a", "text", "A"));
        d.fields.push(field("b", "boolean", "B"));
        let sent = d.to_patch().fields.expect("fields");
        let names: Vec<&str> = sent["fields"]
            .as_object()
            .expect("a map")
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(names, ["a", "b"], "the form's order is kept");
    }

    /// A select sends its options as `{value, label}`, and the options the form does not change keep their labels.
    #[test]
    fn a_select_sends_its_options_and_keeps_loaded_labels() {
        let mut d = draft();
        d.fields.push(loaded(json!({
            "name": "tone",
            "type": "select",
            "label": "Tone",
            "options": [
                { "value": "warm", "label": { "en": "Warm", "pt": "Quente" } },
                { "value": "cool", "label": { "en": "Cool" } },
            ],
        })));
        d.fields[0].options.push("new".into());
        let sent = d.to_patch().fields.expect("fields");
        let options = &sent["fields"]["tone"]["options"];
        assert_eq!(
            options[0],
            json!({ "value": "warm", "label": { "en": "Warm", "pt": "Quente" } })
        );
        assert_eq!(
            options[1],
            json!({ "value": "cool", "label": { "en": "Cool" } })
        );
        assert_eq!(
            options[2],
            json!({ "value": "new", "label": { "en": "new" } })
        );
    }

    /// Loading and saving an unchanged schema gives back the same definitions, groups and field order: a field's group,
    /// description and the locales of its label survive an edit to another field.
    #[test]
    fn a_loaded_schema_saves_back_unchanged() {
        let groups = json!({ "meta": { "label": { "en": "Meta" } } });
        let era = json!({
            "type": "text",
            "label": { "en": "Era", "pt": "Era (pt)" },
            "required": true,
            "group": "meta",
            "description": { "en": "When it happened" },
        });
        let kind = json!({ "type": "boolean", "label": "Canon" });
        let mut d = draft();
        d.editing = Some("guide".into());
        d.groups = groups.clone();
        d.fields.push(loaded(json!({ "name": "era", "type": "text", "label": { "en": "Era", "pt": "Era (pt)" }, "required": true, "group": "meta", "description": { "en": "When it happened" } })));
        d.fields.push(loaded(
            json!({ "name": "canon", "type": "boolean", "label": "Canon" }),
        ));
        d.fields[1].label = "Canon (renamed)".into();

        let sent = d.to_patch().fields.expect("fields");
        assert_eq!(sent["groups"], groups);
        assert_eq!(
            sent["fields"]["era"], era,
            "an untouched field keeps its keys and locales"
        );
        assert_eq!(
            sent["fields"]["canon"]["label"],
            json!({ "en": "Canon (renamed)" })
        );
        assert_eq!(sent["fields"]["canon"]["type"], kind["type"]);
        let order: Vec<&str> = sent["fields"]
            .as_object()
            .expect("a map")
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(order, ["era", "canon"]);
    }

    /// A type the form does not offer keeps its type string and its other keys, and saves untouched. It is an extra choice
    /// in the Type picker, and no options are added to it.
    #[test]
    fn an_unknown_type_round_trips_untouched() {
        let def = json!({
            "type": "json",
            "label": "Payload",
            "required": false,
            "defaultValue": { "a": 1 },
            "group": "data",
        });
        let mut d = draft();
        d.editing = Some("guide".into());
        d.fields.push(loaded(json!({ "name": "payload", "type": "json", "label": "Payload", "required": false, "defaultValue": { "a": 1 }, "group": "data" })));
        assert_eq!(d.fields[0].kind, "json");
        assert_eq!(d.validate(), Ok(()));
        let sent = d.to_patch().fields.expect("fields");
        assert_eq!(sent["fields"]["payload"], def);
        assert!(sent["fields"]["payload"].get("options").is_none());

        let choices = d.kind_choices();
        assert!(choices.contains(&("json".to_string(), "json".to_string())));
        assert_eq!(choices.iter().filter(|(v, _)| v == "json").count(), 1);
        assert_eq!(choices[0], ("text".to_string(), "Text".to_string()));
    }

    #[test]
    fn an_update_sends_the_form_without_the_slug_or_collection() {
        let mut d = draft();
        d.editing = Some("guide".into());
        d.color = "#0af".into();
        let patch = d.to_patch();
        assert_eq!(patch.label.as_deref(), Some("Guide"));
        assert_eq!(patch.color.as_deref(), Some("#0af"));
        let json = serde_json::to_value(&patch).expect("serializes");
        assert!(json.get("slug").is_none(), "an unchanged slug is not sent");
        assert!(json.get("collection").is_none());
        assert_eq!(json["features"]["routable"], true);
    }

    /// The slug goes in the PATCH body only when it changed; the path still names the loaded slug.
    #[test]
    fn a_changed_slug_is_sent_and_an_unchanged_one_is_not() {
        let mut d = draft();
        d.editing = Some("guide".into());
        d.slug = "handbook".into();
        assert_eq!(d.to_patch().slug.as_deref(), Some("handbook"));
        assert_eq!(d.validate(), Ok(()));
        d.slug = "Hand Book".into();
        assert!(d.validate().is_err());
        d.slug = "guide".into();
        assert_eq!(d.to_patch().slug, None);
    }

    #[test]
    fn a_loaded_field_list_keeps_the_schema_map_order() {
        let defs = [
            json!({ "name": "zeta", "type": "text", "label": "Z" }),
            json!({ "name": "alpha", "type": "number", "label": "A" }),
        ];
        let fields: Vec<FieldDraft> = defs.iter().filter_map(FieldDraft::from_json).collect();
        let names: Vec<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["zeta", "alpha"]);
        assert_eq!(fields[1].kind, "number");
    }

    #[test]
    fn bad_forms_are_refused_with_a_sentence() {
        let mut no_label = draft();
        no_label.label = " ".into();
        assert!(no_label.validate().is_err());

        let mut bad_slug = draft();
        bad_slug.slug = "Wiki Page".into();
        assert!(bad_slug.validate().is_err());

        let mut bad_colour = draft();
        bad_colour.color = "red".into();
        assert!(bad_colour.validate().is_err());

        let mut dup = draft();
        dup.fields.push(field("a", "text", "A"));
        dup.fields.push(field("a", "text", "A again"));
        assert!(dup.validate().is_err());

        let mut select = draft();
        let mut f = field("kind", "select", "Kind");
        f.options = vec!["  ".into()];
        select.fields.push(f);
        assert!(select.validate().is_err());
    }

    #[test]
    fn a_409_on_delete_reads_as_pages_still_use_it() {
        let err = ClientError::Api {
            status: 409,
            error: "conflict".into(),
            message: "in use".into(),
        };
        assert_eq!(
            admin_error(&err),
            "Pages still use this page type. Move or delete them first."
        );
    }

    #[test]
    fn selecting_an_unknown_collection_has_no_meaning() {
        assert_eq!(Collection::from_slug("news"), None);
        assert_eq!(Collection::from_slug("legal"), Some(Collection::Legal));
        assert_eq!(DEFAULT_COLLECTION.slug(), "wiki");
    }
}
