//! The story and variant registry for the component gallery (S2). Plain Rust, no Slint types, so its tests run without a
//! window.
//!
//! The built-in stories are [`STORIES`]. Most are written here: each is one Slint component in `ui/stories.slint`,
//! `ui/component-stories.slint` or `ui/shell-stories.slint`. The components generated from the design spec (Button, Link, Badge, Kbd, Avatar,
//! Separator, Skeleton, Spinner, Progress, Meter, Label, Tooltip and more): their entries name the story id
//! and the data comes from `rimelight_design::stories_data`, with the markup in `rimelight_design`'s `ui/generated/stories`.
//! `ui/gallery.slint` shows story N when `GalleryWindow.story` equals its index in [`STORIES`]. Keep the two orders equal:
//! the registry test in `harness.rs` and the coverage test in `tests/catalogue.rs` check it.
//!
//! An app adds its own stories from a folder (`--stories <dir>`): [`load_app_stories`] reads `<dir>/stories.txt`. They
//! follow the built-in stories in the selection order, so app story N is at index `STORIES.len() + N`. The app's Slint
//! side is described in the crate docs (`lib.rs`).
//!
//! Story ids are `section/name`, and a variant is `section/name#variant`, for example `foundations/typography#weights`.

use std::sync::LazyLock;

use rimelight_design::stories_data as generated;
pub use rimelight_design::stories_data::AfterRender;

use std::path::Path;

/// The sidebar groups, in order. `Overview`, `Foundations` and `Components` are the library routes both galleries share
/// (`rimelight_design::stories_data::ROUTES`); `Templates` and `Shell` hold the native-only stories of `rimelight_shell`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Section {
    Overview,
    Foundations,
    Components,
    Templates,
    Shell,
}

impl Section {
    pub const ALL: [Section; 5] = [
        Section::Overview,
        Section::Foundations,
        Section::Components,
        Section::Templates,
        Section::Shell,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Section::Overview => "Overview",
            Section::Foundations => "Foundations",
            Section::Components => "Components",
            Section::Templates => "Templates",
            Section::Shell => "Shell",
        }
    }

    /// The id prefix of the section (`foundations`, ...).
    pub fn slug(self) -> &'static str {
        match self {
            Section::Overview => "overview",
            Section::Foundations => "foundations",
            Section::Components => "components",
            Section::Templates => "templates",
            Section::Shell => "shell",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Variant {
    pub name: &'static str,
    pub after_render: AfterRender,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Story {
    /// `section/name`, unique.
    pub id: &'static str,
    pub title: &'static str,
    pub section: Section,
    /// The first variant is the default. Never empty.
    pub variants: &'static [Variant],
}

const DEFAULT: Variant = Variant {
    name: "default",
    after_render: AfterRender::None,
};

/// One entry of the built-in order: a story written in this file, or a story of the design system's generated data
/// (`rimelight_design::stories_data`), by its id.
#[derive(Clone, Copy, Debug)]
enum Entry {
    Own(Story),
    Generated(&'static str),
}

/// Every built-in story. The first [`ORDER`]`.len()` are the stories with markup, in the order of the Slint
/// `if root.story == N` chain in `ui/gallery.slint`. They are followed by one empty page for every library route that has
/// no story yet ([`placeholder_story`]), so the native gallery lists every route the web gallery lists.
pub static STORIES: LazyLock<Vec<Story>> = LazyLock::new(|| {
    let mut stories: Vec<Story> = ORDER
        .iter()
        .map(|entry| match *entry {
            Entry::Own(story) => story,
            Entry::Generated(id) => generated_story(id),
        })
        .collect();
    for route in generated::ROUTES {
        if !stories.iter().any(|story| story.id == route.id) {
            stories.push(placeholder_story(route));
        }
    }
    // A library page carries the route's title, so the sidebar reads the same as the web gallery's.
    for story in &mut stories {
        if let Some(route) = generated::ROUTES.iter().find(|route| route.id == story.id) {
            story.title = route.title;
        }
    }
    stories
});

/// How many built-in stories have markup (the branches of the Slint chain).
pub fn markup_count() -> usize {
    ORDER.len()
}

/// The page of a library route that has no story yet: no markup, one default variant.
fn placeholder_story(route: &generated::Route) -> Story {
    Story {
        id: route.id,
        title: route.title,
        section: match route.section {
            "overview" => Section::Overview,
            "foundations" => Section::Foundations,
            _ => Section::Components,
        },
        variants: &[DEFAULT],
    }
}

/// The registry entry of a generated story: its id, title and variants come from the design data. Every generated story
/// is a component story. Panics when the design data has no story with this id (the registry test checks every id).
fn generated_story(id: &'static str) -> Story {
    let source = generated::STORIES
        .iter()
        .find(|story| story.id == id)
        .unwrap_or_else(|| panic!("the design data has no story {id}"));
    let variants: Vec<Variant> = source
        .variants
        .iter()
        .map(|variant| Variant {
            name: variant.id,
            after_render: variant.after_render,
        })
        .collect();
    Story {
        id: source.id,
        title: source.title,
        section: Section::Components,
        variants: Box::leak(variants.into_boxed_slice()),
    }
}

const ORDER: &[Entry] = &[
    Entry::Own(Story {
        id: "foundations/ramps",
        title: "Ramps",
        section: Section::Foundations,
        variants: &[
            DEFAULT,
            Variant {
                name: "focus",
                after_render: AfterRender::FocusFirstChip,
            },
        ],
    }),
    Entry::Own(Story {
        id: "foundations/type",
        title: "Type",
        section: Section::Foundations,
        variants: &[
            DEFAULT,
            Variant {
                name: "weights",
                after_render: AfterRender::None,
            },
            Variant {
                name: "mono",
                after_render: AfterRender::None,
            },
        ],
    }),
    Entry::Own(Story {
        id: "foundations/icons",
        title: "Icons",
        section: Section::Foundations,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "foundations/spacing",
        title: "Spacing",
        section: Section::Foundations,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "foundations/motion",
        title: "Motion",
        section: Section::Foundations,
        variants: &[DEFAULT],
    }),
    Entry::Generated("components/button"),
    Entry::Own(Story {
        id: "components/field-group",
        title: "Field group",
        section: Section::Components,
        variants: &[
            DEFAULT,
            Variant {
                name: "icons",
                after_render: AfterRender::None,
            },
            Variant {
                name: "disabled",
                after_render: AfterRender::None,
            },
        ],
    }),
    Entry::Generated("components/link"),
    Entry::Generated("components/badge"),
    Entry::Generated("components/chip"),
    Entry::Generated("components/kbd"),
    Entry::Generated("components/avatar"),
    Entry::Generated("components/avatar-group"),
    Entry::Generated("components/separator"),
    Entry::Generated("components/skeleton"),
    Entry::Generated("components/spinner"),
    Entry::Generated("components/progress"),
    Entry::Generated("components/meter"),
    Entry::Generated("components/label"),
    Entry::Generated("components/empty"),
    Entry::Own(Story {
        id: "components/error",
        title: "Error",
        section: Section::Components,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "components/input",
        title: "Input",
        section: Section::Components,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "components/search",
        title: "Search",
        section: Section::Components,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "components/textarea",
        title: "Textarea",
        section: Section::Components,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "components/input-number",
        title: "InputNumber",
        section: Section::Components,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "components/form-field",
        title: "Form field",
        section: Section::Components,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "components/checkbox",
        title: "Checkbox",
        section: Section::Components,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "components/radio-group",
        title: "RadioGroup",
        section: Section::Components,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "components/switch",
        title: "Switch",
        section: Section::Components,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "components/slider",
        title: "Slider",
        section: Section::Components,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "components/select",
        title: "Select",
        section: Section::Components,
        variants: &[
            DEFAULT,
            Variant {
                name: "open",
                after_render: AfterRender::None,
            },
            Variant {
                name: "flip",
                after_render: AfterRender::None,
            },
        ],
    }),
    Entry::Own(Story {
        id: "components/input-menu",
        title: "InputMenu",
        section: Section::Components,
        variants: &[
            DEFAULT,
            Variant {
                name: "open",
                after_render: AfterRender::None,
            },
            Variant {
                name: "filtered",
                after_render: AfterRender::None,
            },
            Variant {
                name: "no-results",
                after_render: AfterRender::None,
            },
        ],
    }),
    Entry::Generated("components/tooltip"),
    Entry::Own(Story {
        id: "components/popover",
        title: "Popover",
        section: Section::Components,
        variants: &[
            DEFAULT,
            Variant {
                name: "open",
                after_render: AfterRender::OpenPopover,
            },
            Variant {
                name: "flip",
                after_render: AfterRender::OpenPopover,
            },
        ],
    }),
    Entry::Own(Story {
        id: "components/dropdown-menu",
        title: "Dropdown menu",
        section: Section::Components,
        variants: &[
            DEFAULT,
            Variant {
                name: "open",
                after_render: AfterRender::OpenPopover,
            },
            Variant {
                name: "submenu",
                after_render: AfterRender::OpenPopover,
            },
        ],
    }),
    Entry::Own(Story {
        id: "components/context-menu",
        title: "ContextMenu",
        section: Section::Components,
        variants: &[
            DEFAULT,
            Variant {
                name: "open",
                after_render: AfterRender::OpenPopover,
            },
        ],
    }),
    Entry::Own(Story {
        id: "components/modal",
        title: "Modal",
        section: Section::Components,
        variants: &[
            Variant {
                name: "open",
                after_render: AfterRender::OpenPopover,
            },
            Variant {
                name: "confirm-danger",
                after_render: AfterRender::OpenPopover,
            },
            Variant {
                name: "not-dismissible",
                after_render: AfterRender::OpenPopover,
            },
        ],
    }),
    Entry::Own(Story {
        id: "components/slideover",
        title: "Slideover",
        section: Section::Components,
        variants: &[
            Variant {
                name: "right",
                after_render: AfterRender::OpenPopover,
            },
            Variant {
                name: "left",
                after_render: AfterRender::OpenPopover,
            },
            Variant {
                name: "bottom",
                after_render: AfterRender::OpenPopover,
            },
        ],
    }),
    Entry::Own(Story {
        id: "components/image-viewer",
        title: "ImageViewer",
        section: Section::Components,
        variants: &[
            Variant {
                name: "open",
                after_render: AfterRender::OpenPopover,
            },
            Variant {
                name: "single",
                after_render: AfterRender::OpenPopover,
            },
        ],
    }),
    Entry::Own(Story {
        id: "components/attachment-grid",
        title: "AttachmentGrid",
        section: Section::Components,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "components/toast",
        title: "Toast",
        section: Section::Components,
        variants: &[
            DEFAULT,
            Variant {
                name: "stack",
                after_render: AfterRender::None,
            },
        ],
    }),
    Entry::Own(Story {
        id: "components/banner",
        title: "Banner",
        section: Section::Components,
        variants: &[
            DEFAULT,
            Variant {
                name: "options",
                after_render: AfterRender::None,
            },
            Variant {
                name: "short",
                after_render: AfterRender::None,
            },
        ],
    }),
    Entry::Own(Story {
        id: "components/card",
        title: "Card",
        section: Section::Components,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "components/section",
        title: "Section",
        section: Section::Components,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "components/status-dot",
        title: "Status dot",
        section: Section::Components,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "components/presence-dot",
        title: "Presence dot",
        section: Section::Components,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "components/breadcrumb",
        title: "Breadcrumb",
        section: Section::Components,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "components/tabs",
        title: "Tabs",
        section: Section::Components,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "components/accordion",
        title: "Accordion",
        section: Section::Components,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "components/stepper",
        title: "Stepper",
        section: Section::Components,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "components/pagination",
        title: "Pagination",
        section: Section::Components,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "components/toolbar",
        title: "Toolbar",
        section: Section::Components,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "components/filter-bar",
        title: "Filter bar",
        section: Section::Components,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "components/tree",
        title: "Tree",
        section: Section::Components,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "components/scroll-area",
        title: "Scroll area",
        section: Section::Components,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "components/splitter",
        title: "Resizable panel",
        section: Section::Components,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "components/description-list",
        title: "Description list",
        section: Section::Components,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "components/stat",
        title: "Stat",
        section: Section::Components,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "components/timeline",
        title: "Timeline",
        section: Section::Components,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "components/activity-feed",
        title: "Activity feed",
        section: Section::Components,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "components/list",
        title: "List",
        section: Section::Components,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "components/table",
        title: "Table",
        section: Section::Components,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "components/rail",
        title: "Rail and sidebar",
        section: Section::Components,
        // `projects` starts on the Projects area, the longest sidebar, so the list overflows and scrolls.
        variants: &[
            DEFAULT,
            Variant {
                name: "projects",
                after_render: AfterRender::None,
            },
        ],
    }),
    Entry::Own(Story {
        id: "components/tab-bar",
        title: "Tab bar and split pane",
        section: Section::Components,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "components/command-palette",
        title: "Command palette",
        section: Section::Components,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "shell/status-bar",
        title: "Title bar and status bar",
        section: Section::Shell,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "components/color-picker",
        title: "ColorPicker",
        section: Section::Components,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "shell/action-row",
        title: "ActionRow",
        section: Section::Shell,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "components/tile",
        title: "Tile",
        section: Section::Components,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "shell/recent-list",
        title: "RecentList",
        section: Section::Shell,
        variants: &[DEFAULT],
    }),
    Entry::Own(Story {
        id: "templates/list-page",
        title: "List page",
        section: Section::Templates,
        // The variants pick the page's state (loaded, loading, empty, error) and a selection of two rows.
        variants: &[
            DEFAULT,
            Variant {
                name: "loading",
                after_render: AfterRender::None,
            },
            Variant {
                name: "empty",
                after_render: AfterRender::None,
            },
            Variant {
                name: "error",
                after_render: AfterRender::None,
            },
            Variant {
                name: "selected",
                after_render: AfterRender::None,
            },
            Variant {
                name: "row-actions",
                after_render: AfterRender::None,
            },
            Variant {
                name: "no-title",
                after_render: AfterRender::None,
            },
        ],
    }),
    Entry::Own(Story {
        id: "templates/board-page",
        title: "Board page",
        section: Section::Templates,
        variants: &[
            DEFAULT,
            Variant {
                name: "empty",
                after_render: AfterRender::None,
            },
            Variant {
                name: "error",
                after_render: AfterRender::None,
            },
            Variant {
                name: "move-refused",
                after_render: AfterRender::None,
            },
            Variant {
                name: "rich-cards",
                after_render: AfterRender::None,
            },
            Variant {
                name: "drop-target",
                after_render: AfterRender::None,
            },
        ],
    }),
    Entry::Own(Story {
        id: "templates/detail-page",
        title: "Detail page",
        section: Section::Templates,
        variants: &[
            DEFAULT,
            Variant {
                name: "loading",
                after_render: AfterRender::None,
            },
            Variant {
                name: "empty",
                after_render: AfterRender::None,
            },
            Variant {
                name: "error",
                after_render: AfterRender::None,
            },
        ],
    }),
    Entry::Own(Story {
        id: "components/input-date",
        title: "Input date",
        section: Section::Components,
        variants: &[
            DEFAULT,
            Variant {
                name: "filled",
                after_render: AfterRender::None,
            },
            Variant {
                name: "disabled",
                after_render: AfterRender::None,
            },
        ],
    }),
    Entry::Own(Story {
        id: "components/input-time",
        title: "Input time",
        section: Section::Components,
        variants: &[
            DEFAULT,
            Variant {
                name: "filled",
                after_render: AfterRender::None,
            },
            Variant {
                name: "disabled",
                after_render: AfterRender::None,
            },
        ],
    }),
    Entry::Own(Story {
        id: "components/calendar",
        title: "Calendar",
        section: Section::Components,
        variants: &[
            DEFAULT,
            Variant {
                name: "selected",
                after_render: AfterRender::None,
            },
            Variant {
                name: "range",
                after_render: AfterRender::None,
            },
        ],
    }),
    Entry::Own(Story {
        id: "components/color-field",
        title: "ColorField",
        section: Section::Components,
        variants: &[
            DEFAULT,
            Variant {
                name: "presets",
                after_render: AfterRender::None,
            },
        ],
    }),
    Entry::Own(Story {
        id: "components/file-tile",
        title: "FileTile",
        section: Section::Components,
        variants: &[
            DEFAULT,
            Variant {
                name: "sizes",
                after_render: AfterRender::None,
            },
            Variant {
                name: "attachments",
                after_render: AfterRender::None,
            },
        ],
    }),
    Entry::Own(Story {
        id: "components/page-state",
        title: "PageState",
        section: Section::Components,
        variants: &[
            DEFAULT,
            Variant {
                name: "empty",
                after_render: AfterRender::None,
            },
            Variant {
                name: "error",
                after_render: AfterRender::None,
            },
        ],
    }),
    Entry::Own(Story {
        id: "components/view-switcher",
        title: "ViewSwitcher",
        section: Section::Components,
        variants: &[
            DEFAULT,
            Variant {
                name: "board",
                after_render: AfterRender::None,
            },
            Variant {
                name: "three-views",
                after_render: AfterRender::None,
            },
        ],
    }),
    Entry::Own(Story {
        id: "components/shortcuts-dialog",
        title: "Shortcuts dialog",
        section: Section::Components,
        variants: &[Variant {
            name: "open",
            after_render: AfterRender::OpenPopover,
        }],
    }),
    Entry::Own(Story {
        id: "shell/more-drawer",
        title: "More drawer",
        section: Section::Shell,
        variants: &[
            DEFAULT,
            Variant {
                name: "busy",
                after_render: AfterRender::None,
            },
        ],
    }),
    Entry::Own(Story {
        id: "shell/sign-in-screen",
        title: "Sign-in screen",
        section: Section::Shell,
        variants: &[
            DEFAULT,
            Variant {
                name: "loading",
                after_render: AfterRender::None,
            },
            Variant {
                name: "waiting",
                after_render: AfterRender::None,
            },
            Variant {
                name: "error",
                after_render: AfterRender::None,
            },
            Variant {
                name: "unreachable",
                after_render: AfterRender::None,
            },
        ],
    }),
    Entry::Own(Story {
        id: "components/quick-action",
        title: "Quick action",
        section: Section::Components,
        variants: &[
            DEFAULT,
            Variant {
                name: "open",
                after_render: AfterRender::OpenPopover,
            },
        ],
    }),
    Entry::Own(Story {
        id: "shell/account-menu",
        title: "Account menu",
        section: Section::Shell,
        variants: &[
            DEFAULT,
            Variant {
                name: "away",
                after_render: AfterRender::None,
            },
            Variant {
                name: "busy",
                after_render: AfterRender::None,
            },
        ],
    }),
    Entry::Own(Story {
        id: "components/chart",
        title: "Chart",
        section: Section::Components,
        variants: &[
            DEFAULT,
            Variant {
                name: "line",
                after_render: AfterRender::None,
            },
            Variant {
                name: "bar",
                after_render: AfterRender::None,
            },
            Variant {
                name: "donut",
                after_render: AfterRender::None,
            },
            Variant {
                name: "empty",
                after_render: AfterRender::None,
            },
        ],
    }),
    Entry::Own(Story {
        id: "components/progress-ring",
        title: "Progress ring",
        section: Section::Components,
        variants: &[
            DEFAULT,
            Variant {
                name: "partial",
                after_render: AfterRender::None,
            },
            Variant {
                name: "full",
                after_render: AfterRender::None,
            },
            Variant {
                name: "empty",
                after_render: AfterRender::None,
            },
        ],
    }),
    Entry::Own(Story {
        id: "components/radar-chart",
        title: "Radar chart",
        section: Section::Components,
        variants: &[
            DEFAULT,
            Variant {
                name: "pentagon",
                after_render: AfterRender::None,
            },
            Variant {
                name: "hexagon",
                after_render: AfterRender::None,
            },
            Variant {
                name: "empty",
                after_render: AfterRender::None,
            },
        ],
    }),
    Entry::Own(Story {
        id: "components/heatmap",
        title: "Heatmap",
        section: Section::Components,
        variants: &[
            DEFAULT,
            Variant {
                name: "empty",
                after_render: AfterRender::None,
            },
        ],
    }),
    Entry::Generated("components/aspect-ratio"),
    Entry::Generated("components/audio"),
    Entry::Generated("components/browser-mockup"),
    Entry::Generated("components/callout"),
    Entry::Generated("components/carousel"),
    Entry::Generated("components/chat-message"),
    Entry::Generated("components/chat-messages"),
    Entry::Generated("components/chat-palette"),
    Entry::Generated("components/chat-prompt-submit"),
    Entry::Generated("components/chat-prompt"),
    Entry::Generated("components/chat-reasoning"),
    Entry::Generated("components/chat-shimmer"),
    Entry::Generated("components/chat-tool"),
    Entry::Generated("components/chat"),
    Entry::Generated("components/checkbox-group"),
    Entry::Generated("components/collapsible"),
    Entry::Generated("components/color-area"),
    Entry::Generated("components/color-slider"),
    Entry::Generated("components/compare"),
    Entry::Generated("components/confirm"),
    Entry::Generated("components/container"),
    Entry::Generated("components/copy-markdown"),
    Entry::Generated("components/dashboard-group"),
    Entry::Generated("components/dashboard-navbar"),
    Entry::Generated("components/dashboard-panel"),
    Entry::Generated("components/dashboard-resize-handle"),
    Entry::Generated("components/dashboard-search-button"),
    Entry::Generated("components/dashboard-search"),
    Entry::Generated("components/dashboard-sidebar-collapse"),
    Entry::Generated("components/dashboard-sidebar-toggle"),
    Entry::Generated("components/dashboard-sidebar"),
    Entry::Generated("components/dashboard-toolbar"),
    Entry::Generated("components/date"),
    Entry::Generated("components/dock"),
    Entry::Generated("components/editor"),
    Entry::Generated("components/error-boundary"),
    Entry::Generated("components/fieldset"),
    Entry::Generated("components/file-upload"),
    Entry::Generated("components/floating-action"),
    Entry::Generated("components/footer"),
    Entry::Generated("components/form"),
    Entry::Generated("components/gallery"),
    Entry::Generated("components/gamepad"),
    Entry::Generated("components/grid"),
    Entry::Generated("components/handle"),
    Entry::Generated("components/header"),
    Entry::Generated("components/hover-card"),
    Entry::Generated("components/image"),
    Entry::Generated("components/input-pin"),
    Entry::Generated("components/input-rating"),
    Entry::Generated("components/input-tags"),
    Entry::Generated("components/keyboard"),
    Entry::Generated("components/knob"),
    Entry::Generated("components/layout-grid"),
    Entry::Generated("components/link-group"),
    Entry::Generated("components/listbox"),
    Entry::Generated("components/locale-selector"),
    Entry::Generated("components/logo"),
    Entry::Generated("components/main"),
    Entry::Generated("components/marquee"),
    Entry::Generated("components/navigation-menu"),
    Entry::Generated("components/package-managers"),
    Entry::Generated("components/page-aside"),
    Entry::Generated("components/page-body"),
    Entry::Generated("components/page-header"),
    Entry::Generated("components/page-section"),
    Entry::Generated("components/page"),
    Entry::Generated("components/phone-mockup"),
    Entry::Generated("components/placeholder"),
    Entry::Generated("components/post"),
    Entry::Generated("components/prev-next"),
    Entry::Generated("components/pricing-plan"),
    Entry::Generated("components/pricing-table"),
    Entry::Generated("components/prose"),
    Entry::Generated("components/qr-code"),
    Entry::Generated("components/quote"),
    Entry::Generated("components/rating"),
    Entry::Generated("components/route-announcer"),
    Entry::Generated("components/scroll-to-top"),
    Entry::Generated("components/search-dialog"),
    Entry::Generated("components/settings-modal"),
    Entry::Generated("components/settings-row"),
    Entry::Generated("components/settings-section"),
    Entry::Generated("components/share"),
    Entry::Generated("components/shortcuts"),
    Entry::Generated("components/sidebar"),
    Entry::Generated("components/speed-dial"),
    Entry::Generated("components/spoiler"),
    Entry::Generated("components/sticky-surface"),
    Entry::Generated("components/surround"),
    Entry::Generated("components/tab-strip"),
    Entry::Generated("components/table-of-contents"),
    Entry::Generated("components/theme-selector"),
    Entry::Generated("components/toaster"),
    Entry::Generated("components/tour"),
    Entry::Generated("components/user"),
    Entry::Generated("components/video"),
    Entry::Generated("components/watermark"),
    Entry::Generated("components/window-mockup"),
];

/// The sidebar heading of the app stories.
pub const APP_LABEL: &str = "App stories";

/// A story an app adds from its `stories.txt`. Its variants are owned, and the first is always `default`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppStory {
    /// `section/name`, unique across the built-in and the app stories.
    pub id: String,
    pub title: String,
    /// The variant names, `default` first.
    pub variants: Vec<String>,
}

/// A resolved story and variant index, from [`resolve`]. `story` indexes the built-in stories, then the app stories.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub story: usize,
    pub variant: usize,
}

/// Reads `<dir>/stories.txt` and parses it with [`parse_app_stories`].
pub fn load_app_stories(dir: &Path) -> Result<Vec<AppStory>, String> {
    let path = dir.join("stories.txt");
    let text = std::fs::read_to_string(&path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    parse_app_stories(&text)
}

/// Parses an app's story list: one story per line as `section/name|Title|variant1,variant2`, the variants optional. Blank
/// lines and lines starting with `#` are skipped. The section is one of the built-in section names in lower case
/// (`foundations`, `components`, `templates`, `shell`). The sidebar lists every app story under [`APP_LABEL`]. An error
/// names the line.
pub fn parse_app_stories(text: &str) -> Result<Vec<AppStory>, String> {
    let mut stories: Vec<AppStory> = Vec::new();
    for (index, raw) in text.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fail = |message: String| format!("stories.txt line {}: {message}", index + 1);
        let parts: Vec<&str> = line.split('|').map(str::trim).collect();
        if parts.len() < 2 || parts.len() > 3 {
            return Err(fail(format!(
                "expected section/name|Title|variants, got {line:?}"
            )));
        }
        let id = parts[0];
        let Some((section, name)) = id.split_once('/') else {
            return Err(fail(format!("{id:?} is not section/name")));
        };
        if !Section::ALL.iter().any(|known| known.slug() == section) {
            return Err(fail(format!(
                "unknown section {section:?}: use foundations, components, templates or shell"
            )));
        }
        if name.is_empty() {
            return Err(fail(format!("{id:?} has no name after the section")));
        }
        if STORIES.iter().any(|s| s.id == id) || stories.iter().any(|s| s.id == id) {
            return Err(fail(format!("duplicate story id {id:?}")));
        }
        let title = parts[1];
        if title.is_empty() {
            return Err(fail(format!("story {id:?} has no title")));
        }
        let mut variants = vec!["default".to_string()];
        let listed = parts.get(2).into_iter().flat_map(|list| list.split(','));
        for variant in listed.map(str::trim).filter(|v| !v.is_empty()) {
            if variants.iter().any(|known| known == variant) {
                return Err(fail(format!("story {id:?} repeats variant {variant:?}")));
            }
            variants.push(variant.to_string());
        }
        stories.push(AppStory {
            id: id.to_string(),
            title: title.to_string(),
            variants,
        });
    }
    Ok(stories)
}

/// The number of stories with these app stories: every index below it is a story.
pub fn total(apps: &[AppStory]) -> usize {
    STORIES.len() + apps.len()
}

/// How many variants story `story` has, built-in or app. Zero past the last story.
pub fn variant_count(story: usize, apps: &[AppStory]) -> usize {
    match STORIES.get(story) {
        Some(built_in) => built_in.variants.len(),
        None => apps
            .get(story - STORIES.len())
            .map_or(0, |app| app.variants.len()),
    }
}

/// The action of a selection. Built-in variants have their own; an app variant has none.
pub fn after_render(selection: Selection) -> AfterRender {
    STORIES
        .get(selection.story)
        .and_then(|story| story.variants.get(selection.variant))
        .map_or(AfterRender::None, |variant| variant.after_render)
}

/// Resolves `section/name` or `section/name#variant` against the built-in stories, then the app stories. No variant means
/// the default. Errors name the bad part.
pub fn resolve(text: &str, apps: &[AppStory]) -> Result<Selection, String> {
    let (id, variant_name) = match text.split_once('#') {
        Some((id, variant)) => (id, Some(variant)),
        None => (text, None),
    };
    let story = match STORIES.iter().position(|s| s.id == id) {
        Some(built_in) => built_in,
        None => match apps.iter().position(|app| app.id == id) {
            Some(app) => STORIES.len() + app,
            None => return Err(format!("unknown story {id:?}; see --list-stories")),
        },
    };
    let variant = match variant_name {
        None => 0,
        Some(name) => {
            let found = if story < STORIES.len() {
                STORIES[story].variants.iter().position(|v| v.name == name)
            } else {
                apps[story - STORIES.len()]
                    .variants
                    .iter()
                    .position(|v| v == name)
            };
            found.ok_or_else(|| format!("story {id:?} has no variant {name:?}"))?
        }
    };
    Ok(Selection { story, variant })
}

/// Every selectable id, one line each: `section/name` and `section/name#variant` for each variant after the default. The
/// built-in stories come first, then the app stories.
pub fn listing(apps: &[AppStory]) -> Vec<String> {
    let mut lines = Vec::new();
    for story in STORIES.iter() {
        lines.push(story.id.to_string());
        for variant in &story.variants[1..] {
            lines.push(format!("{}#{}", story.id, variant.name));
        }
    }
    for app in apps {
        lines.push(app.id.clone());
        for variant in &app.variants[1..] {
            lines.push(format!("{}#{variant}", app.id));
        }
    }
    lines
}

/// Story indexes of one section. The library sections (overview, foundations, components) follow the generated route
/// order, the order of the web gallery's sidebar; the others keep registry order. Built-in stories only.
pub fn stories_in(section: Section) -> Vec<usize> {
    let mut indexes: Vec<usize> = STORIES
        .iter()
        .enumerate()
        .filter(|(_, s)| s.section == section)
        .map(|(i, _)| i)
        .collect();
    indexes.sort_by_key(|&i| {
        generated::ROUTES
            .iter()
            .position(|route| route.id == STORIES[i].id)
            .unwrap_or(0)
    });
    indexes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_apps() -> Vec<AppStory> {
        parse_app_stories("shell/hello|Hello|one,two\ncomponents/extra|Extra\n").unwrap()
    }

    #[test]
    fn ids_are_unique_and_prefixed_by_their_section() {
        let mut seen = std::collections::BTreeSet::new();
        for story in STORIES.iter() {
            assert!(seen.insert(story.id), "duplicate id {}", story.id);
            assert!(
                story.id.starts_with(&format!("{}/", story.section.slug())),
                "{} must start with its section",
                story.id
            );
            assert!(!story.variants.is_empty(), "{} has no variants", story.id);
        }
    }

    #[test]
    fn foundations_has_every_foundations_route() {
        let ids: Vec<&str> = STORIES
            .iter()
            .filter(|s| s.section == Section::Foundations)
            .map(|s| s.id)
            .collect();
        assert_eq!(
            ids,
            [
                "foundations/ramps",
                "foundations/type",
                "foundations/icons",
                "foundations/spacing",
                "foundations/motion",
                "foundations/roles",
                "foundations/contrast",
                "foundations/radius",
                "foundations/shadows",
            ]
        );
    }

    #[test]
    fn resolve_takes_a_default_and_named_variants() {
        assert_eq!(resolve("foundations/icons", &[]).unwrap().variant, 0);
        let weights = resolve("foundations/type#weights", &[]).unwrap();
        assert_eq!(STORIES[weights.story].id, "foundations/type");
        assert_eq!(
            STORIES[weights.story].variants[weights.variant].name,
            "weights"
        );
        assert!(resolve("foundations/nope", &[]).is_err());
        assert!(resolve("foundations/icons#nope", &[]).is_err());
    }

    #[test]
    fn listing_names_every_variant_and_resolves_back() {
        let apps = sample_apps();
        for line in listing(&apps) {
            resolve(&line, &apps).unwrap_or_else(|e| panic!("{line}: {e}"));
        }
        assert!(listing(&[]).contains(&"foundations/ramps#focus".to_string()));
    }

    #[test]
    fn app_stories_follow_the_built_ins_in_listing_and_resolve() {
        let apps = sample_apps();
        let lines = listing(&apps);
        assert_eq!(lines.last().map(String::as_str), Some("components/extra"));
        let hello = resolve("shell/hello#two", &apps).unwrap();
        assert_eq!(
            hello,
            Selection {
                story: STORIES.len(),
                variant: 2
            }
        );
        assert_eq!(variant_count(STORIES.len(), &apps), 3);
        assert_eq!(total(&apps), STORIES.len() + 2);
        assert_eq!(after_render(hello), AfterRender::None);
        assert!(resolve("shell/hello#nope", &apps).is_err());
    }

    #[test]
    fn app_story_lines_parse_with_comments_and_optional_variants() {
        let text = "# the app's stories\n\n  components/hello | Hello there | big, small \nshell/plain|Plain\n";
        let stories = parse_app_stories(text).unwrap();
        assert_eq!(stories.len(), 2);
        assert_eq!(stories[0].id, "components/hello");
        assert_eq!(stories[0].title, "Hello there");
        assert_eq!(stories[0].variants, ["default", "big", "small"]);
        assert_eq!(stories[1].variants, ["default"]);
    }

    #[test]
    fn bad_app_story_lines_name_the_problem() {
        let cases = [
            ("nope/x|X", "unknown section"),
            ("components/x", "expected section"),
            ("components/x|", "has no title"),
            ("components|X", "is not section/name"),
            ("components/|X", "has no name"),
            ("components/button|Button", "duplicate story id"),
            ("components/x|X|a,a", "repeats variant"),
            ("components/x|X|default", "repeats variant"),
            ("components/x|X|a|extra", "expected section"),
        ];
        for (text, want) in cases {
            let err = parse_app_stories(text).unwrap_err();
            assert!(err.contains(want), "{text:?}: {err}");
        }
    }

    #[test]
    fn a_missing_stories_file_is_an_error() {
        let dir = std::env::temp_dir().join("rimelight_gallery_no_such_folder_for_tests");
        let err = load_app_stories(&dir).unwrap_err();
        assert!(err.contains("cannot read"), "{err}");
    }

    #[test]
    fn generated_stories_are_taken_from_the_design_data() {
        for source in generated::STORIES {
            let story = STORIES
                .iter()
                .find(|s| s.id == source.id)
                .unwrap_or_else(|| panic!("{} is not in the registry", source.id));
            let route = generated::ROUTES
                .iter()
                .find(|r| r.id == source.id)
                .expect("a route");
            assert_eq!(story.title, route.title, "{}", source.id);
            assert_eq!(story.section, Section::Components, "{}", source.id);
            let names: Vec<&str> = story.variants.iter().map(|v| v.name).collect();
            let ids: Vec<&str> = source.variants.iter().map(|v| v.id).collect();
            assert_eq!(names, ids, "{}", source.id);
        }
    }

    #[test]
    fn every_library_route_has_a_story_and_nothing_else_is_in_the_library_sections() {
        for route in generated::ROUTES {
            assert!(
                STORIES.iter().any(|s| s.id == route.id),
                "{} has no story",
                route.id
            );
        }
        for story in STORIES.iter() {
            if matches!(
                story.section,
                Section::Overview | Section::Foundations | Section::Components
            ) {
                assert!(
                    generated::ROUTES.iter().any(|r| r.id == story.id),
                    "{} is not a library route",
                    story.id
                );
            }
        }
    }

    #[test]
    fn the_registry_order_matches_the_markup_chain() {
        // ui/gallery.slint shows story N for `root.story == N`. Count its branches so a new story cannot skip the
        // markup.
        let markup = std::fs::read_to_string(
            std::path::Path::new(crate::harness::UI_DIR).join("gallery.slint"),
        )
        .expect("read ui/gallery.slint");
        // The coverage page (`root.coverage-story`) is not a story.
        let branches = markup.matches("if root.story == ").count()
            - markup.matches("if root.story == root.").count();
        assert_eq!(
            branches,
            markup_count(),
            "ui/gallery.slint must show every built-in story that has markup"
        );
        let builtin_count = markup.contains(&format!(
            "in-out property <int> builtin-count: {};",
            STORIES.len()
        ));
        assert!(
            builtin_count,
            "gallery.slint builtin-count must equal STORIES.len()"
        );
    }
}
