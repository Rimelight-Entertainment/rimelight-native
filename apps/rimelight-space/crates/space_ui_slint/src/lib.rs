//! The Slint types compiled from `crates/space_ui/ui/main.slint` (decision 0013). `space_ui` re-exports them, so
//! the rest of the code keeps using `space_ui`'s paths. Editing Rust code in `space_ui` does not rebuild this.

// Slint's generated code contains unsafe vtable statics. Only this module may allow it.
#[allow(unsafe_code)]
mod generated {
    slint::include_modules!();
}

pub use generated::*;

pub mod clipboard;

// Company area window glue (ST5.2, rimelight-rs `rimelight_ui_kit` pattern): `wire_company!` implements the company pages'
// window traits (`space_area_company`) for the generated `AppWindow`, and emits the `company_glue` helpers. It is expanded
// here, in the crate that defines `AppWindow` (a trait impl for a generated type must live in the crate that generates it).
space_area_company::wire_company!(
    AppWindow,
    PageLoadState,
    TableColumn,
    TableDataRow,
    SelectNav,
    SelectItem,
    EmployeesTable,
    EmployeeRow,
    TeamsTable,
    TreeItem,
    TeamRow,
    TeamView,
    DeptsTable,
    DeptView,
    LocationsState,
    ProfileView,
    ProfileDraft,
    PersonLink,
);

// Management area window glue (ST5.2): the project settings and members pages (`space_area_management`).
space_area_management::wire_management!(
    AppWindow,
    PageLoadState,
    ProjectSettingsState,
    ProjectMembersState,
    MemberRow,
    SelectItem
);

// Admin area window glue (SP.3e): Users, Organisation, Roles and Types & tags (`space_area_admin`).
space_area_admin::wire_admin!(
    AppWindow,
    PageLoadState,
    SelectItem,
    TableColumn,
    TableDataRow,
    CalendarGridDay,
    AdminRow,
    AdminOrgState,
    AdminUsersState,
    AdminRolesState,
    AdminTypesTagsState,
    TypeRow,
    AreaRow,
    AdminMailTeamPick,
    AdminMailState,
);

// Home > Tasks window glue (`/home/tasks`): the shared Tasks page (`packages/tasks_ui`). `tasks_glue::TodosPage` is built per session by
// space_ui's app shell.
tasks_ui::wire_tasks!(AppWindow, TodosState, TodoRow, TodoTab);

// Home > Notebook window glue (`/home/notebook`, `/home/notebook/:id`): the shared Notes and Notebooks pages
// (`packages/notebook_ui`). `notes_glue::NotesPage` and `notebooks_glue::NotebooksPage` are built per session by space_ui's app shell.
notebook_ui::wire_notes!(AppWindow, NotesState, NoteCard);
notebook_ui::wire_notebooks!(
    AppWindow,
    NotebooksState,
    NotebookEntryRow,
    PageLoadState,
    TableColumn,
    TableDataRow
);

// Home > Mail window glue (`/mail`): the shared Mail page's rows, state and events (`packages/mail_ui`, through space_area_home).
space_area_home::wire_mail!(
    AppWindow,
    MailState,
    MailInboxRow,
    MailFolderRow,
    MailThreadRow,
    MailAttachmentRow,
    MailMessageRow,
    MailComposeData,
    MailLabelRow,
    SelectItem,
    MailContactRow,
    MailInviteData,
    MailEventDraft,
);

// Home area window glue: the Dashboard's Assigned to me and Recent canvases cards (`space_area_home`).
space_area_home::wire_home!(
    AppWindow,
    PageLoadState,
    HomeState,
    TableColumn,
    TableDataRow,
);

// Projects area window glue: Create project, Overview, Issues, New issue, New sprint and the Issue page (`space_area_projects`).
space_area_projects::wire_projects!(
    AppWindow,
    PageLoadState,
    SelectItem,
    MultiOption,
    CalendarGridDay,
    BoardChip,
    BoardItem,
    BoardLane,
    OverviewCountRow,
    OverviewAreaRow,
    AreaChip,
    IssueDetailView,
    IssueRef,
    LinkRow,
    CommentRow,
    WorkRow,
    AttachmentRow,
    AttachmentItem,
    ImageViewerItem,
    TableColumn,
    TableDataRow,
    crate::clipboard::write_link,
);

// Canvas area window glue: the canvas page, its pop-out window and the canvas lists (`canvas_ui`).
canvas_ui::wire_canvas!(
    AppWindow,
    CanvasPopout,
    PageLoadState,
    CanvasState,
    CanvasItemView,
    CanvasGuide,
    CanvasMenuPanel,
    CanvasMenuRow,
    CanvasHierarchyRow,
    CanvasPeer,
    CanvasPeerBox,
    CanvasVideoControl,
    CanvasAssetRow,
    CanvasWindowItem,
    CanvasListState,
    TableColumn,
    TableDataRow,
    SelectItem,
    AvatarItem,
);
// The sharing parts of the canvas list (Share, Move to project): Space places them; Personal does not.
canvas_ui::wire_canvas_sharing!(AppWindow, CanvasListState, SelectItem);

// Content area window glue (CMS.6): the content pages (space_area_content).
space_area_content::wire_content!(
    AppWindow,
    PageLoadState,
    ContentHomeState,
    ContentPageState,
    ContentCollectionsState,
    ContentReviewsState,
    TableDataRow,
    ListRowItem,
    MultiOption,
    ChoiceItem,
    SelectItem,
    PageHeaderItem,
    CollectionRowItem,
    FieldRowItem,
    ReviewRowItem,
    PropertyItem,
    Icons,
    IconOption,
    ContentListRow,
    crate::clipboard::write_link
);
space_area_content::wire_game_content!(
    AppWindow,
    GameContentState,
    GameFieldItem,
    GameRoleItem,
    GamePreviewItem,
    DataGridColumn,
    DataGridRow,
    DataGridCell,
    TableDataRow,
    crate::clipboard::write_link
);
space_area_content::wire_game_releases!(
    AppWindow,
    GameReleasesState,
    ReleaseChangeItem,
    PatchTextItem,
    GameSuggestionsState,
    GameSharedState,
    TableDataRow
);

/// The shared block editor (CMS.5, rimelight-rs `rimelight_editor`) on the generated `AppWindow` and its `EditorBridge` global:
/// `bind_block_editor` (the page's controller and host callback) and `BlockEditorBinding` (`refresh`, `set_remote_cursors`,
/// `swap_controller`).
pub mod block_editor {
    use crate::{
        AppWindow, ChartPalette, CommentItem, EditorBridge, EditorListRow, EditorLocaleItem,
        EditorRow, EmojiItem, InsertItem, InspectorField, KeyOutcome, ListCell, MentionItem,
        PresenceItem, RadarSeries, RemoteCaret,
    };
    rimelight_editor::wire_block_editor!(
        AppWindow,
        EditorBridge,
        EditorRow,
        RemoteCaret,
        InsertItem,
        MentionItem,
        InspectorField,
        KeyOutcome,
        EmojiItem,
        EditorLocaleItem,
        CommentItem,
        PresenceItem,
        EditorListRow,
        ListCell,
        RadarSeries,
        ChartPalette
    );
}
