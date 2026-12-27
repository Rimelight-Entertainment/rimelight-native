# AI Agent Guidelines

## Tools, Environment & CLI Commands

Run all Cargo commands from the monorepo root (`rimelight-native/`):

```powershell
cargo run -p media_desktop       # Rimelight Media
cargo run -p space_desktop       # Rimelight Space
cargo run -p personal_desktop    # Rimelight Personal
cargo run -p companion_desktop   # Rimelight Companion
cargo run -p rimelight_gallery   # Design system component gallery
```

## Layout

- `apps/` — One folder per product (`rimelight-media`, `rimelight-space`, `rimelight-personal`, `rimelight-companion`): programs in its `apps/`, its own code in its `crates/`
- `crates/` — Shared Rust/Slint libraries (`rimelight_ui`, `rimelight_media`, `rimelight_platform`, etc.)
- `packages/` — Shared TypeScript modules (`audit`, `drive`, `mail`)
- `vendor/` — Vendored third-party crates (`ffmpeg-sys-next` with checked-in bindings)

## Scrolling

- Use the shared `ScrollView` from `@rimelight_ui/components/scroll-area.slint` for every scroll area, never `ScrollView` from `std-widgets.slint` (its platform scrollbar breaks the one style; `crates/ui_check` enforces this).

## Slint layout rules (recurring mistakes)

- A component whose children use absolute `x`/`y` has no size of its own. A layout gives it 0 width, and its content overflows onto its neighbours. Give every such component a `min-width`/`preferred-width` (and height) computed from its content, or build it from layouts instead of absolute positions.
- Don't use `width: parent.width` or `horizontal-stretch: 1` on a control that should hug its content (pickers, triggers, buttons). Fill only when the design asks for it.
- A `HorizontalLayout` aligns children to their top edge. Don't mix labelled children (`Field` with a label) with unlabelled ones (a button) in one row. For repeated rows of inputs, put the labels once in a header row, give every cell the same height, and leave the cells unlabelled. Never label a control twice (a `Field` label plus the control's own `text`).
- Don't size or position things inside a layout with `width: parent.width`. In a layout that creates binding loops; let the layout size the child.
- Before hand-building a list, row actions, a form or a picker, look in `crates/rimelight_ui/ui/components/` and at an app screen that already does it. Lists of records use `Table` (with `row-menu: true` for the ⋮ actions column; see `apps/rimelight-space/areas/content/ui/home.slint`), not hand-made `HorizontalLayout` rows with buttons. Forms in dialogs use `Dialog` and `Field`.
- Slint has no forward references: a component must be defined above its first use in the same file.
- A component can't handle a global's callback (`Global.cb => {}` inside a component is a parse error). Mirror a global property into a local one and use `changed`.
- A property read from another component must be `in`, `out` or `in-out`.
- Never wrap existing content in a full-size `FocusScope` or `TouchArea` to catch a key or a click. It swallows hover and clicks for everything inside it. Handle keys where focus already is (the editor routes keys through the controller), and keep overlays conditional and only while they're needed.
- `ContextMenu` covers its own area with a right-press `TouchArea`. When you only open it from code (`open-at`), give it `x: 0px; y: 0px; width: 0px; height: 0px;` like the menus in `space_ui/ui/app.slint`. Unsized, it fills its parent and blocks every hover and click under it.
- Code inside a `PopupWindow` (Dialog, Popover and menu content via `@children`) can't be reached from outside. Have the content reset itself in its own `init`, which runs on every open, or bind it to a global.

## References

- **README.md**: Overview of the repository with local development and build instructions.
- App-specific `PROJECT.md` files live under each directory in `apps/`; each ends with a Status section that tracks progress.
