//! The editor's behaviour in plain Rust. [`EditorController`] owns the [`EditorDoc`] and the editor state (locale, focus,
//! block selection, the `@` and `:` menus, the add-block dialog, the block menu, the link prompt, the comment panel, the
//! inspector), and
//! turns every user action into document edits plus a list of [`ControllerEffect`]s for the app to act on. It has no
//! Slint types, so the keyboard map, the markdown shortcuts and the menus are unit-tested in `tests/controller.rs`.
//!
//! Positions. A row is an index into the display-order list of blocks (`rows`). A caret is a pair of byte offsets
//! (`anchor`, `head`) into the plain text of the row's inline field. Both come from the Slint `TextInput`, which the
//! app reports through [`EditorController::caret_moved`] before every key and every text edit.
//!
//! Block type names are the registry's (`rimelight_content/registry/blocks.json`), for example `ParagraphBlock`.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Display;
use std::ops::Range;

use rimelight_content::editor::{
    BlockAccess, BlockRow, EditorDoc, LockedProps, MarkKind, Mention, TextValue, VALUES,
};
use rimelight_content::registry;
use rimelight_content::sync::RemoteCursor;
use rimelight_keymap::{ActionDef, Chord, Keymap, Platform};
use serde_json::{Map, Value, json};

use crate::emoji;
use crate::layout::{caret_rect, line_edges, offset_at};
use crate::view::{DriveBadge, DriveRowView, RowView, font_size, row_view};
use crate::webview::embed_url;

const PARAGRAPH: &str = "ParagraphBlock";
const SECTION: &str = "SectionBlock";
const UNORDERED_LIST: &str = "UnorderedListBlock";
const ORDERED_LIST: &str = "OrderedListBlock";
const LIST_ITEM: &str = "ListItemBlock";
const QUOTE: &str = "QuoteBlock";
const CODE: &str = "CodeBlock";
const DIVIDER: &str = "DividerBlock";

/// The locales the locale switcher offers, with their names. A locale appears in the switcher once it has text.
const OFFERED_LOCALES: [(&str, &str); 3] =
    [("en", "English"), ("pt-BR", "Português"), ("es", "Español")];

/// Search words for the add-block dialog, by block type (beyond the registry label and category).
const KEYWORDS: &[(&str, &[&str])] = &[
    ("ParagraphBlock", &["text", "paragraph"]),
    (
        "SectionBlock",
        &["heading", "title", "header", "h1", "h2", "h3"],
    ),
    ("CalloutBlock", &["note", "info", "warning", "tip", "alert"]),
    ("UnorderedListBlock", &["bullet", "bulleted", "list", "ul"]),
    ("OrderedListBlock", &["numbered", "ordered", "list", "ol"]),
    ("ImageBlock", &["picture", "photo", "img"]),
    ("CodeBlock", &["code", "snippet", "fence", "source"]),
    ("TableBlock", &["grid", "data", "spreadsheet"]),
    ("TabsBlock", &["tab", "tabs", "panels"]),
    ("StepsBlock", &["steps", "procedure", "instructions"]),
    ("CardsBlock", &["cards", "tiles", "grid"]),
    ("FileTreeBlock", &["files", "tree", "folder", "directory"]),
    (
        "RadarChart",
        &["radar", "spider", "polar", "chart", "graph"],
    ),
    ("LivePreviewBlock", &["preview", "demo", "component", "web"]),
    ("DividerBlock", &["rule", "hr", "line", "separator"]),
    ("QuoteBlock", &["quote", "blockquote", "citation"]),
    ("EmbedBlock", &["video", "youtube", "embed", "media"]),
    ("ScriptBlock", &["screenplay", "script", "film"]),
    ("SceneBlock", &["scene", "slugline", "location"]),
    ("DialogueBlock", &["dialogue", "character", "line"]),
    (
        "ComponentApi",
        &["api", "docs", "props", "component", "web"],
    ),
];

/// The order the add-block dialog groups by category. Unknown categories sort last.
const CATEGORY_ORDER: [&str; 6] = ["text", "structure", "media", "data", "embed", "screenplay"];

/// A key, as the editor reads it. Slint reports special keys as private-use control codes in the event text; see
/// [`KeyInput::from_slint`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    Enter,
    Backspace,
    Delete,
    Tab,
    Escape,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    Char(char),
    /// Anything else (function keys, IME composition).
    Other,
}

/// The modifier keys down with a key.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub control: bool,
    pub shift: bool,
    pub alt: bool,
    pub meta: bool,
}

impl Mods {
    /// Whether the platform's primary modifier is held: Cmd on macOS, Ctrl elsewhere. The other key does not count.
    pub fn primary(self, platform: Platform) -> bool {
        platform.primary_down(self.control, self.meta)
    }
}

/// One key press with its modifiers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyInput {
    pub key: Key,
    pub mods: Mods,
}

impl KeyInput {
    /// Reads a Slint key event. `text` is the event's text. Slint sets it to a control character or a private-use
    /// code for special keys (`Key.Backspace` is U+0008, `Key.Return` U+000A, `Key.UpArrow` U+F700, and so on).
    // UNSURE: the code points are copied from Slint's `Key` enum; confirm them against slint 1.18.1.
    pub fn from_slint(text: &str, mods: Mods) -> Self {
        let mut chars = text.chars();
        let key = match (chars.next(), chars.next()) {
            (Some(c), None) => match c {
                '\u{0008}' => Key::Backspace,
                '\u{0009}' => Key::Tab,
                '\n' | '\r' => Key::Enter,
                '\u{001b}' => Key::Escape,
                '\u{007f}' => Key::Delete,
                '\u{F700}' => Key::Up,
                '\u{F701}' => Key::Down,
                '\u{F702}' => Key::Left,
                '\u{F703}' => Key::Right,
                '\u{F729}' => Key::Home,
                '\u{F72B}' => Key::End,
                c if ('\u{F700}'..='\u{F8FF}').contains(&c) => Key::Other,
                c => Key::Char(c),
            },
            _ => Key::Other,
        };
        Self { key, mods }
    }
}

/// A change to a comment, for the app to send to the API. The editor never talks to the network itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommentRequest {
    /// A new thread (`parent_id` None) on `block_id` (empty for a page-level comment), or a reply to `parent_id`.
    Submit {
        block_id: String,
        parent_id: Option<String>,
        body: String,
    },
    Resolve {
        id: String,
    },
    Reopen {
        id: String,
    },
}

/// What the drive file picker asks the app to do. The app drives its `DriveController` (and its upload queue) and
/// answers with [`EditorController::set_drive_listing`] each time the listing changes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DrivePickerCommand {
    /// List the folder `folder` (`None` for the drive root) of `drive_id`, images only.
    Open {
        drive_id: String,
        folder: Option<String>,
    },
    /// Go to the parent of the open folder of `drive_id`.
    Up { drive_id: String },
    /// Open the file dialog and enqueue the chosen file into the open folder of `drive_id`. When the upload is done the
    /// app refreshes the listing.
    Upload { drive_id: String },
}

/// What the app learned about one `drive://` reference (answer to `ControllerEffect::ResolveDrive`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DriveFileState {
    /// The file exists. `public` is its public-link flag.
    Found {
        drive_id: String,
        file_id: String,
        name: String,
        public: bool,
    },
    /// The file is gone (purged, or never there).
    Missing,
}

/// A decoded thumbnail: `rgba` is `width * height * 4` bytes, row by row, RGBA.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DriveThumb {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// The picker's current listing, as the app reports it. `folders` and `files` are (id, name) pairs; `path` is the open
/// folder's breadcrumb text ("" at the root).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct DrivePickerListing {
    pub path: String,
    pub folders: Vec<(String, String)>,
    pub files: Vec<(String, String)>,
    pub loading: bool,
    pub error: String,
}

/// The drive file picker as the window shows it. `drives` are the labels; `drive_index` is the one listed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DrivePickerView {
    pub drives: Vec<String>,
    pub drive_index: usize,
    pub path: String,
    pub folders: Vec<String>,
    pub files: Vec<String>,
    pub loading: bool,
    pub error: String,
    pub can_up: bool,
}

/// The open picker: the block and field it fills, the drive it lists and what it last listed.
#[derive(Clone, Debug, PartialEq, Eq)]
struct DrivePicker {
    block_id: String,
    key: String,
    drive_index: usize,
    listing: DrivePickerListing,
}

/// What the app must do after an action. The effects are ordered as the controller produced them.
#[derive(Clone, Debug, PartialEq)]
pub enum ControllerEffect {
    /// Rows changed (text, structure, selection or presence): push `rows` again.
    RowsChanged,
    /// Move the focus: display row index, then the caret as byte offsets in that row's inline text.
    Focus {
        row: usize,
        anchor: usize,
        head: usize,
    },
    /// Menu, prompt or panel state changed: push them again.
    MenusChanged,
    /// The document changed: send `SyncSession::outgoing` to the room.
    SyncNeeded,
    /// Search for mentions matching `query`, then answer with `set_mention_results`.
    MentionSearch { query: String },
    /// The comment panel opened for `ids` (empty = the page). The app loads its threads with `set_comments`.
    CommentRequested { ids: Vec<String> },
    /// A comment was submitted, resolved or reopened. The app calls the API and then `set_comments`.
    Comment { request: CommentRequest },
    /// Resolve these `drive://` references through the drive, then answer with `set_drive_states`.
    ResolveDrive { uris: Vec<String> },
    /// Make the drive file public (a public link), then resolve it again with `ResolveDrive`.
    MakeDrivePublic { drive_id: String, file_id: String },
    /// The drive file picker needs the drive: see [`DrivePickerCommand`]. The app answers with `set_drive_listing`.
    DrivePicker(DrivePickerCommand),
    /// The locale switched. The app may load anything it keeps per locale.
    LocaleChanged { locale: String },
    /// The phone toolbar's Done: the app hides the keyboard.
    Done,
    /// A change was refused or failed (locked, not allowed, invalid range, bad JSON). The text is for the user.
    Error(String),
}

/// What a key did: `handled` means the editor took the key (the `TextInput` must not also act on it).
#[derive(Clone, Debug, PartialEq)]
pub struct KeyResult {
    pub handled: bool,
    pub effects: Vec<ControllerEffect>,
}

impl KeyResult {
    fn pass() -> Self {
        Self {
            handled: false,
            effects: Vec::new(),
        }
    }

    fn done(effects: Vec<ControllerEffect>) -> Self {
        Self {
            handled: true,
            effects,
        }
    }
}

/// One block type of the add-block dialog, built from the registry. `icon_key` is the icon's name in the library's
/// `Icons.icon-for` (see [`library_icon`]). `category` is the group the entry sits in. `web_only` blocks are drawn by a
/// web view, so the dialog offers them only when the site is set (see `set_web_base`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InsertChoice {
    pub block_type: String,
    pub label: String,
    pub icon_key: String,
    pub category: String,
    pub keywords: Vec<String>,
    pub web_only: bool,
}

/// One row of the add-block dialog: a category heading, or a block type to pick (`heading` false).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AddBlockRow {
    pub heading: bool,
    pub block_type: String,
    pub label: String,
    pub icon_key: String,
    pub category: String,
}

/// The block menu of the block whose grip was used: whether it can move up or down among its siblings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BlockMenuView {
    pub can_up: bool,
    pub can_down: bool,
}

/// The icon the library draws for a registry icon name. Some registry icons have no library image; they get the nearest
/// one the library has.
fn library_icon(name: &str) -> &str {
    match name {
        "pilcrow" | "heading" => "type",
        "list-ordered" | "dot" => "list",
        "panels-top-left" => "layout-dashboard",
        "panel-top" => "layout-panel-top",
        "layout-grid" => "grid-3x3",
        "folder-tree" => "folder",
        "clapperboard" => "film",
        "message-square-quote" => "message-square",
        "radar" => "chart-pie",
        "quote" => "message-circle",
        "code" => "file-code",
        "table" => "table-properties",
        other => other,
    }
}

/// A category's heading in the add-block dialog.
fn category_title(category: &str) -> String {
    let mut chars = category.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => "Other".to_string(),
    }
}

/// Every block type the add-block dialog knows, in its order (grouped by category, then registry order), with labels in
/// `locale` (falling back to English).
pub fn insert_catalogue(locale: &str) -> Vec<InsertChoice> {
    let mut items: Vec<(usize, usize, InsertChoice)> = registry::all_blocks()
        .iter()
        .enumerate()
        .map(|(at, def)| {
            let category = def.category.clone().unwrap_or_default();
            let rank = CATEGORY_ORDER
                .iter()
                .position(|c| *c == category)
                .unwrap_or(CATEGORY_ORDER.len());
            let icon_key = library_icon(
                def.icon
                    .as_deref()
                    .unwrap_or_default()
                    .trim_start_matches("i-lucide-"),
            )
            .to_string();
            let keywords: Vec<String> = KEYWORDS
                .iter()
                .find(|(t, _)| *t == def.block_type)
                .map(|(_, words)| words.iter().map(|w| w.to_string()).collect())
                .unwrap_or_default();
            let choice = InsertChoice {
                block_type: def.block_type.clone(),
                label: label_in(&def.label, locale),
                icon_key,
                category,
                keywords,
                web_only: def.web_only,
            };
            (rank, at, choice)
        })
        .collect();
    items.sort_by_key(|(rank, at, _)| (*rank, *at));
    items.into_iter().map(|(_, _, choice)| choice).collect()
}

/// A label in `locale`: the exact code, then its language, then English.
fn label_in(labels: &BTreeMap<String, String>, locale: &str) -> String {
    labels
        .get(locale)
        .or_else(|| labels.get(locale.split('-').next().unwrap_or(locale)))
        .or_else(|| labels.get("en"))
        .cloned()
        .unwrap_or_default()
}

/// One emoji the `:` picker offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmojiChoice {
    pub emoji: String,
    pub shortcode: String,
}

/// One mention target from the app's entry search.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MentionChoice {
    pub entry_id: String,
    pub collection: String,
    pub slug: String,
    pub title: String,
}

/// One locale in the locale switcher. `present` means the document has text in it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocaleChoice {
    pub code: String,
    pub label: String,
    pub present: bool,
    pub active: bool,
}

/// The link prompt as the markup shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkPromptView {
    pub url: String,
    pub new_tab: bool,
    pub has_link: bool,
}

/// One comment as the app stores it. `block_id` is empty for a page-level comment; `parent_id` is set on replies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommentView {
    pub id: String,
    pub block_id: String,
    pub parent_id: Option<String>,
    pub author: String,
    pub body: String,
    pub created_at: String,
    pub resolved: bool,
}

/// One row of the comment panel: a thread's comment, with `depth` 1 for a reply.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommentRow {
    pub id: String,
    pub block_id: String,
    pub depth: usize,
    pub author: String,
    pub body: String,
    pub created: String,
    pub resolved: bool,
}

/// The comment panel: the scope (a block id, empty for the page), the focused block, and the rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommentPanelView {
    pub scope: String,
    pub block: String,
    pub rows: Vec<CommentRow>,
}

/// One co-editor in the presence strip of the page header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresenceView {
    pub user_id: String,
    pub name: String,
    pub initial: String,
    pub colour: String,
}

/// The kind of an inspector field, from the registry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldKind {
    Text,
    TextArea,
    Select,
    Boolean,
    Number,
    Url,
    Json,
    Media,
    Tags,
    /// A list of rows, each an object with the item fields (`FieldSpec::item_fields`).
    List,
    /// One integer per axis of the list named by `FieldSpec::of`, inside a list row. Each is clamped to 0..=the prop
    /// named by `FieldSpec::max_prop`.
    Values,
}

impl FieldKind {
    /// The name the markup switches on.
    pub fn name(self) -> &'static str {
        match self {
            FieldKind::Text => "text",
            FieldKind::TextArea => "textarea",
            FieldKind::Select => "select",
            FieldKind::Boolean => "boolean",
            FieldKind::Number => "number",
            FieldKind::Url => "url",
            FieldKind::Json => "json",
            FieldKind::Media => "media",
            FieldKind::Tags => "tags",
            FieldKind::List => "list",
            FieldKind::Values => "values",
        }
    }
}

/// One inspector field of a block type, as the registry declares it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldSpec {
    pub key: String,
    pub label: String,
    pub kind: FieldKind,
    /// The choices of a select field.
    pub options: Vec<String>,
    /// `List`: the fields of one row, in registry order.
    pub item_fields: Vec<FieldSpec>,
    /// `List`: the row count bounds. `Number`: the value bounds.
    pub min: Option<i64>,
    pub max: Option<i64>,
    /// `Values`: the sibling list prop the entries line up with.
    pub of: Option<String>,
    /// `Values`: the prop that holds the upper bound of each entry.
    pub max_prop: Option<String>,
}

/// One inspector field as the markup shows it. Every value is text: booleans are "true" or "false", tags are
/// comma-separated, JSON is pretty-printed. A `List` field has no text value: its rows are in `list`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InspectorFieldView {
    pub key: String,
    pub label: String,
    pub kind: &'static str,
    pub value: String,
    pub options: Vec<String>,
    pub read_only: bool,
    /// The rows of a `List` field, `None` for every other kind.
    pub list: Option<InspectorList>,
}

/// A list field as the inspector shows it: its rows, and whether rows can be added and removed (the bounds).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InspectorList {
    pub rows: Vec<InspectorListRow>,
    pub can_add: bool,
    pub can_remove: bool,
}

/// One row of a list field: one cell per item field, and whether the row can move up or down.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InspectorListRow {
    pub cells: Vec<InspectorListCell>,
    pub can_up: bool,
    pub can_down: bool,
}

/// One item field of a list row. A text-like field carries `value`. A `Values` field carries one entry per axis:
/// `axis_labels` (the sibling list's labels, in order), `steps` (the entry for each axis) and `max`, the bound of
/// every entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InspectorListCell {
    pub key: String,
    pub label: String,
    pub kind: &'static str,
    pub value: String,
    pub axis_labels: Vec<String>,
    pub steps: Vec<i32>,
    pub max: i32,
}

/// A co-editor's caret, positioned in the row (see `layout::caret_rect`).
#[derive(Clone, Debug, PartialEq)]
pub struct RemoteCaretView {
    pub row: usize,
    pub x: f32,
    pub y: f32,
    pub height: f32,
    pub colour: String,
    pub name: String,
}

/// The caret of this editor, by block id.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Focus {
    id: String,
    anchor: usize,
    head: usize,
}

/// An open `@` or `:` menu: the block and inline field it was typed in, the byte offset of the trigger character,
/// the text typed after it, and the highlighted entry.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Trigger {
    id: String,
    field: String,
    at: usize,
    query: String,
    selected: usize,
}

/// The link prompt's target: the selected range of a block's inline field.
#[derive(Clone, Debug, PartialEq, Eq)]
struct LinkState {
    id: String,
    field: String,
    range: Range<usize>,
    anchor: usize,
    head: usize,
    has_link: bool,
    url: String,
}

/// Where a block picked in the add-block dialog goes: at the end of the page, or above or below the block with this id.
#[derive(Clone, Debug, PartialEq, Eq)]
enum AddTarget {
    End,
    Above(String),
    Below(String),
}

/// The add-block dialog while it is open: where the block goes, the search text, and the highlighted entry (an index
/// into the block types the query leaves, not into the rows, which also hold the headings).
#[derive(Clone, Debug, PartialEq, Eq)]
struct AddBlockState {
    target: AddTarget,
    query: String,
    selected: usize,
}

/// The actions of a block's menu. The menu runs them on the block it was opened from; the keys in [`BlockAction::from_key`]
/// run them on the focused block, or on the block selection when there is one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockAction {
    Select,
    Comment,
    MoveUp,
    MoveDown,
    AddAbove,
    AddBelow,
    DuplicateAbove,
    DuplicateBelow,
    Delete,
}

/// The editor's block actions as a keymap template, for an app that embeds the editor. `prefix` is the app's id prefix
/// with its dot (`space.editor.`). Each action's id is the prefix plus its local id (`space.editor.duplicate-below`), and
/// its scope is the prefix without the dot (`space.editor`). The default chords are the editor's own. The app adds the
/// result to its catalogue, and the controller looks the actions up under the same prefix (see [`EditorController::new`]).
pub fn editor_actions(prefix: &str) -> Vec<ActionDef> {
    let scope = scope_of(prefix);
    let action = |local: &str, label: &str, chords: &[&str]| {
        ActionDef::new(
            &format!("{prefix}{local}"),
            scope,
            "Editor",
            label,
            chords,
            chords,
        )
    };
    vec![
        action("select", "Select the block", &["Ctrl+Shift+A"]),
        action(
            "comment",
            "Comment on the block or the selected blocks",
            &["Ctrl+Alt+M"],
        ),
        action(
            "move-up",
            "Move the block or the selected blocks up",
            &["Ctrl+Shift+Up"],
        ),
        action(
            "move-down",
            "Move the block or the selected blocks down",
            &["Ctrl+Shift+Down"],
        ),
        action("add-above", "Add a block above the block", &["Ctrl+Alt+Up"]),
        action(
            "add-below",
            "Add a block below the block",
            &["Ctrl+Alt+Down"],
        ),
        action(
            "duplicate-below",
            "Duplicate the block below",
            &["Ctrl+Shift+D"],
        ),
        action(
            "duplicate-above",
            "Duplicate the block above",
            &["Ctrl+Alt+Shift+D"],
        ),
        action(
            "delete",
            "Delete the block or the selected blocks",
            &["Ctrl+Shift+Backspace"],
        ),
        action(
            "add-block-end",
            "Add a block at the end of the page",
            &["Ctrl+Shift+Enter"],
        ),
    ]
}

/// The keymap scope of an editor prefix: the prefix without its trailing dot.
fn scope_of(prefix: &str) -> &str {
    prefix.trim_end_matches('.')
}

/// The local id of the editor action that opens the add-block dialog at the end of the page.
const ADD_BLOCK_END: &str = "add-block-end";

impl BlockAction {
    /// The block menu's id for an action (the ids of `block-menu-items` in `block-editor.slint`).
    fn from_menu(id: &str) -> Option<Self> {
        Some(match id {
            "select" => Self::Select,
            "comment" => Self::Comment,
            "move-up" => Self::MoveUp,
            "move-down" => Self::MoveDown,
            "add-above" => Self::AddAbove,
            "add-below" => Self::AddBelow,
            "duplicate-above" => Self::DuplicateAbove,
            "duplicate-below" => Self::DuplicateBelow,
            "delete" => Self::Delete,
            _ => return None,
        })
    }

    /// The local id of an action (`duplicate-below`). The app's keymap id is the editor prefix plus this.
    pub fn local_id(self) -> &'static str {
        match self {
            Self::Select => "select",
            Self::Comment => "comment",
            Self::MoveUp => "move-up",
            Self::MoveDown => "move-down",
            Self::AddAbove => "add-above",
            Self::AddBelow => "add-below",
            Self::DuplicateAbove => "duplicate-above",
            Self::DuplicateBelow => "duplicate-below",
            Self::Delete => "delete",
        }
    }

    /// The action a key press runs, as the app's keymap binds it in the editor's scope (`prefix` is the editor prefix the app
    /// used for its actions). The primary modifier is Cmd on macOS and Ctrl elsewhere. By default Ctrl+Shift+A selects,
    /// Ctrl+Alt+M comments, Ctrl+Shift+Up and Down move, Ctrl+Alt+Up and Down add a block above or below, Ctrl+Shift+D
    /// duplicates below, Ctrl+Alt+Shift+D duplicates above, and Ctrl+Shift+Backspace deletes.
    fn from_key(input: &KeyInput, keymap: &Keymap, prefix: &str) -> Option<Self> {
        let id = keymap.lookup(&[scope_of(prefix)], &chord_of(input, keymap.platform()))?;
        Self::from_menu(id.strip_prefix(prefix)?)
    }
}

/// The keymap chord of a key press: the key's name and its modifiers, with the platform's primary modifier as Ctrl.
fn chord_of(input: &KeyInput, platform: Platform) -> Chord {
    let name = match &input.key {
        Key::Enter => "Enter".to_string(),
        Key::Backspace => "Backspace".to_string(),
        Key::Delete => "Delete".to_string(),
        Key::Tab => "Tab".to_string(),
        Key::Escape => "Escape".to_string(),
        Key::Up => "Up".to_string(),
        Key::Down => "Down".to_string(),
        Key::Left => "Left".to_string(),
        Key::Right => "Right".to_string(),
        Key::Home => "Home".to_string(),
        Key::End => "End".to_string(),
        Key::Char(c) => c.to_string(),
        // Function keys and IME text are not editor keys; an empty name matches nothing.
        Key::Other => String::new(),
    };
    let mods = input.mods;
    Chord::from_press(&name, mods.primary(platform), mods.alt, mods.shift)
}

/// The markdown shortcuts that turn a paragraph into another block once its text is exactly the marker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shortcut {
    Section,
    UnorderedList,
    OrderedList,
    Quote,
    Code,
    Divider,
}

/// Parses a markdown shortcut. `text` is the whole text of a paragraph just after the marker was typed.
fn shortcut(text: &str) -> Option<Shortcut> {
    match text {
        "---" => return Some(Shortcut::Divider),
        "```" => return Some(Shortcut::Code),
        "- " | "* " => return Some(Shortcut::UnorderedList),
        "> " => return Some(Shortcut::Quote),
        _ => {}
    }
    let hashes = text.chars().take_while(|c| *c == '#').count();
    if (1..=5).contains(&hashes) && &text[hashes..] == " " {
        return Some(Shortcut::Section);
    }
    let digits = text.chars().take_while(|c| c.is_ascii_digit()).count();
    if digits > 0 && &text[digits..] == ". " {
        return Some(Shortcut::OrderedList);
    }
    None
}

/// The common prefix and suffix of two strings: `(prefix, old_end, new_end)` in bytes, the one region that changed.
fn changed_region(old: &str, new: &str) -> (usize, usize, usize) {
    let prefix: usize = old
        .chars()
        .zip(new.chars())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum();
    let suffix: usize = old[prefix..]
        .chars()
        .rev()
        .zip(new[prefix..].chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(c, _)| c.len_utf8())
        .sum();
    (prefix, old.len() - suffix, new.len() - suffix)
}

/// `text` with `range` removed. A range that does not sit on character boundaries leaves the text as it was.
fn without(text: &str, range: Range<usize>) -> String {
    match (text.get(..range.start), text.get(range.end..)) {
        (Some(head), Some(tail)) => format!("{head}{tail}"),
        _ => text.to_string(),
    }
}

/// `at` moved back to a character boundary inside `text`.
fn clamp(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

fn error(err: impl Display) -> Vec<ControllerEffect> {
    vec![ControllerEffect::Error(err.to_string())]
}

/// The inspector fields of every registry block type, by block type: what [`EditorController::set_field_specs`] takes.
/// The registry's field types map to the kinds the markup shows (`media` is an image's drive reference). Rich text is
/// edited inline, so it is left out. Fields keep the registry's key order.
pub fn registry_field_specs() -> HashMap<String, Vec<FieldSpec>> {
    registry::all_blocks()
        .iter()
        .map(|block| {
            let specs: Vec<FieldSpec> = block
                .fields
                .iter()
                // A `values` field only exists inside a list row.
                .filter(|(_, def)| def.field_type != "values")
                .filter_map(|(key, def)| field_spec(key, def))
                .collect();
            (block.block_type.clone(), specs)
        })
        .collect()
}

/// One registry field as an inspector field, `None` for rich text (edited inline) and for types the inspector does not
/// show. Item fields of a list are converted the same way.
fn field_spec(key: &str, def: &registry::FieldDef) -> Option<FieldSpec> {
    let kind = match def.field_type.as_str() {
        "text" => FieldKind::Text,
        "textarea" => FieldKind::TextArea,
        "select" => FieldKind::Select,
        "boolean" => FieldKind::Boolean,
        "number" => FieldKind::Number,
        "url" => FieldKind::Url,
        "json" => FieldKind::Json,
        "media" => FieldKind::Media,
        "tags" => FieldKind::Tags,
        "list" => FieldKind::List,
        "values" => FieldKind::Values,
        _ => return None,
    };
    let options: Vec<String> = def
        .options
        .as_ref()
        .map(|options| options.iter().map(|o| o.value.clone()).collect())
        .unwrap_or_default();
    Some(FieldSpec {
        key: key.to_string(),
        label: def
            .label
            .get("en")
            .cloned()
            .unwrap_or_else(|| key.to_string()),
        kind,
        options,
        item_fields: def
            .item_fields
            .iter()
            .filter_map(|(key, def)| field_spec(key, def))
            .collect(),
        min: def.min.as_ref().and_then(Value::as_i64),
        max: def.max.as_ref().and_then(Value::as_i64),
        of: def.of.clone(),
        max_prop: def.max.as_ref().and_then(Value::as_str).map(str::to_string),
    })
}

/// A `drive://<drive id>/<file id>` reference as (drive id, file id). The drive id is `kind:subject` and holds no slash.
/// `None` for anything else.
pub fn parse_drive_uri(uri: &str) -> Option<(String, String)> {
    let rest = uri.strip_prefix("drive://")?;
    let (drive, file) = rest.split_once('/')?;
    if drive.is_empty() || file.is_empty() || file.contains('/') {
        return None;
    }
    Some((drive.to_string(), file.to_string()))
}

/// The `drive://` reference of a drive file.
pub fn drive_uri(drive_id: &str, file_id: &str) -> String {
    format!("drive://{drive_id}/{file_id}")
}

/// The `drive://` reference an image block's `src` holds, if it holds one.
fn drive_src(block: &BlockRow) -> Option<String> {
    let src = block.props.get("src")?.as_str()?;
    src.starts_with("drive://").then(|| src.to_string())
}

/// The lists the markdown shortcuts and the list rules know by name.
const LIST_TYPES: [&str; 2] = [UNORDERED_LIST, ORDERED_LIST];

/// What Up, Down, Escape and Enter do in an open menu.
enum MenuStep {
    Move(usize),
    Choose(usize),
    Close,
    Pass,
}

fn menu_step(key: &Key, selected: usize, count: usize) -> MenuStep {
    match key {
        Key::Up => MenuStep::Move(selected.saturating_sub(1)),
        Key::Down => MenuStep::Move((selected + 1).min(count.saturating_sub(1))),
        Key::Escape => MenuStep::Close,
        Key::Enter if count > 0 => MenuStep::Choose(selected.min(count - 1)),
        _ => MenuStep::Pass,
    }
}

/// Owns the document and the editor state. Construct one per open page; the app keeps it in an `Rc<RefCell<_>>`.
pub struct EditorController {
    doc: EditorDoc,
    locale: String,
    /// The app's keymap. The editor's actions in it are the ones [`editor_actions`] made under `prefix`.
    keymap: Keymap,
    /// The id prefix of the app's editor actions (`space.editor.`). Its scope is the prefix without the dot.
    prefix: String,
    rows: Vec<BlockRow>,
    focus: Option<Focus>,
    /// Block mode: the selected block ids. Empty in text mode.
    selection: Vec<String>,
    /// The add-block dialog, while it is open.
    add_block: Option<AddBlockState>,
    mention: Option<Trigger>,
    mention_results: Vec<MentionChoice>,
    emoji: Option<Trigger>,
    /// The block whose grip opened the block menu, and whether the menu is shown. The target outlives a dismissal:
    /// the menu's own popup reports its close before it reports the entry chosen, so a choice still finds its block.
    block_menu: Option<String>,
    block_menu_shown: bool,
    link: Option<LinkState>,
    comments: Vec<CommentView>,
    /// The comment panel's scope: `None` when the panel is closed, `Some("")` for the page, else a block id.
    comment_scope: Option<String>,
    fields: HashMap<String, Vec<FieldSpec>>,
    remote: Vec<RemoteCursor>,
    layout_width: f32,
    web_base: Option<String>,
    /// What the app learned about each resolved drive reference, by its URI.
    drive_states: HashMap<String, DriveFileState>,
    /// Decoded thumbnails of drive images, by URI.
    drive_thumbs: HashMap<String, DriveThumb>,
    /// The drives the picker offers, as (drive id, label). The org drive unless the app sets more.
    drive_choices: Vec<(String, String)>,
    picker: Option<DrivePicker>,
    /// What each live value shows, by its record and field.
    live_values: HashMap<(String, String), String>,
}

impl EditorController {
    /// A controller over `doc`, showing `locale`. The editor's keys are looked up in `keymap` (the app's keymap, with the
    /// user's overrides) under `prefix`, the id prefix the app gave [`editor_actions`], so a rebinding in one app never
    /// reaches another. The add-block dialog is built from the registry (see [`insert_catalogue`]); `insert_block` refuses
    /// a block the registry does not allow, and the refusal shows as an [`ControllerEffect::Error`].
    pub fn new(doc: EditorDoc, locale: &str, keymap: Keymap, prefix: &str) -> Self {
        let rows = doc.rows(locale);
        Self {
            doc,
            locale: locale.to_string(),
            keymap,
            prefix: prefix.to_string(),
            rows,
            focus: None,
            selection: Vec::new(),
            add_block: None,
            mention: None,
            mention_results: Vec::new(),
            emoji: None,
            block_menu: None,
            block_menu_shown: false,
            link: None,
            comments: Vec::new(),
            comment_scope: None,
            fields: HashMap::new(),
            remote: Vec::new(),
            layout_width: 640.0,
            web_base: None,
            drive_states: HashMap::new(),
            drive_thumbs: HashMap::new(),
            drive_choices: vec![("org:org".to_string(), "Organization".to_string())],
            picker: None,
            live_values: HashMap::new(),
        }
    }

    /// What the live values in the text show, by record and field. One that isn't among them is shown as missing.
    pub fn set_live_values(
        &mut self,
        values: HashMap<(String, String), String>,
    ) -> Vec<ControllerEffect> {
        self.live_values = values;
        vec![ControllerEffect::RowsChanged]
    }

    fn show_live_values(&self, text: &mut TextValue) {
        for mention in text.spans.iter_mut().filter_map(|s| s.mention.as_mut()) {
            if mention.collection == VALUES {
                let at = (mention.entry_id.clone(), mention.slug.clone());
                let shown = self.live_values.get(&at).cloned();
                mention.title = Some(shown.unwrap_or_else(|| "missing value".into()));
            }
        }
    }

    // ----- Reading -----

    pub fn doc(&self) -> &EditorDoc {
        &self.doc
    }

    /// The document, for edits the controller does not offer (page meta, properties). Call [`Self::refresh`] after.
    pub fn doc_mut(&mut self) -> &mut EditorDoc {
        &mut self.doc
    }

    /// Replaces the keymap the editor reads its keys and labels from. The bridge passes the running keymap before each
    /// use, so a rebinding applies to the open editor at once.
    pub fn set_keymap(&mut self, keymap: Keymap) {
        self.keymap = keymap;
    }

    /// The keys of a block action as the block menu shows them, from the keymap (`Ctrl+Shift+D`, or `Cmd+Shift+D` on macOS).
    pub fn block_action_shortcut(&self, action: BlockAction) -> String {
        self.keymap
            .text(&format!("{}{}", self.prefix, action.local_id()))
    }

    pub fn locale(&self) -> &str {
        &self.locale
    }

    pub fn rows(&self) -> &[BlockRow] {
        &self.rows
    }

    /// The rows as the markup shows them. A row whose text is empty in this locale shows the `en` text, greyed and
    /// read-only (`RowView::fallback`); typing in it creates the locale's text.
    pub fn row_views(&self) -> Vec<RowView> {
        self.rows
            .iter()
            .map(|block| {
                let (mut text, fallback) = match &block.inline_field {
                    Some(field) => {
                        let here = self.doc.text(&block.id, field, &self.locale);
                        if self.is_fallback(&block.id, field) {
                            (self.doc.text(&block.id, field, "en"), true)
                        } else {
                            (here, false)
                        }
                    }
                    None => (
                        TextValue {
                            plain: String::new(),
                            spans: Vec::new(),
                        },
                        false,
                    ),
                };
                let presence = self
                    .remote
                    .iter()
                    .find(|c| c.cursor.as_ref().is_some_and(|cur| cur.block == block.id && cur.locale == self.locale))
                    .map(|c| (c.color.clone(), c.name.clone()));
                let web_url = match (&self.web_base, block.web_only) {
                    (Some(base), true) => embed_url(
                        base,
                        &json!({"id": block.id, "type": block.block_type, "props": Value::Object(block.props.clone())}),
                    ),
                    _ => String::new(),
                };
                self.show_live_values(&mut text);
                let mut view = row_view(block, &text, self.selection.contains(&block.id), presence, web_url);
                view.fallback = fallback;
                view.comment_count = self.open_comment_count(&block.id);
                view.marker = self.list_marker(block);
                view.accent = self.accent_of(block);
                view.indent = self.indent_of(block);
                view.drive = self.drive_row(block);
                view
            })
            .collect()
    }

    /// The drive file an image block points at, as its row shows it. `None` when the block has no `drive://` source.
    fn drive_row(&self, block: &BlockRow) -> Option<DriveRowView> {
        let uri = drive_src(block)?;
        let (badge, name) = match self.drive_states.get(&uri) {
            None => (DriveBadge::Checking, String::new()),
            Some(DriveFileState::Missing) => (DriveBadge::Missing, String::new()),
            Some(DriveFileState::Found { name, public, .. }) => {
                let badge = if *public {
                    DriveBadge::Ready
                } else {
                    DriveBadge::NeedsPublicLink
                };
                (badge, name.clone())
            }
        };
        let has_thumb = self.drive_thumbs.contains_key(&uri);
        Some(DriveRowView {
            uri,
            name,
            badge,
            has_thumb,
        })
    }

    /// The thumbnail loaded for a drive URI, if any. The macro converts it to a Slint image.
    pub fn drive_thumb(&self, uri: &str) -> Option<&DriveThumb> {
        self.drive_thumbs.get(uri)
    }

    /// The `drive://` sources of the document whose state the app has not learned yet, one effect for all of them.
    /// Empty when there are none.
    fn unresolved_drive_effect(&self) -> Vec<ControllerEffect> {
        let mut uris: Vec<String> = Vec::new();
        for block in &self.rows {
            if let Some(uri) = drive_src(block)
                && !self.drive_states.contains_key(&uri)
                && !uris.contains(&uri)
            {
                uris.push(uri);
            }
        }
        if uris.is_empty() {
            Vec::new()
        } else {
            vec![ControllerEffect::ResolveDrive { uris }]
        }
    }

    /// Asks the app to resolve every `drive://` image in the document that is not resolved yet. The app calls this when
    /// it opens a page; edits do it themselves.
    pub fn resolve_drive_references(&mut self) -> Vec<ControllerEffect> {
        self.unresolved_drive_effect()
    }

    /// The app's answer to `ResolveDrive`: one state per URI. A URI it omits stays unresolved (and is asked again on the
    /// next change). Rows are redrawn.
    pub fn set_drive_states(
        &mut self,
        states: Vec<(String, DriveFileState)>,
    ) -> Vec<ControllerEffect> {
        for (uri, state) in states {
            self.drive_states.insert(uri, state);
        }
        vec![ControllerEffect::RowsChanged]
    }

    /// The app's decoded thumbnail for a drive URI. A thumbnail whose size does not match its pixels is refused.
    pub fn set_drive_thumb(&mut self, uri: &str, thumb: DriveThumb) -> Vec<ControllerEffect> {
        let expected = thumb.width as usize * thumb.height as usize * 4;
        if thumb.width == 0 || thumb.height == 0 || thumb.rgba.len() != expected {
            return error(format!("The thumbnail of {uri} is not a picture."));
        }
        self.drive_thumbs.insert(uri.to_string(), thumb);
        vec![ControllerEffect::RowsChanged]
    }

    /// The drives the picker offers, as (drive id, label). The app sets them: the organisation's drive, and the project's
    /// drive for project-scoped content. Starts with the organisation's drive.
    pub fn set_drive_choices(&mut self, choices: Vec<(String, String)>) {
        if !choices.is_empty() {
            self.drive_choices = choices;
        }
    }

    /// The row's public-link request: the drive file of its image, made public. Refused when the file is not known to
    /// be there and private.
    pub fn make_drive_public(&mut self, row: usize) -> Vec<ControllerEffect> {
        let Some(block) = self.rows.get(row) else {
            return error("No such block");
        };
        let Some(uri) = drive_src(block) else {
            return error("This block has no drive file");
        };
        match self.drive_states.get(&uri) {
            Some(DriveFileState::Found {
                drive_id,
                file_id,
                public: false,
                ..
            }) => vec![ControllerEffect::MakeDrivePublic {
                drive_id: drive_id.clone(),
                file_id: file_id.clone(),
            }],
            Some(DriveFileState::Found { .. }) => error("That file is already public"),
            Some(DriveFileState::Missing) => error("That file is missing"),
            None => error("That file is still being checked"),
        }
    }

    /// Opens the drive file picker for the image field `key` of the block at display row `row`. It lists the first
    /// drive, images only. The app answers with [`EditorController::set_drive_listing`].
    pub fn open_drive_picker(&mut self, row: usize, key: &str) -> Vec<ControllerEffect> {
        let Some(block) = self.rows.get(row) else {
            return error("No such block");
        };
        let is_media = self.fields.get(&block.block_type).is_some_and(|specs| {
            specs
                .iter()
                .any(|s| s.key == key && s.kind == FieldKind::Media)
        });
        if !is_media {
            return error(format!("No drive field '{key}' on this block"));
        }
        let Some((drive_id, _)) = self.drive_choices.first().cloned() else {
            return error("No drive is set up for this page");
        };
        self.picker = Some(DrivePicker {
            block_id: block.id.clone(),
            key: key.to_string(),
            drive_index: 0,
            listing: DrivePickerListing {
                loading: true,
                ..DrivePickerListing::default()
            },
        });
        vec![
            ControllerEffect::DrivePicker(DrivePickerCommand::Open {
                drive_id,
                folder: None,
            }),
            ControllerEffect::MenusChanged,
        ]
    }

    /// The picker as the window shows it, or `None` when it is closed.
    pub fn drive_picker_view(&self) -> Option<DrivePickerView> {
        let picker = self.picker.as_ref()?;
        Some(DrivePickerView {
            drives: self
                .drive_choices
                .iter()
                .map(|(_, label)| label.clone())
                .collect(),
            drive_index: picker.drive_index,
            path: picker.listing.path.clone(),
            folders: picker
                .listing
                .folders
                .iter()
                .map(|(_, name)| name.clone())
                .collect(),
            files: picker
                .listing
                .files
                .iter()
                .map(|(_, name)| name.clone())
                .collect(),
            loading: picker.listing.loading,
            error: picker.listing.error.clone(),
            can_up: !picker.listing.path.is_empty(),
        })
    }

    /// The app's answer to a picker command: the listing of `drive_id`. Ignored when the picker is closed or lists
    /// another drive (a late answer).
    pub fn set_drive_listing(
        &mut self,
        drive_id: &str,
        listing: DrivePickerListing,
    ) -> Vec<ControllerEffect> {
        let Some(picker) = self.picker.as_mut() else {
            return Vec::new();
        };
        if self
            .drive_choices
            .get(picker.drive_index)
            .map(|(id, _)| id.as_str())
            != Some(drive_id)
        {
            return Vec::new();
        }
        picker.listing = listing;
        vec![ControllerEffect::MenusChanged]
    }

    /// A folder of the picker's listing was chosen (its index in the folders shown).
    pub fn drive_picker_folder(&mut self, index: usize) -> Vec<ControllerEffect> {
        let drive_id = self.current_drive_id();
        let Some(picker) = self.picker.as_mut() else {
            return Vec::new();
        };
        let Some((folder_id, _)) = picker.listing.folders.get(index).cloned() else {
            return Vec::new();
        };
        picker.listing.loading = true;
        picker.listing.error.clear();
        vec![
            ControllerEffect::DrivePicker(DrivePickerCommand::Open {
                drive_id,
                folder: Some(folder_id),
            }),
            ControllerEffect::MenusChanged,
        ]
    }

    /// The picker's Up button: the parent of the open folder.
    pub fn drive_picker_up(&mut self) -> Vec<ControllerEffect> {
        let drive_id = self.current_drive_id();
        let Some(picker) = self.picker.as_mut() else {
            return Vec::new();
        };
        if picker.listing.path.is_empty() {
            return Vec::new();
        }
        picker.listing.loading = true;
        vec![
            ControllerEffect::DrivePicker(DrivePickerCommand::Up { drive_id }),
            ControllerEffect::MenusChanged,
        ]
    }

    /// The picker's drive switch (an index into the drives shown). Lists that drive from its root.
    pub fn drive_picker_drive(&mut self, index: usize) -> Vec<ControllerEffect> {
        if index >= self.drive_choices.len() {
            return Vec::new();
        }
        let drive_id = self.drive_choices[index].0.clone();
        let Some(picker) = self.picker.as_mut() else {
            return Vec::new();
        };
        picker.drive_index = index;
        picker.listing = DrivePickerListing {
            loading: true,
            ..DrivePickerListing::default()
        };
        vec![
            ControllerEffect::DrivePicker(DrivePickerCommand::Open {
                drive_id,
                folder: None,
            }),
            ControllerEffect::MenusChanged,
        ]
    }

    /// The picker's Upload button.
    pub fn drive_picker_upload(&mut self) -> Vec<ControllerEffect> {
        if self.picker.is_none() {
            return Vec::new();
        }
        vec![ControllerEffect::DrivePicker(DrivePickerCommand::Upload {
            drive_id: self.current_drive_id(),
        })]
    }

    /// A file of the picker's listing was chosen (its index in the files shown). The field gets the file's `drive://`
    /// reference, the picker closes, and the reference is resolved.
    pub fn drive_picker_file(&mut self, index: usize) -> Vec<ControllerEffect> {
        let drive_id = self.current_drive_id();
        let Some(picker) = self.picker.take() else {
            return Vec::new();
        };
        let Some((file_id, _)) = picker.listing.files.get(index).cloned() else {
            self.picker = Some(picker);
            return Vec::new();
        };
        let uri = drive_uri(&drive_id, &file_id);
        match self
            .doc
            .set_prop(&picker.block_id, &picker.key, Value::String(uri))
        {
            Ok(()) => {
                let mut eff = self.after_change();
                eff.push(ControllerEffect::MenusChanged);
                self.refocus(eff)
            }
            Err(err) => error(err),
        }
    }

    /// Closes the drive file picker.
    pub fn drive_picker_close(&mut self) -> Vec<ControllerEffect> {
        if self.picker.take().is_none() {
            return Vec::new();
        }
        vec![ControllerEffect::MenusChanged]
    }

    /// The drive id the picker lists now.
    fn current_drive_id(&self) -> String {
        let index = self.picker.as_ref().map_or(0, |p| p.drive_index);
        self.drive_choices
            .get(index)
            .or_else(|| self.drive_choices.first())
            .map(|(id, _)| id.clone())
            .unwrap_or_default()
    }

    /// The marker of a list item: a bullet in a bulleted list, its number in a numbered list. Empty for other blocks.
    fn list_marker(&self, block: &BlockRow) -> String {
        if block.block_type != LIST_ITEM {
            return String::new();
        }
        let parent = block
            .parent
            .as_deref()
            .and_then(|id| self.rows.iter().find(|r| r.id == id));
        match parent.map(|p| p.block_type.as_str()) {
            Some(ORDERED_LIST) => format!("{}.", block.index + 1),
            _ => "\u{2022}".to_string(),
        }
    }

    /// The box a row is drawn in: the nearest callout (itself or an ancestor) as "callout-<variant>", a quote as
    /// "quote". Empty when the row is in neither.
    fn indent_of(&self, block: &BlockRow) -> usize {
        let mut indent = 0;
        let mut parent = block.parent.as_deref();
        while let Some(id) = parent {
            let Some(row) = self.rows.iter().find(|r| r.id == id) else {
                break;
            };
            if row.block_type != "SectionBlock" && row.block_type != "CalloutBlock" {
                indent += 1;
            }
            parent = row.parent.as_deref();
        }
        indent
    }

    fn accent_of(&self, block: &BlockRow) -> String {
        if block.block_type == QUOTE {
            return "quote".to_string();
        }
        let mut current = Some(block);
        while let Some(row) = current {
            if row.block_type == "CalloutBlock" {
                let variant = row
                    .props
                    .get("variant")
                    .and_then(|v| v.as_str())
                    .unwrap_or("info");
                return format!("callout-{variant}");
            }
            current = row
                .parent
                .as_deref()
                .and_then(|id| self.rows.iter().find(|r| r.id == id));
        }
        String::new()
    }

    /// The remote carets in this locale, positioned with parley at the current text and width.
    pub fn caret_views(&self) -> Vec<RemoteCaretView> {
        let mut out = Vec::new();
        for cursor in &self.remote {
            let Some(cur) = &cursor.cursor else { continue };
            if cur.locale != self.locale {
                continue;
            }
            let Some(row) = self.index_of(&cur.block) else {
                continue;
            };
            let block = &self.rows[row];
            if block.inline_field.as_deref() != Some(cur.field.as_str()) {
                continue;
            }
            let text = self.doc.text(&block.id, &cur.field, &self.locale).plain;
            let (x, y, height) = caret_rect(
                &text,
                font_size(&block.block_type, block.heading_level),
                self.layout_width,
                cur.head,
            );
            out.push(RemoteCaretView {
                row,
                x,
                y,
                height,
                colour: cursor.color.clone(),
                name: cursor.name.clone(),
            });
        }
        out
    }

    /// The co-editors, one per user, for the presence strip.
    pub fn presence_views(&self) -> Vec<PresenceView> {
        let mut out: Vec<PresenceView> = Vec::new();
        for cursor in &self.remote {
            if out.iter().any(|p| p.user_id == cursor.user_id) {
                continue;
            }
            out.push(PresenceView {
                user_id: cursor.user_id.clone(),
                name: cursor.name.clone(),
                initial: cursor
                    .name
                    .chars()
                    .next()
                    .map_or_else(|| "?".to_string(), |c| c.to_uppercase().to_string()),
                colour: cursor.color.clone(),
            });
        }
        out
    }

    /// The focused row, anchor and head, when the focus is on a row of this page.
    pub fn focus(&self) -> Option<(usize, usize, usize)> {
        let focus = self.focus.as_ref()?;
        Some((self.index_of(&focus.id)?, focus.anchor, focus.head))
    }

    /// The block ids in block mode, in display order.
    pub fn selection(&self) -> Vec<String> {
        self.selection_in_order()
    }

    /// Whether the add-block dialog is open.
    pub fn add_block_open(&self) -> bool {
        self.add_block.is_some()
    }

    /// The add-block dialog's rows: a heading per category, then its block types, for the query. The registry decides
    /// what the target's parent may hold (`registry::allowed_child`), so a list item's dialog offers list blocks and
    /// nothing else. Web-only blocks are left out while there is no web base to draw them.
    pub fn add_block_rows(&self) -> Vec<AddBlockRow> {
        let mut rows = Vec::new();
        let mut category: Option<String> = None;
        for choice in self.add_block_choices() {
            if category.as_deref() != Some(choice.category.as_str()) {
                rows.push(AddBlockRow {
                    heading: true,
                    block_type: String::new(),
                    label: category_title(&choice.category),
                    icon_key: String::new(),
                    category: choice.category.clone(),
                });
                category = Some(choice.category.clone());
            }
            rows.push(AddBlockRow {
                heading: false,
                block_type: choice.block_type,
                label: choice.label,
                icon_key: choice.icon_key,
                category: choice.category,
            });
        }
        rows
    }

    /// The row the dialog highlights (a block type, never a heading), when there is one.
    pub fn add_block_highlight(&self) -> Option<usize> {
        let state = self.add_block.as_ref()?;
        self.add_block_rows()
            .iter()
            .enumerate()
            .filter(|(_, row)| !row.heading)
            .nth(state.selected)
            .map(|(at, _)| at)
    }

    /// The block types the dialog offers for its query and target, in order (no headings).
    fn add_block_choices(&self) -> Vec<InsertChoice> {
        let Some(state) = &self.add_block else {
            return Vec::new();
        };
        // The nesting rule is about the parent's type: the page root for the end of the page, else the target's parent.
        let parent_id = match &state.target {
            AddTarget::End => None,
            AddTarget::Above(id) | AddTarget::Below(id) => match self.block_by_id(id) {
                Some(block) => block.parent,
                None => return Vec::new(),
            },
        };
        let parent_type = parent_id.and_then(|id| {
            self.rows
                .iter()
                .find(|r| r.id == id)
                .map(|r| r.block_type.clone())
        });
        let web = self.web_base.is_some();
        let query = state.query.to_lowercase();
        insert_catalogue(&self.locale)
            .into_iter()
            .filter(|c| registry::allowed_child(parent_type.as_deref(), &c.block_type))
            .filter(|c| web || !c.web_only)
            .filter(|c| {
                query.is_empty()
                    || c.label.to_lowercase().contains(&query)
                    || c.block_type.to_lowercase().contains(&query)
                    || c.keywords.iter().any(|k| k.contains(&query))
            })
            .collect()
    }

    pub fn mention_menu_open(&self) -> bool {
        self.mention.is_some()
    }

    pub fn mention_menu_items(&self) -> &[MentionChoice] {
        &self.mention_results
    }

    pub fn mention_menu_selected(&self) -> usize {
        self.mention.as_ref().map_or(0, |t| t.selected)
    }

    pub fn emoji_menu_open(&self) -> bool {
        self.emoji.is_some()
    }

    /// The emoji the `:` picker offers for the text typed after the colon.
    pub fn emoji_menu_items(&self) -> Vec<EmojiChoice> {
        let Some(trigger) = &self.emoji else {
            return Vec::new();
        };
        emoji::search(&trigger.query)
            .into_iter()
            .map(|(shortcode, emoji)| EmojiChoice {
                emoji: emoji.to_string(),
                shortcode: shortcode.to_string(),
            })
            .collect()
    }

    pub fn emoji_menu_selected(&self) -> usize {
        self.emoji.as_ref().map_or(0, |t| t.selected)
    }

    /// The block menu, while it is open: whether its block can move up or down among its siblings.
    pub fn block_menu(&self) -> Option<BlockMenuView> {
        if !self.block_menu_shown {
            return None;
        }
        let id = self.block_menu.as_ref()?;
        let parent = self.parent_of(id);
        let siblings: Vec<&BlockRow> = self.rows.iter().filter(|r| r.parent == parent).collect();
        let at = siblings.iter().position(|r| r.id == *id)?;
        Some(BlockMenuView {
            can_up: at > 0,
            can_down: at + 1 < siblings.len(),
        })
    }

    /// The link prompt, when it is open.
    pub fn link_prompt(&self) -> Option<LinkPromptView> {
        let link = self.link.as_ref()?;
        Some(LinkPromptView {
            url: link.url.clone(),
            // UNSURE: the open-in-new-tab flag is not stored: rimelight_content link spans carry only a URL.
            new_tab: false,
            has_link: link.has_link,
        })
    }

    /// The locales for the switcher: every locale the document has text in (English first), then the offered ones
    /// it does not have yet.
    pub fn locale_choices(&self) -> Vec<LocaleChoice> {
        let present = self.doc.locales();
        let mut codes = present.clone();
        for (code, _) in OFFERED_LOCALES {
            if !codes.iter().any(|c| c == code) {
                codes.push(code.to_string());
            }
        }
        codes
            .into_iter()
            .map(|code| LocaleChoice {
                label: locale_label(&code),
                present: present.contains(&code),
                active: code == self.locale,
                code,
            })
            .collect()
    }

    /// The comment panel, when it is open.
    pub fn comment_panel(&self) -> Option<CommentPanelView> {
        let scope = self.comment_scope.clone()?;
        let in_scope: Vec<&CommentView> = self
            .comments
            .iter()
            .filter(|c| c.block_id == scope)
            .collect();
        let mut rows = Vec::new();
        for top in in_scope.iter().filter(|c| c.parent_id.is_none()) {
            rows.push(comment_row(top, 0));
            for reply in in_scope
                .iter()
                .filter(|r| r.parent_id.as_deref() == Some(top.id.as_str()))
            {
                rows.push(comment_row(reply, 1));
            }
        }
        // Replies whose parent is not in this scope are kept, as replies, at the end.
        for reply in in_scope.iter().filter(|r| {
            r.parent_id
                .as_deref()
                .is_some_and(|p| !in_scope.iter().any(|t| t.id == p))
        }) {
            rows.push(comment_row(reply, 1));
        }
        Some(CommentPanelView {
            scope,
            block: self.focus_block().map(|b| b.id).unwrap_or_default(),
            rows,
        })
    }

    /// The inspector fields of the focused block (or the first selected block): its registry fields, then visibility
    /// and roles. Locked keys are read-only.
    pub fn inspector_fields(&self) -> Vec<InspectorFieldView> {
        let Some(block) = self.focus_block() else {
            return Vec::new();
        };
        let mut out = vec![
            InspectorFieldView {
                key: "visibility".into(),
                label: "Visibility".into(),
                kind: "select",
                value: block
                    .access
                    .visibility
                    .clone()
                    .unwrap_or_else(|| "everyone".into()),
                options: vec!["everyone".into(), "internal".into()],
                read_only: block.templated,
                list: None,
            },
            InspectorFieldView {
                key: "allowedRoles".into(),
                label: "Allowed roles".into(),
                kind: "tags",
                value: block.access.allowed_roles.join(", "),
                options: Vec::new(),
                read_only: block.templated,
                list: None,
            },
        ];
        for spec in self
            .fields
            .get(&block.block_type)
            .cloned()
            .unwrap_or_default()
        {
            let read_only = match &block.locked_props {
                LockedProps::None => false,
                LockedProps::All => true,
                LockedProps::Keys(keys) => keys.contains(&spec.key),
            };
            let list = (spec.kind == FieldKind::List).then(|| self.list_view(&block, &spec));
            out.push(InspectorFieldView {
                value: display_value(block.props.get(&spec.key), spec.kind),
                kind: spec.kind.name(),
                key: spec.key,
                label: spec.label,
                options: spec.options,
                read_only,
                list,
            });
        }
        out
    }

    /// A list field's rows as the inspector shows them. Each `Values` cell takes its axis labels from the sibling list
    /// it names.
    fn list_view(&self, block: &BlockRow, spec: &FieldSpec) -> InspectorList {
        let items = list_items(block, &spec.key);
        let count = items.len() as i64;
        let rows = items
            .iter()
            .enumerate()
            .map(|(index, item)| InspectorListRow {
                cells: spec
                    .item_fields
                    .iter()
                    .map(|field| match field.kind {
                        FieldKind::Values => {
                            let labels = field
                                .of
                                .as_deref()
                                .map(|of| self.axis_labels(block, of))
                                .unwrap_or_default();
                            let entries = item.get(&field.key).and_then(Value::as_array);
                            let steps = (0..labels.len())
                                .map(|axis| {
                                    entries
                                        .and_then(|e| e.get(axis))
                                        .and_then(Value::as_f64)
                                        .map_or(0, |v| v as i32)
                                })
                                .collect();
                            InspectorListCell {
                                key: field.key.clone(),
                                label: field.label.clone(),
                                kind: field.kind.name(),
                                value: String::new(),
                                axis_labels: labels,
                                steps,
                                max: values_max(block, field).clamp(0, i32::MAX as i64) as i32,
                            }
                        }
                        _ => InspectorListCell {
                            key: field.key.clone(),
                            label: field.label.clone(),
                            kind: field.kind.name(),
                            value: display_value(item.get(&field.key), field.kind),
                            axis_labels: Vec::new(),
                            steps: Vec::new(),
                            max: 0,
                        },
                    })
                    .collect(),
                can_up: index > 0,
                can_down: (index as i64) + 1 < count,
            })
            .collect();
        InspectorList {
            rows,
            can_add: spec.max.is_none_or(|max| count < max),
            can_remove: spec.min.is_none_or(|min| count > min),
        }
    }

    /// The labels of the rows of the list prop `of`: its first text item field (`label` in the registry), per row.
    fn axis_labels(&self, block: &BlockRow, of: &str) -> Vec<String> {
        let label_key = self
            .fields
            .get(&block.block_type)
            .and_then(|specs| specs.iter().find(|s| s.key == of))
            .and_then(|list| list.item_fields.iter().find(|f| f.kind == FieldKind::Text))
            .map_or_else(|| "label".to_string(), |f| f.key.clone());
        list_items(block, of)
            .iter()
            .map(|row| {
                row.get(&label_key)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string()
            })
            .collect()
    }

    // ----- Configuration -----

    /// The registry's inspector fields per block type. Replaces the previous set.
    pub fn set_field_specs(&mut self, fields: HashMap<String, Vec<FieldSpec>>) {
        self.fields = fields;
    }

    /// The width text is wrapped to for caret and line positions, in logical pixels (the editor's text column).
    pub fn set_layout_width(&mut self, width: f32) {
        self.layout_width = width;
    }

    /// The base URL of the website, for the embed route of web-only blocks. None hides their preview (the rows carry an
    /// empty `web_url`).
    pub fn set_web_base(&mut self, base: Option<String>) -> Vec<ControllerEffect> {
        self.web_base = base;
        vec![ControllerEffect::RowsChanged]
    }

    /// Switches the locale. Clears the block selection and the menus.
    pub fn set_locale(&mut self, locale: &str) -> Vec<ControllerEffect> {
        self.locale = locale.to_string();
        self.rows = self.doc.rows(locale);
        self.focus = None;
        self.selection.clear();
        self.add_block = None;
        self.mention = None;
        self.mention_results.clear();
        self.emoji = None;
        self.block_menu = None;
        self.block_menu_shown = false;
        self.link = None;
        vec![
            ControllerEffect::RowsChanged,
            ControllerEffect::MenusChanged,
            ControllerEffect::LocaleChanged {
                locale: locale.to_string(),
            },
        ]
    }

    /// The locale switcher's choice (a chip, or "Add language"). The text appears once the user types in it.
    pub fn locale_chosen(&mut self, code: &str) -> Vec<ControllerEffect> {
        if code == self.locale {
            return Vec::new();
        }
        self.set_locale(code)
    }

    /// Reloads the rows after a change made outside the controller (a co-editor's update, an import). Does not send
    /// anything to the room.
    pub fn refresh(&mut self) -> Vec<ControllerEffect> {
        self.rows = self.doc.rows(&self.locale);
        let mut out = vec![ControllerEffect::RowsChanged];
        out.extend(self.refocus(Vec::new()));
        out
    }

    /// The co-editors' cursors, from `SyncSession::remote_cursors`.
    pub fn set_remote_cursors(&mut self, cursors: Vec<RemoteCursor>) -> Vec<ControllerEffect> {
        self.remote = cursors;
        vec![ControllerEffect::RowsChanged]
    }

    /// The comments of the page, from the app. Replaces the previous set.
    pub fn set_comments(&mut self, comments: Vec<CommentView>) -> Vec<ControllerEffect> {
        self.comments = comments;
        vec![
            ControllerEffect::RowsChanged,
            ControllerEffect::MenusChanged,
        ]
    }

    // ----- Text and caret (from the TextInput of a row) -----

    /// The caret of a row, reported before every key press and every text edit. Closes a menu left on another block.
    pub fn caret_moved(&mut self, row: usize, anchor: usize, head: usize) -> Vec<ControllerEffect> {
        let Some(block) = self.rows.get(row) else {
            return Vec::new();
        };
        let id = block.id.clone();
        let moved_away = self.focus.as_ref().is_some_and(|f| f.id != id);
        self.focus = Some(Focus {
            id: id.clone(),
            anchor,
            head,
        });
        let mut out = Vec::new();
        let closes = |t: &Option<Trigger>| t.as_ref().is_some_and(|t| t.id != id);
        if closes(&self.emoji) {
            self.emoji = None;
            out.push(ControllerEffect::MenusChanged);
        }
        if closes(&self.mention) {
            self.mention = None;
            self.mention_results.clear();
            out.push(ControllerEffect::MenusChanged);
        }
        if moved_away && !self.selection.is_empty() && !self.selection.contains(&id) {
            self.selection.clear();
            out.push(ControllerEffect::RowsChanged);
        }
        out
    }

    /// The row's text changed (the `TextInput` already shows it). Saves it, and opens or updates the `@` and `:` menus,
    /// or runs a markdown shortcut when the paragraph's text became exactly a marker. Call [`Self::caret_moved`] first.
    pub fn text_edited(&mut self, row: usize, new_text: &str) -> Vec<ControllerEffect> {
        let Some(block) = self.rows.get(row).cloned() else {
            return Vec::new();
        };
        let Some(field) = block.inline_field.clone() else {
            return Vec::new();
        };
        let old = self.plain(&block.id, &field);
        if old == new_text {
            return Vec::new();
        }
        if block.block_type == PARAGRAPH
            && let Some(kind) = shortcut(new_text)
        {
            return self.apply_shortcut(&block, kind);
        }
        let (start, _, new_end) = changed_region(&old, new_text);
        let inserted = &new_text[start..new_end];
        // Slint reports the edit before the caret move, so the caret is taken to sit after the inserted text.
        let head = new_end;
        if let Err(err) = self
            .doc
            .replace_text(&block.id, &field, &self.locale, new_text)
        {
            return error(err);
        }
        self.focus = Some(Focus {
            id: block.id.clone(),
            anchor: head,
            head,
        });
        let mut out = self.after_change();

        let before = new_text[..start].chars().next_back();
        let at_word_start = before.is_none_or(char::is_whitespace);
        if at_word_start && matches!(inserted, "@" | ":") {
            self.open_trigger(inserted, &block.id, &field, start);
            if inserted == "@" {
                out.push(ControllerEffect::MentionSearch {
                    query: String::new(),
                });
            }
        }

        if let Some(trigger) = self.emoji.clone().filter(|t| t.id == block.id) {
            match Self::query_of(new_text, &trigger, head) {
                Some(query) => {
                    self.emoji = Some(Trigger {
                        query,
                        selected: 0,
                        ..trigger
                    })
                }
                None => self.emoji = None,
            }
            out.push(ControllerEffect::MenusChanged);
        }
        if let Some(trigger) = self.mention.clone().filter(|t| t.id == block.id) {
            match Self::query_of(new_text, &trigger, head) {
                Some(query) => {
                    out.push(ControllerEffect::MentionSearch {
                        query: query.clone(),
                    });
                    self.mention = Some(Trigger {
                        query,
                        selected: 0,
                        ..trigger
                    });
                }
                None => {
                    self.mention = None;
                    self.mention_results.clear();
                }
            }
            out.push(ControllerEffect::MenusChanged);
        }
        out
    }

    /// Opens the menu for a trigger character (`@` or `:`) typed at byte `at`, closing the other.
    fn open_trigger(&mut self, ch: &str, id: &str, field: &str, at: usize) {
        let trigger = Trigger {
            id: id.to_string(),
            field: field.to_string(),
            at,
            query: String::new(),
            selected: 0,
        };
        self.mention = None;
        self.emoji = None;
        self.mention_results.clear();
        match ch {
            "@" => self.mention = Some(trigger),
            _ => self.emoji = Some(trigger),
        }
    }

    /// The text typed after a menu trigger, or None when the menu must close (the trigger was deleted, the caret left
    /// it, or the query has a space).
    fn query_of(text: &str, trigger: &Trigger, head: usize) -> Option<String> {
        if head <= trigger.at || !text.get(trigger.at..)?.starts_with(['@', ':']) {
            return None;
        }
        let query = text.get(trigger.at + 1..head)?;
        if query.contains(char::is_whitespace) {
            return None;
        }
        Some(query.to_string())
    }

    /// The key pressed in a row. Returns whether the editor took it, and what changed. Call [`Self::caret_moved`] with
    /// the caret before the key.
    pub fn key(&mut self, row: usize, input: KeyInput) -> KeyResult {
        let Some(block) = self.rows.get(row).cloned() else {
            return KeyResult::pass();
        };
        let mods = input.mods;
        let ctrl = mods.primary(self.keymap.platform());
        let (anchor, head) = self.caret_in(&block.id);

        if let Some(result) = self.menu_key(&block.id, &input) {
            return result;
        }
        if let Some(action) = BlockAction::from_key(&input, &self.keymap, &self.prefix) {
            return KeyResult::done(self.block_shortcut(action, &block.id));
        }
        if !self.selection.is_empty()
            && let Some(result) = self.block_mode_key(row, &input)
        {
            return result;
        }
        // Ctrl+Shift+Enter by default: the add-block dialog, at the end of the page.
        let add_block = chord_of(&input, self.keymap.platform());
        let add_block_end = format!("{}{ADD_BLOCK_END}", self.prefix);
        if self.keymap.lookup(&[scope_of(&self.prefix)], &add_block) == Some(add_block_end.as_str())
        {
            return KeyResult::done(self.open_add_block(AddTarget::End));
        }
        if let Some(result) = self.fallback_key(&block, &input) {
            return result;
        }

        let text = match &block.inline_field {
            Some(field) => self.plain(&block.id, field),
            None => String::new(),
        };
        match &input.key {
            Key::Enter if !mods.shift && !ctrl && !mods.alt => {
                self.key_enter(&block, &text, anchor, head)
            }
            Key::Backspace if !ctrl && !mods.alt => self.key_backspace(&block, anchor, head),
            Key::Delete if !ctrl && !mods.alt => self.key_delete(row, &text, anchor, head),
            Key::Up | Key::Down if mods.alt && mods.shift && !ctrl => {
                let up = input.key == Key::Up;
                self.move_block(&block.id, up, anchor, head)
            }
            Key::Up | Key::Down if !ctrl && !mods.alt => {
                let up = input.key == Key::Up;
                self.key_vertical(row, &block, &text, head, up, mods.shift)
            }
            Key::Char(c) if ctrl => self.key_control(&block, anchor, head, *c, mods),
            _ => KeyResult::pass(),
        }
    }

    // ----- Keys, by group -----

    fn key_enter(&mut self, block: &BlockRow, text: &str, anchor: usize, head: usize) -> KeyResult {
        let Some(field) = block.inline_field.clone() else {
            return KeyResult::done(self.insert_after(block, PARAGRAPH));
        };
        let (lo, hi) = (anchor.min(head), anchor.max(head));
        let mut at = head;
        if lo != hi {
            if let Err(err) =
                self.doc
                    .replace_text(&block.id, &field, &self.locale, &without(text, lo..hi))
            {
                return KeyResult::done(error(err));
            }
            at = lo;
        }
        match self.doc.split_block(&block.id, &field, &self.locale, at) {
            Ok(new_id) => {
                let eff = self.after_change();
                KeyResult::done(self.land(&new_id, 0, 0, eff))
            }
            Err(err) => KeyResult::done(error(err)),
        }
    }

    fn key_backspace(&mut self, block: &BlockRow, anchor: usize, head: usize) -> KeyResult {
        // A selection, or a caret that is not at the start: the TextInput deletes, and text_edited saves it.
        if anchor != head || head != 0 {
            return KeyResult::pass();
        }
        let Some(field) = block.inline_field.clone() else {
            return KeyResult::pass();
        };
        match self
            .doc
            .merge_into_previous(&block.id, &field, &self.locale)
        {
            Ok(Some((target, caret))) => {
                let eff = self.after_change();
                KeyResult::done(self.land(&target, caret, caret, eff))
            }
            // The first text block: nothing before it to merge into.
            Ok(None) => KeyResult::done(Vec::new()),
            Err(err) => KeyResult::done(error(err)),
        }
    }

    fn key_delete(&mut self, row: usize, text: &str, anchor: usize, head: usize) -> KeyResult {
        if anchor != head || head != text.len() {
            return KeyResult::pass();
        }
        let Some(next) = self.rows.get(row + 1).cloned() else {
            return KeyResult::done(Vec::new());
        };
        let Some(next_field) = next.inline_field.clone() else {
            return KeyResult::done(Vec::new());
        };
        match self
            .doc
            .merge_into_previous(&next.id, &next_field, &self.locale)
        {
            Ok(Some((target, caret))) => {
                let eff = self.after_change();
                KeyResult::done(self.land(&target, caret, caret, eff))
            }
            Ok(None) => KeyResult::done(Vec::new()),
            Err(err) => KeyResult::done(error(err)),
        }
    }

    /// Up and Down. At the first or last visual line (soft-wrapped lines count, from the layout) the caret moves to the
    /// neighbouring block, keeping its horizontal position. Within the block the TextInput moves it. Shift at the edge
    /// selects the block (block mode).
    fn key_vertical(
        &mut self,
        row: usize,
        block: &BlockRow,
        text: &str,
        head: usize,
        up: bool,
        shift: bool,
    ) -> KeyResult {
        let (first, last) = self.edges(block, text, head);
        if (up && !first) || (!up && !last) {
            return KeyResult::pass();
        }
        let target = if up {
            row.checked_sub(1)
        } else {
            Some(row + 1).filter(|r| *r < self.rows.len())
        };
        let Some(target) = target else {
            return KeyResult::done(Vec::new());
        };
        let neighbour = self.rows[target].clone();
        if shift {
            self.selection = vec![block.id.clone(), neighbour.id.clone()];
            return KeyResult::done(vec![ControllerEffect::RowsChanged]);
        }
        // The x position of the caret in this block, found on the neighbour's line nearest to it.
        let column = match &neighbour.inline_field {
            Some(field) => {
                let x = caret_rect(
                    text,
                    font_size(&block.block_type, block.heading_level),
                    self.layout_width,
                    clamp(text, head),
                )
                .0;
                let neighbour_text = self.plain(&neighbour.id, field);
                // Up lands on the neighbour's last line, Down on its first.
                offset_at(
                    &neighbour_text,
                    font_size(&neighbour.block_type, neighbour.heading_level),
                    self.layout_width,
                    x,
                    if up { usize::MAX } else { 0 },
                )
            }
            None => 0,
        };
        KeyResult::done(self.land(&neighbour.id, column, column, Vec::new()))
    }

    /// Ctrl or Meta with a letter. The block shortcuts (Ctrl+Alt+M among them) are handled through the keymap before this
    /// (see [`BlockAction::from_key`]); Alt chords left here are not the editor's.
    fn key_control(
        &mut self,
        block: &BlockRow,
        anchor: usize,
        head: usize,
        letter: char,
        mods: Mods,
    ) -> KeyResult {
        let lower = letter.to_ascii_lowercase();
        if mods.alt {
            return KeyResult::pass();
        }
        let range = anchor.min(head)..anchor.max(head);
        let mark = match lower {
            'b' => Some(MarkKind::Bold),
            'i' => Some(MarkKind::Italic),
            'u' => Some(MarkKind::Underline),
            'e' => Some(MarkKind::Code),
            'x' if mods.shift => Some(MarkKind::Strikethrough),
            _ => None,
        };
        if let Some(mark) = mark {
            if block.inline_field.is_none() {
                return KeyResult::done(Vec::new());
            }
            return KeyResult::done(self.apply_mark(block, anchor, head, range, mark));
        }
        match lower {
            'k' if block.inline_field.is_some() => KeyResult::done(self.open_link()),
            'd' if !mods.shift => {
                if !self.selection.is_empty() {
                    return KeyResult::done(self.duplicate_selection());
                }
                match self.doc.duplicate(&block.id) {
                    Ok(new_id) => {
                        let eff = self.after_change();
                        KeyResult::done(self.land(&new_id, anchor, head, eff))
                    }
                    Err(err) => KeyResult::done(error(err)),
                }
            }
            'z' => {
                if mods.shift {
                    self.doc.redo();
                } else {
                    self.doc.undo();
                }
                let eff = self.after_change();
                KeyResult::done(self.refocus(eff))
            }
            'y' => {
                self.doc.redo();
                let eff = self.after_change();
                KeyResult::done(self.refocus(eff))
            }
            _ => KeyResult::pass(),
        }
    }

    /// Typing into a row whose text is empty in this locale (it shows the `en` text, read-only). The first character
    /// creates the locale's text: the `en` text is copied in, then the character is added at its end.
    fn fallback_key(&mut self, block: &BlockRow, input: &KeyInput) -> Option<KeyResult> {
        if self.locale == "en" {
            return None;
        }
        let field = block.inline_field.clone()?;
        if !self.is_fallback(&block.id, &field) {
            return None;
        }
        let ctrl = input.mods.primary(self.keymap.platform());
        match &input.key {
            Key::Char(c) if !ctrl && !input.mods.alt => {
                let base = self.doc.text(&block.id, &field, "en").plain;
                let typed = format!("{base}{c}");
                if let Err(err) = self
                    .doc
                    .replace_text(&block.id, &field, &self.locale, &typed)
                {
                    return Some(KeyResult::done(error(err)));
                }
                let caret = typed.len();
                let eff = self.after_change();
                Some(KeyResult::done(self.land(&block.id, caret, caret, eff)))
            }
            // Read-only until the user types: these keys do nothing.
            Key::Enter | Key::Backspace | Key::Delete => Some(KeyResult::done(Vec::new())),
            _ => None,
        }
    }

    /// Whether a field has no text in the current locale while `en` has some to show (the row is a fallback).
    fn is_fallback(&self, id: &str, field: &str) -> bool {
        self.locale != "en" && self.doc.text(id, field, &self.locale).plain.is_empty()
    }

    /// Keys while a menu is open. None when the key is not the menu's.
    fn menu_key(&mut self, id: &str, input: &KeyInput) -> Option<KeyResult> {
        if let Some(trigger) = self.mention.clone().filter(|t| t.id == id) {
            let count = self.mention_results.len();
            match menu_step(&input.key, trigger.selected, count) {
                MenuStep::Pass => {}
                MenuStep::Move(to) => {
                    if let Some(t) = self.mention.as_mut() {
                        t.selected = to;
                    }
                    return Some(KeyResult::done(vec![ControllerEffect::MenusChanged]));
                }
                MenuStep::Close => {
                    self.mention = None;
                    self.mention_results.clear();
                    return Some(KeyResult::done(vec![ControllerEffect::MenusChanged]));
                }
                MenuStep::Choose(index) => {
                    return Some(KeyResult::done(self.mention_chosen(index)));
                }
            }
        }
        if let Some(trigger) = self.emoji.clone().filter(|t| t.id == id) {
            let count = self.emoji_menu_items().len();
            match menu_step(&input.key, trigger.selected, count) {
                MenuStep::Pass => {}
                MenuStep::Move(to) => {
                    if let Some(t) = self.emoji.as_mut() {
                        t.selected = to;
                    }
                    return Some(KeyResult::done(vec![ControllerEffect::MenusChanged]));
                }
                MenuStep::Close => {
                    self.emoji = None;
                    return Some(KeyResult::done(vec![ControllerEffect::MenusChanged]));
                }
                MenuStep::Choose(index) => return Some(KeyResult::done(self.emoji_chosen(index))),
            }
        }
        None
    }

    /// Keys in block mode. None when the key falls through to the text mode rules.
    fn block_mode_key(&mut self, row: usize, input: &KeyInput) -> Option<KeyResult> {
        let mods = input.mods;
        let ctrl = mods.primary(self.keymap.platform());
        match &input.key {
            Key::Escape => Some(KeyResult::done(self.clear_selection())),
            Key::Backspace | Key::Delete => Some(KeyResult::done(self.delete_selection())),
            Key::Up | Key::Down if mods.alt && mods.shift => {
                let up = input.key == Key::Up;
                Some(KeyResult::done(self.move_selection(up)))
            }
            Key::Char(c) if ctrl && c.eq_ignore_ascii_case(&'d') => {
                Some(KeyResult::done(self.duplicate_selection()))
            }
            Key::Enter if !mods.shift && !ctrl => {
                let first = self.selection_in_order().into_iter().next()?;
                self.selection.clear();
                let caret = self
                    .block_by_id(&first)
                    .and_then(|b| b.inline_field.map(|f| self.plain(&first, &f).len()))
                    .unwrap_or(0);
                let eff = self.after_change();
                Some(KeyResult::done(self.land(&first, caret, caret, eff)))
            }
            Key::Up | Key::Down => {
                // Leave block mode and move to the neighbour.
                let neighbour = if input.key == Key::Up {
                    row.checked_sub(1)
                } else {
                    Some(row + 1).filter(|r| *r < self.rows.len())
                };
                self.selection.clear();
                let mut eff = vec![ControllerEffect::RowsChanged];
                if let Some(target) = neighbour {
                    let id = self.rows[target].id.clone();
                    eff = self.land(&id, 0, 0, eff);
                }
                Some(KeyResult::done(eff))
            }
            Key::Char(_) if !ctrl && !mods.alt => {
                // Typing leaves block mode; the character goes into the focused text.
                self.selection.clear();
                Some(KeyResult {
                    handled: false,
                    effects: vec![ControllerEffect::RowsChanged],
                })
            }
            _ => None,
        }
    }

    // ----- Menus, toolbar, inspector and pointer actions -----

    /// Opens the add-block dialog for `target`, with no query and the first block type highlighted. Closes the block
    /// menu.
    fn open_add_block(&mut self, target: AddTarget) -> Vec<ControllerEffect> {
        self.block_menu = None;
        self.block_menu_shown = false;
        self.add_block = Some(AddBlockState {
            target,
            query: String::new(),
            selected: 0,
        });
        vec![ControllerEffect::MenusChanged]
    }

    /// The add-block dialog's search text changed. The first match is highlighted again.
    pub fn add_block_query(&mut self, text: &str) -> Vec<ControllerEffect> {
        if let Some(state) = self.add_block.as_mut() {
            state.query = text.to_string();
            state.selected = 0;
        }
        vec![ControllerEffect::MenusChanged]
    }

    /// Up (-1) or Down (+1) in the add-block dialog. The highlight stays on block types and stops at the ends.
    pub fn add_block_move(&mut self, delta: isize) -> Vec<ControllerEffect> {
        let count = self.add_block_choices().len();
        if let Some(state) = self.add_block.as_mut()
            && count > 0
        {
            state.selected =
                (state.selected as isize + delta).clamp(0, count as isize - 1) as usize;
        }
        vec![ControllerEffect::MenusChanged]
    }

    /// A row of the add-block dialog was picked (a click, or Enter on the highlight). A heading does nothing. The block
    /// goes where the dialog was opened: at the end of the page, or above or below its block. The new block takes the
    /// focus, and its text is where the caret goes.
    pub fn add_block_picked(&mut self, row: usize) -> Vec<ControllerEffect> {
        let Some(state) = self.add_block.clone() else {
            return Vec::new();
        };
        let Some(entry) = self
            .add_block_rows()
            .into_iter()
            .nth(row)
            .filter(|r| !r.heading)
        else {
            return Vec::new();
        };
        self.add_block = None;
        self.insert_at(&state.target, &entry.block_type)
    }

    /// The add-block dialog was closed (Escape, its close control, or a click outside it).
    pub fn add_block_dismissed(&mut self) -> Vec<ControllerEffect> {
        self.add_block = None;
        vec![ControllerEffect::MenusChanged]
    }

    /// Inserts a block of `block_type` for `target`, and focuses it. A block the registry does not allow there is
    /// refused (the refusal is an error effect).
    fn insert_at(&mut self, target: &AddTarget, block_type: &str) -> Vec<ControllerEffect> {
        let result = match target {
            AddTarget::End => match self.rows.iter().rev().find(|r| r.depth == 0).cloned() {
                Some(last) => {
                    self.doc
                        .insert_block(last.parent.as_deref(), Some(&last.id), block_type)
                }
                None => self.doc.insert_block(None, None, block_type),
            },
            AddTarget::Below(id) => match self.block_by_id(id) {
                Some(block) => {
                    self.doc
                        .insert_block(block.parent.as_deref(), Some(&block.id), block_type)
                }
                None => return error("The block is gone"),
            },
            AddTarget::Above(id) => match self.block_by_id(id) {
                Some(block) => {
                    // After the previous sibling, or first among the siblings when there is none.
                    let index = self.index_of(id).unwrap_or(0);
                    let before = self.rows[..index]
                        .iter()
                        .rev()
                        .find(|r| r.parent == block.parent)
                        .map(|r| r.id.clone());
                    self.doc
                        .insert_block(block.parent.as_deref(), before.as_deref(), block_type)
                }
                None => return error("The block is gone"),
            },
        };
        match result {
            Ok(new_id) => {
                let eff = self.after_change();
                self.land(&new_id, 0, 0, eff)
            }
            Err(err) => error(err),
        }
    }

    /// The mention picker's own filter changed.
    pub fn mention_query(&mut self, text: &str) -> Vec<ControllerEffect> {
        if self.mention.is_none() {
            return Vec::new();
        }
        vec![ControllerEffect::MentionSearch {
            query: text.to_string(),
        }]
    }

    /// The app's answer to a `MentionSearch`.
    pub fn set_mention_results(&mut self, results: Vec<MentionChoice>) -> Vec<ControllerEffect> {
        self.mention_results = results;
        vec![ControllerEffect::MenusChanged]
    }

    /// A mention was chosen. Replaces `@query` with the mention, as an atomic run of text.
    pub fn mention_chosen(&mut self, index: usize) -> Vec<ControllerEffect> {
        let Some(choice) = self.mention_results.get(index).cloned() else {
            return Vec::new();
        };
        let Some(trigger) = self.mention.take() else {
            return Vec::new();
        };
        self.mention_results.clear();
        let head = self.caret_in(&trigger.id).1;
        let text = self.plain(&trigger.id, &trigger.field);
        let end = clamp(&text, head.max(trigger.at));
        let remaining = without(&text, trigger.at..end);
        if let Err(err) =
            self.doc
                .replace_text(&trigger.id, &trigger.field, &self.locale, &remaining)
        {
            return error(err);
        }
        let mention = Mention {
            entry_id: choice.entry_id,
            collection: choice.collection,
            slug: choice.slug,
            title: Some(choice.title),
        };
        match self.doc.insert_mention(
            &trigger.id,
            &trigger.field,
            &self.locale,
            trigger.at,
            mention,
        ) {
            Ok(caret) => {
                let eff = self.after_change();
                self.land(&trigger.id, caret, caret, eff)
            }
            Err(err) => error(err),
        }
    }

    /// The mention picker was closed by a pointer press outside it.
    pub fn mention_dismissed(&mut self) -> Vec<ControllerEffect> {
        self.mention = None;
        self.mention_results.clear();
        vec![ControllerEffect::MenusChanged]
    }

    /// An emoji was chosen from the `:` picker. Replaces `:query` with the emoji.
    pub fn emoji_chosen(&mut self, index: usize) -> Vec<ControllerEffect> {
        let Some(choice) = self.emoji_menu_items().get(index).cloned() else {
            return Vec::new();
        };
        let Some(trigger) = self.emoji.take() else {
            return Vec::new();
        };
        let head = self.caret_in(&trigger.id).1;
        let text = self.plain(&trigger.id, &trigger.field);
        let end = clamp(&text, head.max(trigger.at));
        let remaining = without(&text, trigger.at..end);
        if let Err(err) =
            self.doc
                .replace_text(&trigger.id, &trigger.field, &self.locale, &remaining)
        {
            return error(err);
        }
        match self.doc.insert_emoji(
            &trigger.id,
            &trigger.field,
            &self.locale,
            trigger.at,
            &choice.emoji,
            &choice.shortcode,
        ) {
            Ok(caret) => {
                let eff = self.after_change();
                self.land(&trigger.id, caret, caret, eff)
            }
            Err(err) => error(err),
        }
    }

    /// The emoji picker was closed by a pointer press outside it.
    pub fn emoji_dismissed(&mut self) -> Vec<ControllerEffect> {
        self.emoji = None;
        vec![ControllerEffect::MenusChanged]
    }

    /// Ends block selection: Escape, or the caret moved inside a block's text. Returns the rows change when there was a
    /// selection to end.
    pub fn clear_selection(&mut self) -> Vec<ControllerEffect> {
        if self.selection.is_empty() {
            return Vec::new();
        }
        self.selection.clear();
        vec![ControllerEffect::RowsChanged]
    }

    /// The page's title or description (`key` is "title" or "description") in the current locale, else English.
    pub fn meta_text(&self, key: &str) -> String {
        let Ok(page) = self.doc.page() else {
            return String::new();
        };
        let value = &page["meta"][key];
        value[self.locale.as_str()]
            .as_str()
            .or_else(|| value["en"].as_str())
            .or_else(|| value.as_str())
            .unwrap_or_default()
            .to_string()
    }

    /// The title or description was edited in the current locale.
    pub fn meta_edited(&mut self, key: &str, text: &str) -> Vec<ControllerEffect> {
        match self.doc.set_meta_text(key, &self.locale, text) {
            Ok(()) => vec![ControllerEffect::SyncNeeded],
            Err(err) => error(err),
        }
    }

    /// The page's collection properties (`meta.properties`), for the page panel.
    pub fn properties(&self) -> serde_json::Map<String, Value> {
        self.doc
            .page()
            .ok()
            .and_then(|p| p["content"]["properties"].as_object().cloned())
            .unwrap_or_default()
    }

    /// One collection property changed in the page panel.
    pub fn property_changed(&mut self, key: &str, value: Value) -> Vec<ControllerEffect> {
        match self.doc.set_property(key, value) {
            Ok(()) => vec![ControllerEffect::SyncNeeded],
            Err(err) => error(err),
        }
    }

    /// A block's grip was clicked: the block becomes the selection, and its block menu opens. This is the one way a
    /// block is selected with the pointer.
    pub fn grip_clicked(&mut self, row: usize) -> Vec<ControllerEffect> {
        let Some(block) = self.rows.get(row) else {
            return Vec::new();
        };
        self.selection = vec![block.id.clone()];
        self.block_menu = Some(block.id.clone());
        self.block_menu_shown = true;
        vec![
            ControllerEffect::RowsChanged,
            ControllerEffect::MenusChanged,
        ]
    }

    /// A block menu entry was chosen. The actions are the ids of the menu the markup builds: select, comment, move up
    /// or down, add a block above or below (opens the add-block dialog), duplicate above or below, and delete.
    pub fn block_menu_chosen(&mut self, action: &str) -> Vec<ControllerEffect> {
        let Some(id) = self.block_menu.take() else {
            return Vec::new();
        };
        self.block_menu_shown = false;
        let mut out = match BlockAction::from_menu(action) {
            Some(action) => self.block_action(action, vec![id], false),
            None => Vec::new(),
        };
        out.push(ControllerEffect::MenusChanged);
        out
    }

    /// A block shortcut. It acts on the block selection when there is one, else on the focused block.
    fn block_shortcut(&mut self, action: BlockAction, focused: &str) -> Vec<ControllerEffect> {
        let selected = self.selection_in_order();
        if selected.is_empty() {
            self.block_action(action, vec![focused.to_string()], false)
        } else {
            self.block_action(action, selected, true)
        }
    }

    /// Runs a block action on `ids`, which are in display order and not empty. With `keep_selection` (a block selection)
    /// the blocks stay selected and the focus stays where it was; otherwise the focus lands on the block the action made.
    /// Each action is one undo step per block it changes.
    fn block_action(
        &mut self,
        action: BlockAction,
        ids: Vec<String>,
        keep_selection: bool,
    ) -> Vec<ControllerEffect> {
        let Some(first) = ids.first().cloned() else {
            return Vec::new();
        };
        let last = ids.last().cloned().unwrap_or_else(|| first.clone());
        match action {
            BlockAction::Select => {
                self.selection = ids;
                vec![ControllerEffect::RowsChanged]
            }
            BlockAction::Comment => self.open_comments(Some(first.clone()), ids),
            BlockAction::MoveUp | BlockAction::MoveDown => {
                let up = action == BlockAction::MoveUp;
                let mut order = ids;
                if !up {
                    order.reverse();
                }
                for id in &order {
                    let moved = if up {
                        self.doc.move_up(id)
                    } else {
                        self.doc.move_down(id)
                    };
                    if let Err(err) = moved {
                        let mut eff = self.after_change();
                        eff.extend(error(err));
                        return eff;
                    }
                }
                let eff = self.after_change();
                if keep_selection {
                    eff
                } else {
                    self.land(&first, 0, 0, eff)
                }
            }
            BlockAction::AddAbove => self.open_add_block(AddTarget::Above(first)),
            BlockAction::AddBelow => self.open_add_block(AddTarget::Below(last)),
            BlockAction::DuplicateAbove | BlockAction::DuplicateBelow => {
                let above = action == BlockAction::DuplicateAbove;
                let mut copies = Vec::new();
                for id in &ids {
                    let copy = match self.doc.duplicate(id) {
                        Ok(copy) => copy,
                        Err(err) => {
                            let mut eff = self.after_change();
                            eff.extend(error(err));
                            return eff;
                        }
                    };
                    // The copy lands after its block; "above" moves it back over the block.
                    let placed = if above {
                        self.doc.move_up(&copy)
                    } else {
                        Ok(())
                    };
                    if let Err(err) = placed {
                        let mut eff = self.after_change();
                        eff.extend(error(err));
                        return eff;
                    }
                    copies.push(copy);
                }
                let eff = self.after_change();
                if keep_selection {
                    self.selection = copies;
                    eff
                } else {
                    self.land(&copies[0], 0, 0, eff)
                }
            }
            BlockAction::Delete => {
                self.selection = ids;
                self.delete_selection()
            }
        }
    }

    /// The block menu was closed without a choice (Escape, or a click outside it).
    pub fn block_menu_dismissed(&mut self) -> Vec<ControllerEffect> {
        self.block_menu_shown = false;
        vec![ControllerEffect::MenusChanged]
    }

    /// Where a block from row `from` lands when dropped before row `to`, at `depth`: its id, its new parent (the
    /// nearest row above the drop point one level shallower, or the page root) and its index among that parent's
    /// children. `None` when the drop changes nothing (onto its own row, or just after it) or the rows are out of range.
    fn drop_landing(
        &self,
        from: usize,
        to: usize,
        depth: usize,
    ) -> Option<(String, Option<String>, usize)> {
        let block = self.rows.get(from)?;
        if to == from || to == from + 1 || to > self.rows.len() {
            return None;
        }
        let above = &self.rows[..to];
        let parent = if depth == 0 {
            None
        } else {
            above
                .iter()
                .rev()
                .find(|r| r.depth + 1 == depth)
                .map(|r| r.id.clone())
        };
        let index = above
            .iter()
            .filter(|r| r.parent == parent && r.id != block.id)
            .count();
        Some((block.id.clone(), parent, index))
    }

    /// Whether a drop of row `from` before row `to`, at `depth`, may happen: it moves the block, the block is not
    /// locked by its template, and its new parent allows its block type (`registry::allowed_child`). The markup draws
    /// the drop line only where this holds, and a drop where it does not holds does nothing.
    pub fn drag_allowed(&self, from: usize, to: usize, depth: usize) -> bool {
        let Some((id, parent, _)) = self.drop_landing(from, to, depth) else {
            return false;
        };
        let block = &self.rows[from];
        if block.templated || parent.as_deref() == Some(id.as_str()) {
            return false;
        }
        let parent_type = parent
            .as_deref()
            .and_then(|p| self.rows.iter().find(|r| r.id == p))
            .map(|r| r.block_type.as_str());
        registry::allowed_child(parent_type, &block.block_type)
    }

    /// A block was dropped before row `to`, at `depth`, as one change (one undo step). A drop that
    /// [`Self::drag_allowed`] refuses does nothing.
    pub fn drag_dropped(&mut self, from: usize, to: usize, depth: usize) -> Vec<ControllerEffect> {
        if !self.drag_allowed(from, to, depth) {
            return Vec::new();
        }
        let Some((id, parent, index)) = self.drop_landing(from, to, depth) else {
            return Vec::new();
        };
        self.block_menu = None;
        self.block_menu_shown = false;
        match self.doc.move_block(&id, parent.as_deref(), index) {
            Ok(()) => {
                self.selection = vec![id];
                self.after_change()
            }
            Err(err) => error(err),
        }
    }

    /// A toolbar action: `undo`, `redo`, `bold`, `italic`, `underline`, `strike`, `code`, `link`, `mention`, `emoji`,
    /// `insert` (the add-block dialog), `block-menu`, `move-up`, `move-down`, `comment` or `done`. Unknown names do
    /// nothing.
    pub fn toolbar(&mut self, action: &str) -> Vec<ControllerEffect> {
        // Undo and redo of this user's own changes (the web toolbar's arrows).
        if action == "undo" || action == "redo" {
            let changed = if action == "undo" {
                self.doc.undo()
            } else {
                self.doc.redo()
            };
            return if changed {
                self.after_change()
            } else {
                Vec::new()
            };
        }
        let mark = match action {
            "bold" => Some(MarkKind::Bold),
            "italic" => Some(MarkKind::Italic),
            "underline" => Some(MarkKind::Underline),
            "strike" => Some(MarkKind::Strikethrough),
            "code" => Some(MarkKind::Code),
            _ => None,
        };
        if let Some(mark) = mark {
            let Some((block, anchor, head)) = self.focus_with_caret() else {
                return Vec::new();
            };
            let range = anchor.min(head)..anchor.max(head);
            return self.apply_mark(&block, anchor, head, range, mark);
        }
        match action {
            "link" => self.open_link(),
            "mention" => self.type_at_caret("@"),
            "emoji" => self.type_at_caret(":"),
            "insert" => self.open_add_block(AddTarget::End),
            "block-menu" => match self.focus_block().and_then(|b| self.index_of(&b.id)) {
                Some(row) => self.grip_clicked(row),
                None => Vec::new(),
            },
            "move-up" | "move-down" => {
                let Some((block, anchor, head)) = self.focus_with_caret() else {
                    return Vec::new();
                };
                self.move_block(&block.id, action == "move-up", anchor, head)
                    .effects
            }
            "comment" => self.comment_for_selection(),
            "done" => {
                if let Some(block) = self.focus_block() {
                    self.selection = vec![block.id];
                }
                vec![ControllerEffect::Done, ControllerEffect::RowsChanged]
            }
            _ => Vec::new(),
        }
    }

    /// Ctrl+K or the toolbar's Link: opens the link prompt for the selected text. It fills in the existing link when
    /// the selection already has one.
    fn open_link(&mut self) -> Vec<ControllerEffect> {
        let Some((block, anchor, head)) = self.focus_with_caret() else {
            return Vec::new();
        };
        let Some(field) = block.inline_field.clone() else {
            return Vec::new();
        };
        let range = anchor.min(head)..anchor.max(head);
        if range.is_empty() {
            return error("Select the text to link first");
        }
        let existing = self
            .doc
            .text(&block.id, &field, &self.locale)
            .spans
            .into_iter()
            .find(|s| s.range.start < range.end && range.start < s.range.end)
            .and_then(|s| s.link);
        self.link = Some(LinkState {
            id: block.id,
            field,
            range,
            anchor,
            head,
            has_link: existing.is_some(),
            url: existing.unwrap_or_default(),
        });
        vec![ControllerEffect::MenusChanged]
    }

    /// The link prompt's Apply. An empty URL removes the link. `new_tab` is accepted for the markup's toggle; the
    /// document model has no flag for it yet, so it is not stored.
    pub fn link_submit(&mut self, url: &str, new_tab: bool) -> Vec<ControllerEffect> {
        let _ = new_tab; // UNSURE: no new-tab flag in rimelight_content link spans yet.
        let Some(link) = self.link.take() else {
            return Vec::new();
        };
        let url = url.trim();
        let target = (!url.is_empty()).then_some(url);
        match self.doc.set_link(
            &link.id,
            &link.field,
            &self.locale,
            link.range.clone(),
            target,
        ) {
            Ok(()) => {
                let eff = self.after_change();
                let mut eff = self.land(&link.id, link.anchor, link.head, eff);
                eff.push(ControllerEffect::MenusChanged);
                eff
            }
            Err(err) => error(err),
        }
    }

    /// The link prompt's Remove link.
    pub fn link_remove(&mut self) -> Vec<ControllerEffect> {
        self.link_submit("", false)
    }

    /// The link prompt was cancelled.
    pub fn link_dismissed(&mut self) -> Vec<ControllerEffect> {
        self.link = None;
        vec![ControllerEffect::MenusChanged]
    }

    /// Opens the comment panel for the selected blocks (the first one scopes the panel), or for the page.
    fn comment_for_selection(&mut self) -> Vec<ControllerEffect> {
        let ids = if self.selection.is_empty() {
            self.focus_block().map(|b| vec![b.id]).unwrap_or_default()
        } else {
            self.selection_in_order()
        };
        let scope = ids.first().cloned();
        self.open_comments(scope, ids)
    }

    fn open_comments(&mut self, scope: Option<String>, ids: Vec<String>) -> Vec<ControllerEffect> {
        self.comment_scope = Some(scope.unwrap_or_default());
        vec![
            ControllerEffect::CommentRequested { ids },
            ControllerEffect::MenusChanged,
        ]
    }

    /// The panel's scope changed: `""` for the page, else a block id.
    pub fn comment_scope_changed(&mut self, scope: &str) -> Vec<ControllerEffect> {
        let ids = if scope.is_empty() {
            Vec::new()
        } else {
            vec![scope.to_string()]
        };
        self.open_comments(Some(scope.to_string()), ids)
    }

    /// The comment panel was closed.
    pub fn comment_closed(&mut self) -> Vec<ControllerEffect> {
        self.comment_scope = None;
        vec![ControllerEffect::MenusChanged]
    }

    /// A reply or a new thread. `parent_id` empty starts a thread; `block_id` empty is a page-level comment.
    pub fn comment_submit(
        &mut self,
        block_id: &str,
        parent_id: &str,
        body: &str,
    ) -> Vec<ControllerEffect> {
        let body = body.trim();
        if body.is_empty() {
            return error("A comment needs some text");
        }
        vec![ControllerEffect::Comment {
            request: CommentRequest::Submit {
                block_id: block_id.to_string(),
                parent_id: (!parent_id.is_empty()).then(|| parent_id.to_string()),
                body: body.to_string(),
            },
        }]
    }

    pub fn comment_resolve(&mut self, id: &str) -> Vec<ControllerEffect> {
        vec![ControllerEffect::Comment {
            request: CommentRequest::Resolve { id: id.to_string() },
        }]
    }

    pub fn comment_reopen(&mut self, id: &str) -> Vec<ControllerEffect> {
        vec![ControllerEffect::Comment {
            request: CommentRequest::Reopen { id: id.to_string() },
        }]
    }

    /// The panel's "Show": focuses the block a comment is anchored to.
    pub fn comment_jump(&mut self, block_id: &str) -> Vec<ControllerEffect> {
        if self.index_of(block_id).is_none() {
            return Vec::new();
        }
        self.land(block_id, 0, 0, Vec::new())
    }

    /// An inspector field changed. `key` is the field key. `raw` is the new value as text: the JSON text for a JSON
    /// field, the typed text for the others (booleans "true" or "false", tags comma-separated). The editor converts it
    /// by the field's kind.
    pub fn inspector_changed(&mut self, key: &str, raw: &str) -> Vec<ControllerEffect> {
        let Some(block) = self.focus_block() else {
            return Vec::new();
        };
        let result = match key {
            "visibility" => self.doc.set_access(
                &block.id,
                BlockAccess {
                    visibility: if raw.is_empty() || raw == "everyone" {
                        None
                    } else {
                        Some(raw.to_string())
                    },
                    allowed_roles: block.access.allowed_roles.clone(),
                    required_permission: block.access.required_permission.clone(),
                },
            ),
            "allowedRoles" => self.doc.set_access(
                &block.id,
                BlockAccess {
                    visibility: block.access.visibility.clone(),
                    allowed_roles: parse_tags(raw),
                    required_permission: block.access.required_permission.clone(),
                },
            ),
            _ => {
                let specs = self
                    .fields
                    .get(&block.block_type)
                    .cloned()
                    .unwrap_or_default();
                let Some(spec) = specs.iter().find(|s| s.key == key) else {
                    return error(format!("No inspector field '{key}' on this block"));
                };
                match value_for(spec.kind, raw) {
                    Ok(value) => {
                        let value = bounded(spec, value);
                        // A number that bounds some `values` entries holds them to its new value, in the same change.
                        let mut writes = vec![(key.to_string(), value.clone())];
                        if let Some(bound) = value.as_f64() {
                            writes.extend(clamp_to_prop(&block, &specs, key, bound as i64));
                        }
                        self.doc.set_props(&block.id, &writes)
                    }
                    Err(message) => return error(message),
                }
            }
        };
        match result {
            Ok(()) => {
                let eff = self.after_change();
                self.refocus(eff)
            }
            Err(err) => error(err),
        }
    }

    /// The Add button of a list field of the focused block: appends a row.
    pub fn list_add(&mut self, key: &str) -> Vec<ControllerEffect> {
        self.list_edit(key, ListEdit::Add)
    }

    /// The remove button of row `row` of a list field of the focused block.
    pub fn list_remove(&mut self, key: &str, row: usize) -> Vec<ControllerEffect> {
        self.list_edit(key, ListEdit::Remove(row))
    }

    /// The up (`delta` -1) or down (1) button of row `row` of a list field of the focused block.
    pub fn list_move(&mut self, key: &str, row: usize, delta: isize) -> Vec<ControllerEffect> {
        self.list_edit(key, ListEdit::Move { row, delta })
    }

    /// A text item field of row `row` of a list field of the focused block changed. `raw` is the new text.
    pub fn list_set(
        &mut self,
        key: &str,
        row: usize,
        field: &str,
        raw: &str,
    ) -> Vec<ControllerEffect> {
        self.list_edit(key, ListEdit::Set { row, field, raw })
    }

    /// One stepper of a `values` item field of row `row`: the entry at axis `slot` moves by `delta`, held to its bounds.
    pub fn list_step(
        &mut self,
        key: &str,
        row: usize,
        field: &str,
        slot: usize,
        delta: i64,
    ) -> Vec<ControllerEffect> {
        self.list_edit(
            key,
            ListEdit::Step {
                row,
                field,
                slot,
                delta,
            },
        )
    }

    /// Applies one edit of a list field of the focused block as one change: the list, and any `values` fields of other
    /// lists that line up with it.
    fn list_edit(&mut self, key: &str, edit: ListEdit) -> Vec<ControllerEffect> {
        let Some(block) = self.focus_block() else {
            return Vec::new();
        };
        let specs = self
            .fields
            .get(&block.block_type)
            .cloned()
            .unwrap_or_default();
        let Some(spec) = specs
            .iter()
            .find(|s| s.key == key && s.kind == FieldKind::List)
        else {
            return error(format!("No list field '{key}' on this block"));
        };
        match list_writes(&block, &specs, spec, edit) {
            Ok(writes) if writes.is_empty() => Vec::new(),
            Ok(writes) => match self.doc.set_props(&block.id, &writes) {
                Ok(()) => {
                    let eff = self.after_change();
                    self.refocus(eff)
                }
                Err(err) => error(err),
            },
            Err(message) => error(message),
        }
    }

    /// Undo of the local user's own changes.
    pub fn undo(&mut self) -> Vec<ControllerEffect> {
        self.doc.undo();
        let eff = self.after_change();
        self.refocus(eff)
    }

    /// Redo of the local user's own changes.
    pub fn redo(&mut self) -> Vec<ControllerEffect> {
        self.doc.redo();
        let eff = self.after_change();
        self.refocus(eff)
    }

    // ----- Block operations shared by keys, toolbar and menus -----

    /// Applies a markdown shortcut to a paragraph whose text is exactly the marker.
    fn apply_shortcut(&mut self, block: &BlockRow, kind: Shortcut) -> Vec<ControllerEffect> {
        if let Some(field) = &block.inline_field
            && let Err(err) = self.doc.replace_text(&block.id, field, &self.locale, "")
        {
            return error(err);
        }
        let same = |r: Result<(), rimelight_content::Error>| r.map(|()| block.id.clone());
        let result = match kind {
            Shortcut::Section => same(self.doc.turn_into(&block.id, SECTION)),
            Shortcut::Divider => same(self.doc.turn_into(&block.id, DIVIDER)),
            Shortcut::Code => same(self.doc.turn_into(&block.id, CODE)),
            Shortcut::Quote => same(self.doc.turn_into(&block.id, QUOTE)),
            Shortcut::UnorderedList => self.wrap_in_list(block, UNORDERED_LIST),
            Shortcut::OrderedList => self.wrap_in_list(block, ORDERED_LIST),
        };
        match result {
            Ok(target) => {
                let eff = self.after_change();
                self.land(&target, 0, 0, eff)
            }
            Err(err) => error(err),
        }
    }

    /// Makes `block` a list item of a list of `list_type` and returns the item to put the caret in. Inside a list already,
    /// the block becomes an item of that list. Elsewhere a new list takes the block's place: a paragraph cannot sit
    /// inside a list, so the list's first (initial) item receives the block's text and the block is removed.
    fn wrap_in_list(
        &mut self,
        block: &BlockRow,
        list_type: &str,
    ) -> Result<String, rimelight_content::Error> {
        let in_list = block
            .parent
            .as_deref()
            .and_then(|p| self.rows.iter().find(|r| r.id == p))
            .is_some_and(|p| LIST_TYPES.contains(&p.block_type.as_str()));
        if in_list {
            self.doc.turn_into(&block.id, LIST_ITEM)?;
            return Ok(block.id.clone());
        }
        let text = block
            .inline_field
            .as_deref()
            .map(|field| self.doc.text(&block.id, field, &self.locale).plain)
            .unwrap_or_default();
        let list = self
            .doc
            .insert_block(block.parent.as_deref(), Some(&block.id), list_type)?;
        let item = self
            .doc
            .rows(&self.locale)
            .into_iter()
            .find(|r| r.parent.as_deref() == Some(list.as_str()) && r.block_type == LIST_ITEM)
            .map(|r| r.id)
            .ok_or_else(|| rimelight_content::Error::NotFound(format!("list item of {list}")))?;
        if !text.is_empty() {
            self.doc
                .replace_text(&item, "content", &self.locale, &text)?;
        }
        self.doc.delete_blocks(std::slice::from_ref(&block.id))?;
        Ok(item)
    }

    fn insert_after(&mut self, block: &BlockRow, block_type: &str) -> Vec<ControllerEffect> {
        match self
            .doc
            .insert_block(block.parent.as_deref(), Some(&block.id), block_type)
        {
            Ok(new_id) => {
                let eff = self.after_change();
                self.land(&new_id, 0, 0, eff)
            }
            Err(err) => error(err),
        }
    }

    /// Types `ch` at the caret (replacing a selection), then runs the same rules as a typed key. Used by the toolbar.
    fn type_at_caret(&mut self, ch: &str) -> Vec<ControllerEffect> {
        let Some((block, anchor, head)) = self.focus_with_caret() else {
            return Vec::new();
        };
        let Some(field) = block.inline_field.clone() else {
            return Vec::new();
        };
        let (lo, hi) = (anchor.min(head), anchor.max(head));
        let text = self.plain(&block.id, &field);
        let removed = without(&text, lo..hi);
        let mut typed = removed.clone();
        typed.insert_str(lo, ch);
        let caret = lo + ch.len();
        let Some(row) = self.index_of(&block.id) else {
            return Vec::new();
        };
        self.focus = Some(Focus {
            id: block.id.clone(),
            anchor: caret,
            head: caret,
        });
        let mut out = self.text_edited(row, &typed);
        out.insert(0, ControllerEffect::RowsChanged);
        out
    }

    fn apply_mark(
        &mut self,
        block: &BlockRow,
        anchor: usize,
        head: usize,
        range: Range<usize>,
        mark: MarkKind,
    ) -> Vec<ControllerEffect> {
        let Some(field) = block.inline_field.clone() else {
            return Vec::new();
        };
        if range.is_empty() {
            return Vec::new();
        }
        match self
            .doc
            .toggle_mark(&block.id, &field, &self.locale, range, mark)
        {
            Ok(()) => {
                let eff = self.after_change();
                self.land(&block.id, anchor, head, eff)
            }
            Err(err) => error(err),
        }
    }

    /// Moves a block up or down among its siblings, keeping the caret.
    fn move_block(&mut self, id: &str, up: bool, anchor: usize, head: usize) -> KeyResult {
        let result = if up {
            self.doc.move_up(id)
        } else {
            self.doc.move_down(id)
        };
        match result {
            Ok(()) => {
                let eff = self.after_change();
                KeyResult::done(self.land(id, anchor, head, eff))
            }
            Err(err) => KeyResult::done(error(err)),
        }
    }

    /// Moves every selected block one step, in display order (the last one first when moving down).
    fn move_selection(&mut self, up: bool) -> Vec<ControllerEffect> {
        let mut ids = self.selection_in_order();
        if !up {
            ids.reverse();
        }
        for id in &ids {
            let result = if up {
                self.doc.move_up(id)
            } else {
                self.doc.move_down(id)
            };
            if let Err(err) = result {
                let mut eff = self.after_change();
                eff.extend(error(err));
                return eff;
            }
        }
        self.after_change()
    }

    fn duplicate_selection(&mut self) -> Vec<ControllerEffect> {
        let ids = self.selection_in_order();
        let mut copies = Vec::new();
        for id in &ids {
            match self.doc.duplicate(id) {
                Ok(new_id) => copies.push(new_id),
                Err(err) => return error(err),
            }
        }
        self.selection = copies;
        self.after_change()
    }

    /// Deletes the selected blocks. The focus goes to the block that now sits where the first one was.
    fn delete_selection(&mut self) -> Vec<ControllerEffect> {
        let ids = self.selection_in_order();
        let first = ids.first().and_then(|id| self.index_of(id)).unwrap_or(0);
        self.selection.clear();
        if let Err(err) = self.doc.delete_blocks(&ids) {
            return error(err);
        }
        let mut eff = self.after_change();
        if let Some(block) = self
            .rows
            .get(first.min(self.rows.len().saturating_sub(1)))
            .cloned()
        {
            eff = self.land(&block.id, 0, 0, eff);
        } else {
            self.focus = None;
        }
        eff
    }

    // ----- Helpers -----

    /// After a document change: the rows are read again and the room is told.
    fn after_change(&mut self) -> Vec<ControllerEffect> {
        self.rows = self.doc.rows(&self.locale);
        let mut eff = vec![ControllerEffect::RowsChanged, ControllerEffect::SyncNeeded];
        eff.extend(self.unresolved_drive_effect());
        eff
    }

    /// Moves the focus to a block at a caret, and tells the app.
    fn land(
        &mut self,
        id: &str,
        anchor: usize,
        head: usize,
        mut eff: Vec<ControllerEffect>,
    ) -> Vec<ControllerEffect> {
        self.focus = Some(Focus {
            id: id.to_string(),
            anchor,
            head,
        });
        if let Some(row) = self.index_of(id) {
            eff.push(ControllerEffect::Focus { row, anchor, head });
        }
        eff
    }

    /// Puts the focus back on the focused block after a change that kept it, clamping the caret to the text.
    fn refocus(&mut self, mut eff: Vec<ControllerEffect>) -> Vec<ControllerEffect> {
        let Some(focus) = self.focus.clone() else {
            return eff;
        };
        let Some(row) = self.index_of(&focus.id) else {
            self.focus = None;
            return eff;
        };
        let text = self.rows[row]
            .inline_field
            .clone()
            .map(|f| self.plain(&focus.id, &f))
            .unwrap_or_default();
        let anchor = clamp(&text, focus.anchor);
        let head = clamp(&text, focus.head);
        self.focus = Some(Focus {
            id: focus.id,
            anchor,
            head,
        });
        eff.push(ControllerEffect::Focus { row, anchor, head });
        eff
    }

    fn index_of(&self, id: &str) -> Option<usize> {
        self.rows.iter().position(|r| r.id == id)
    }

    fn block_by_id(&self, id: &str) -> Option<BlockRow> {
        self.rows.iter().find(|r| r.id == id).cloned()
    }

    fn parent_of(&self, id: &str) -> Option<String> {
        self.rows
            .iter()
            .find(|r| r.id == id)
            .and_then(|r| r.parent.clone())
    }

    fn open_comment_count(&self, id: &str) -> usize {
        self.comments
            .iter()
            .filter(|c| c.block_id == id && c.parent_id.is_none() && !c.resolved)
            .count()
    }

    fn plain(&self, id: &str, field: &str) -> String {
        self.doc.text(id, field, &self.locale).plain
    }

    /// The caret of a block: the focus when it is on that block, otherwise the start.
    fn caret_in(&self, id: &str) -> (usize, usize) {
        match &self.focus {
            Some(f) if f.id == id => (f.anchor, f.head),
            _ => (0, 0),
        }
    }

    /// The focused block (or the first selected block) with its caret.
    fn focus_with_caret(&self) -> Option<(BlockRow, usize, usize)> {
        if let Some(focus) = &self.focus
            && let Some(block) = self.block_by_id(&focus.id)
        {
            return Some((block, focus.anchor, focus.head));
        }
        let block = self.focus_block()?;
        Some((block, 0, 0))
    }

    /// The focused block, or the first selected block.
    fn focus_block(&self) -> Option<BlockRow> {
        if let Some(focus) = &self.focus
            && let Some(block) = self.block_by_id(&focus.id)
        {
            return Some(block);
        }
        self.selection_in_order()
            .first()
            .and_then(|id| self.block_by_id(id))
    }

    fn selection_in_order(&self) -> Vec<String> {
        self.rows
            .iter()
            .filter(|r| self.selection.contains(&r.id))
            .map(|r| r.id.clone())
            .collect()
    }

    /// Whether the caret is on the first and on the last visual line of the block's text, from the layout (soft-wrapped
    /// lines count). A block without text has one line.
    fn edges(&self, block: &BlockRow, text: &str, head: usize) -> (bool, bool) {
        if block.inline_field.is_none() {
            return (true, true);
        }
        line_edges(
            text,
            font_size(&block.block_type, block.heading_level),
            self.layout_width,
            clamp(text, head),
        )
    }
}

/// One comment as a panel row.
fn comment_row(c: &CommentView, depth: usize) -> CommentRow {
    CommentRow {
        id: c.id.clone(),
        block_id: c.block_id.clone(),
        depth,
        author: c.author.clone(),
        body: c.body.clone(),
        created: c.created_at.clone(),
        resolved: c.resolved,
    }
}

/// The name of a locale for the switcher.
fn locale_label(code: &str) -> String {
    OFFERED_LOCALES
        .iter()
        .find(|(c, _)| *c == code)
        .map_or_else(|| code.to_string(), |(_, label)| label.to_string())
}

/// The inspector's display text of one prop value.
fn display_value(value: Option<&Value>, kind: FieldKind) -> String {
    if matches!(kind, FieldKind::List | FieldKind::Values) {
        // Rows are shown from their own cells, not as text.
        return String::new();
    }
    match value {
        None | Some(Value::Null) => String::new(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Bool(b)) => b.to_string(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Array(items)) if kind == FieldKind::Tags => items
            .iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect::<Vec<_>>()
            .join(", "),
        Some(other) if kind == FieldKind::Json => {
            serde_json::to_string_pretty(other).unwrap_or_default()
        }
        Some(other) => other.to_string(),
    }
}

/// Comma-separated text as a list of non-empty tags.
fn parse_tags(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// The JSON value of an inspector field's text, by the field's kind.
fn value_for(kind: FieldKind, raw: &str) -> Result<Value, String> {
    match kind {
        FieldKind::Boolean => Ok(Value::Bool(raw == "true")),
        FieldKind::Number => raw
            .trim()
            .parse::<f64>()
            .ok()
            .and_then(serde_json::Number::from_f64)
            .map(Value::Number)
            .ok_or_else(|| format!("'{raw}' is not a number")),
        FieldKind::Tags => Ok(Value::Array(
            parse_tags(raw).into_iter().map(Value::String).collect(),
        )),
        FieldKind::Json => serde_json::from_str(raw).map_err(|e| format!("Not valid JSON: {e}")),
        FieldKind::List | FieldKind::Values => Err("Rows are edited one by one".to_string()),
        FieldKind::Text
        | FieldKind::TextArea
        | FieldKind::Select
        | FieldKind::Url
        | FieldKind::Media => Ok(Value::String(raw.to_string())),
    }
}

/// The rows of the list prop `key`, as plain JSON. Empty when the prop is absent or not an array.
fn list_items(block: &BlockRow, key: &str) -> Vec<Value> {
    block
        .props
        .get(key)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}

/// The upper bound of a `values` field's entries: the number in the prop named by `max_prop`. Unbounded when that prop
/// is missing.
fn values_max(block: &BlockRow, field: &FieldSpec) -> i64 {
    match &field.max_prop {
        Some(prop) => block
            .props
            .get(prop)
            .and_then(Value::as_f64)
            .map_or(i64::MAX, |v| v as i64),
        None => field.max.unwrap_or(i64::MAX),
    }
}

/// A number field's value, held to its registry bounds (`min`, `max`). Other values pass unchanged.
fn bounded(spec: &FieldSpec, value: Value) -> Value {
    if spec.kind != FieldKind::Number || (spec.min.is_none() && spec.max.is_none()) {
        return value;
    }
    let Some(n) = value.as_f64() else {
        return value;
    };
    let lo = spec.min.map_or(f64::MIN, |m| m as f64);
    let hi = spec.max.map_or(f64::MAX, |m| m as f64);
    serde_json::Number::from_f64(n.clamp(lo, hi)).map_or(value, Value::Number)
}

/// The writes that hold every `values` entry of the list rows of `specs` to 0..=`bound`, where the entries' bound is
/// the prop `prop`. Only lists that have such a field are written.
fn clamp_to_prop(
    block: &BlockRow,
    specs: &[FieldSpec],
    prop: &str,
    bound: i64,
) -> Vec<(String, Value)> {
    let mut writes = Vec::new();
    for list in specs.iter().filter(|s| s.kind == FieldKind::List) {
        let fields: Vec<&FieldSpec> = list
            .item_fields
            .iter()
            .filter(|f| f.kind == FieldKind::Values && f.max_prop.as_deref() == Some(prop))
            .collect();
        if fields.is_empty() {
            continue;
        }
        let mut rows = list_items(block, &list.key);
        for row in rows.iter_mut() {
            let Some(obj) = row.as_object_mut() else {
                continue;
            };
            for field in &fields {
                let clamped: Option<Vec<Value>> = obj
                    .get(&field.key)
                    .and_then(Value::as_array)
                    .map(|entries| {
                        entries
                            .iter()
                            .map(|e| Value::from(entry_number(e).clamp(0, bound.max(0))))
                            .collect()
                    });
                if let Some(clamped) = clamped {
                    obj.insert(field.key.clone(), Value::Array(clamped));
                }
            }
        }
        writes.push((list.key.clone(), Value::Array(rows)));
    }
    writes
}

/// One `values` entry as an integer (0 when it is not a number).
fn entry_number(entry: &Value) -> i64 {
    entry.as_f64().map_or(0, |v| v as i64)
}

/// How an edit of an axis row (a row of a list that `values` fields line up with) moves the entries of those fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AxisEdit {
    /// A row was inserted at this index; its entry is 0.
    Insert(usize),
    /// The row at this index was removed.
    Remove(usize),
    /// The rows at these two indices swapped.
    Swap(usize, usize),
}

/// The entries of one `values` field after an axis edit: moved as the rows moved, padded or cut to `axes_len`, and
/// held to 0..=`max`.
fn reconcile_entries(entries: &[Value], edit: AxisEdit, axes_len: usize, max: i64) -> Vec<Value> {
    let mut nums: Vec<i64> = entries.iter().map(entry_number).collect();
    match edit {
        AxisEdit::Insert(at) => {
            nums.resize(nums.len().max(at), 0);
            nums.insert(at, 0);
        }
        AxisEdit::Remove(at) => {
            if at < nums.len() {
                nums.remove(at);
            }
        }
        AxisEdit::Swap(a, b) => {
            if a < nums.len() && b < nums.len() {
                nums.swap(a, b);
            }
        }
    }
    nums.resize(axes_len, 0);
    nums.into_iter()
        .map(|n| Value::from(n.clamp(0, max.max(0))))
        .collect()
}

/// One edit of a list field, by row index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ListEdit<'a> {
    Add,
    Remove(usize),
    /// Swaps the row with the one `delta` rows away (-1 up, 1 down). A move past either end changes nothing.
    Move {
        row: usize,
        delta: isize,
    },
    /// Sets one item field of a row from its text.
    Set {
        row: usize,
        field: &'a str,
        raw: &'a str,
    },
    /// Moves one entry of a `values` item field, the entry at `slot` (an axis index), by `delta`.
    Step {
        row: usize,
        field: &'a str,
        slot: usize,
        delta: i64,
    },
}

/// The item field `key` of a list field.
fn item_field<'a>(spec: &'a FieldSpec, key: &str) -> Result<&'a FieldSpec, String> {
    spec.item_fields
        .iter()
        .find(|f| f.key == key)
        .ok_or_else(|| format!("No field '{key}' in {}", spec.label))
}

/// A new row of a list field: text and tags empty, each `values` field zero for every axis of its sibling list.
fn new_row(block: &BlockRow, spec: &FieldSpec) -> Value {
    let mut row = Map::new();
    for field in &spec.item_fields {
        let value = match field.kind {
            FieldKind::Values => {
                let axes = field
                    .of
                    .as_deref()
                    .map_or(0, |of| list_items(block, of).len());
                Value::Array(vec![Value::from(0); axes])
            }
            FieldKind::Tags => Value::Array(Vec::new()),
            _ => Value::String(String::new()),
        };
        row.insert(field.key.clone(), value);
    }
    Value::Object(row)
}

/// The writes of one list edit: the edited list, and every list whose `values` fields line up with it (for an axis
/// edit). Empty when the edit changes nothing (a move past either end). Errors name what is not allowed.
fn list_writes(
    block: &BlockRow,
    specs: &[FieldSpec],
    spec: &FieldSpec,
    edit: ListEdit,
) -> Result<Vec<(String, Value)>, String> {
    let mut items = list_items(block, &spec.key);
    let count = items.len();
    let axis = match edit {
        ListEdit::Add => {
            if spec.max.is_some_and(|max| count as i64 >= max) {
                return Err(format!(
                    "{} takes at most {} rows",
                    spec.label,
                    spec.max.unwrap_or_default()
                ));
            }
            items.push(new_row(block, spec));
            Some(AxisEdit::Insert(count))
        }
        ListEdit::Remove(row) => {
            if row >= count {
                return Err("No such row".to_string());
            }
            if spec.min.is_some_and(|min| count as i64 <= min) {
                return Err(format!(
                    "{} needs at least {} rows",
                    spec.label,
                    spec.min.unwrap_or_default()
                ));
            }
            items.remove(row);
            Some(AxisEdit::Remove(row))
        }
        ListEdit::Move { row, delta } => {
            if row >= count {
                return Err("No such row".to_string());
            }
            let Some(to) = row.checked_add_signed(delta).filter(|to| *to < count) else {
                return Ok(Vec::new());
            };
            items.swap(row, to);
            Some(AxisEdit::Swap(row, to))
        }
        ListEdit::Set { row, field, raw } => {
            let target = item_field(spec, field)?;
            if target.kind == FieldKind::Values {
                return Err("Values change with their steppers".to_string());
            }
            let value = value_for(target.kind, raw)?;
            let item = items.get_mut(row).ok_or("No such row")?;
            if let Some(obj) = item.as_object_mut() {
                obj.insert(field.to_string(), value);
            }
            None
        }
        ListEdit::Step {
            row,
            field,
            slot,
            delta,
        } => {
            let target = item_field(spec, field)?;
            if target.kind != FieldKind::Values {
                return Err(format!("'{field}' is not a values field"));
            }
            let max = values_max(block, target);
            let item = items.get_mut(row).ok_or("No such row")?;
            let entries = item
                .get_mut(field)
                .and_then(Value::as_array_mut)
                .ok_or_else(|| format!("No values in '{field}'"))?;
            let current = entries.get(slot).ok_or("No such axis")?;
            let next = (entry_number(current) + delta).clamp(0, max.max(0));
            entries[slot] = Value::from(next);
            None
        }
    };

    let mut writes = vec![(spec.key.clone(), Value::Array(items.clone()))];
    if let Some(axis) = axis {
        let axes_len = items.len();
        for list in specs.iter().filter(|s| s.kind == FieldKind::List) {
            let fields: Vec<&FieldSpec> = list
                .item_fields
                .iter()
                .filter(|f| {
                    f.kind == FieldKind::Values && f.of.as_deref() == Some(spec.key.as_str())
                })
                .collect();
            if fields.is_empty() {
                continue;
            }
            let mut rows = list_items(block, &list.key);
            for row in rows.iter_mut() {
                let Some(obj) = row.as_object_mut() else {
                    continue;
                };
                for field in &fields {
                    let entries: Vec<Value> = obj
                        .get(&field.key)
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_default();
                    let reconciled =
                        reconcile_entries(&entries, axis, axes_len, values_max(block, field));
                    obj.insert(field.key.clone(), Value::Array(reconciled));
                }
            }
            writes.push((list.key.clone(), Value::Array(rows)));
        }
    }
    Ok(writes)
}
