//! P0.17 batch 3 tests: Toolbar, FilterBar, Tree, ScrollArea and Splitter. Everything runs in one test function,
//! because the testing backend can be installed once per process (as in `tier2_b2.rs`).
//!
//! Keys are real events (`Window::dispatch_event` with `KeyPressed` and `KeyReleased`). The Tree keeps its focus and
//! its rows inside the component, so the steps read what the component reports: the `expanded` list the caller keeps
//! (`update-expanded`), the chosen node (`update-value`) and the rows `TreeModel.rows` computes. The splitter's grip is
//! pressed with real pointer events at its window position. Tab order follows the declaration order in the form:
//! Toolbar, FilterBar (search, chip removes, Clear all), Tree, ScrollArea, Splitter.

use std::cell::RefCell;
use std::rc::Rc;

use rimelight_ui_kit::tree::{FlatNode, visible_rows};
use slint::platform::{Key, PointerEventButton, WindowEvent};
use slint::{ComponentHandle as _, LogicalPosition, Model as _, ModelRc, SharedString, VecModel};

pub use rimelight_ui_test_slint::tier2_b3::*;

// The tree: Projects (open) has Design and Build; Archive (closed) has 2025.
const IDS: [&str; 5] = ["p", "d", "b", "a", "y"];
const LABELS: [&str; 5] = ["Projects", "Design", "Build", "Archive", "2025"];

fn flat_tree() -> Vec<FlatNode> {
    let node = |depth, expanded| FlatNode {
        depth,
        expanded,
        has_children: false,
    };
    vec![
        node(0, true),
        node(1, false),
        node(1, false),
        node(0, false),
        node(1, false),
    ]
}

fn tree_items() -> ModelRc<TreeItem> {
    let item = |i: usize, depth: i32, has_children: bool| TreeItem {
        id: SharedString::from(IDS[i]),
        label: SharedString::from(LABELS[i]),
        icon: Default::default(),
        disabled: false,
        kind: SharedString::from("node"),
        current: false,
        action: false,
        tile: Default::default(),
        avatar: false,
        avatar_text: Default::default(),
        avatar_src: Default::default(),
        avatar_image: Default::default(),
        detail: Default::default(),
        has_children,
        depth,
    };
    ModelRc::new(VecModel::from(vec![
        item(0, 0, true),
        item(1, 1, false),
        item(2, 1, false),
        item(3, 0, true),
        item(4, 1, false),
    ]))
}

fn strings(values: &[&str]) -> ModelRc<SharedString> {
    let rows: Vec<SharedString> = values.iter().map(|v| SharedString::from(*v)).collect();
    ModelRc::new(VecModel::from(rows))
}

fn item(label: &str, enabled: bool, separator: bool) -> ToolbarItem {
    ToolbarItem {
        label: SharedString::from(label),
        icon: Default::default(),
        enabled,
        separator,
    }
}

fn chip(key: &str, label: &str) -> FilterChip {
    FilterChip {
        key: SharedString::from(key),
        label: SharedString::from(label),
    }
}

fn press(ui: &T3Form, key: Key) {
    let text: SharedString = key.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}

fn type_text(ui: &T3Form, text: &str) {
    for c in text.chars() {
        let s = SharedString::from(c.to_string());
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: s.clone() });
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text: s });
    }
}

/// The labels of the rows the tree draws, in order.
fn tree_labels(ui: &T3Form) -> Vec<String> {
    ui.get_tree_visible()
        .iter()
        .map(|row| ui.invoke_test_tree_label(row.node))
        .map(|label| label.to_string())
        .collect()
}

/// The ids the caller last reported as expanded.
fn expanded_ids(ui: &T3Form) -> Vec<String> {
    ui.get_tree_expanded()
        .iter()
        .map(|id| id.to_string())
        .collect()
}

pub fn visible_rows_hide_children_of_collapsed_nodes() {
    let rows = visible_rows(&flat_tree());
    let nodes: Vec<usize> = rows.iter().map(|r| r.node).collect();
    assert_eq!(nodes, vec![0, 1, 2, 3], "2025 is under a closed branch");
    assert_eq!(rows[1].parent_row, Some(0));
    assert!(rows[0].has_children && !rows[1].has_children);
}

pub fn tier2_batch3_components_keys_and_callbacks() {
    crate::support::init();
    let ui = T3Form::new().expect("create the form");
    style::install_ui(&ui, |_| {});
    style::install_ui_strings(&ui, false);

    ui.set_tool_items(ModelRc::new(VecModel::from(vec![
        item("Add", true, false),
        item("Delete", true, false),
        item("", true, true),
        item("Find", true, false),
        item("Hide", false, false),
        item("Check", true, false),
    ])));
    ui.set_chip_list(ModelRc::new(VecModel::from(vec![
        chip("owner", "Owner: Ana"),
        chip("status", "Open"),
    ])));
    ui.set_query(SharedString::from(""));

    ui.set_tree_items(tree_items());
    ui.set_tree_expanded(strings(&["p"]));
    ui.set_tree_value(SharedString::from(""));

    let tool_log = Rc::new(RefCell::new(Vec::<i32>::new()));
    let query_log = Rc::new(RefCell::new(Vec::<String>::new()));
    let chip_log = Rc::new(RefCell::new(Vec::<String>::new()));
    let cleared_log = Rc::new(RefCell::new(0_usize));
    let select_log = Rc::new(RefCell::new(Vec::<String>::new()));
    let panel_log = Rc::new(RefCell::new(Vec::<f32>::new()));

    {
        let log = tool_log.clone();
        ui.on_tool_activated(move |i| log.borrow_mut().push(i));
    }
    {
        let log = query_log.clone();
        ui.on_query_changed(move |t| log.borrow_mut().push(t.to_string()));
    }
    {
        let log = chip_log.clone();
        ui.on_chip_removed(move |k| log.borrow_mut().push(k.to_string()));
    }
    {
        let log = cleared_log.clone();
        ui.on_cleared(move || *log.borrow_mut() += 1);
    }
    {
        let log = select_log.clone();
        ui.on_tree_selected_node(move |n| log.borrow_mut().push(n.to_string()));
    }
    {
        let log = panel_log.clone();
        ui.on_panel_resized(move |w| log.borrow_mut().push(w));
    }

    ui.show().expect("show the form");

    // Every component draws its labels.
    assert_eq!(
        ui.invoke_test_tool_label(0),
        "Add",
        "toolbar button is drawn"
    );
    assert_eq!(
        tree_labels(&ui),
        vec!["Projects", "Design", "Build", "Archive"],
        "tree rows are drawn; Projects is open, Archive is closed"
    );
    assert!(ui.get_test_grip_x() > 0.0, "splitter grip is placed");

    // Toolbar, keyboard. Tab reaches the toolbar; Right skips the separator and the disabled item and wraps; Enter and
    // Space activate; Home and End go to the ends.
    // Tab lands on Add. Right goes to Delete, skips the separator to Find, skips the disabled Hide to Check, and wraps.
    press(&ui, Key::Tab);
    press(&ui, Key::RightArrow);
    press(&ui, Key::RightArrow);
    press(&ui, Key::RightArrow);
    press(&ui, Key::RightArrow);
    assert!(tool_log.borrow().is_empty(), "arrows do not activate");
    press(&ui, Key::Return);
    assert_eq!(
        *tool_log.borrow(),
        vec![0],
        "Enter activates the focused item (Right wrapped to the first item)"
    );
    press(&ui, Key::LeftArrow);
    press(&ui, Key::LeftArrow);
    press(&ui, Key::Return);
    assert_eq!(
        *tool_log.borrow(),
        vec![0, 3],
        "Left skips the disabled item"
    );
    press(&ui, Key::Home);
    press(&ui, Key::Space);
    press(&ui, Key::End);
    press(&ui, Key::Return);
    assert_eq!(
        *tool_log.borrow(),
        vec![0, 3, 0, 5],
        "Home, Space, End, Enter"
    );

    // FilterBar, keyboard. Tab reaches the search field; typing reports each change.
    press(&ui, Key::Tab);
    type_text(&ui, "ad");
    assert_eq!(ui.get_query().as_str(), "ad");
    assert_eq!(*query_log.borrow(), vec!["a".to_string(), "ad".to_string()]);

    // With text in the field its clear button is a Tab stop, so two Tabs reach the first chip. Enter removes it; Tab then
    // Space removes the second; then Tab reaches Clear all.
    press(&ui, Key::Tab);
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    assert_eq!(*chip_log.borrow(), vec!["owner".to_string()]);
    press(&ui, Key::Tab);
    press(&ui, Key::Space);
    assert_eq!(
        *chip_log.borrow(),
        vec!["owner".to_string(), "status".to_string()],
        "Space on the second remove"
    );
    press(&ui, Key::Tab);
    press(&ui, Key::Return);
    assert_eq!(*cleared_log.borrow(), 1, "Enter on Clear all");

    // Tree, keyboard. Tab lands on row 0 (Projects). Down moves to Design; Left on a leaf goes to the parent; Left on an
    // open node asks to close it (the caller's `expanded` loses its id, and the children leave the rows). Right asks to
    // open it again. Down and Enter choose Design.
    press(&ui, Key::Tab);
    press(&ui, Key::DownArrow);
    press(&ui, Key::LeftArrow);
    press(&ui, Key::LeftArrow);
    assert!(
        expanded_ids(&ui).is_empty(),
        "Left on an open node closes it"
    );
    assert_eq!(
        tree_labels(&ui),
        vec!["Projects", "Archive"],
        "closing Projects hides its children"
    );
    press(&ui, Key::RightArrow);
    assert_eq!(expanded_ids(&ui), vec!["p".to_string()], "Right opens it");
    assert!(
        tree_labels(&ui).contains(&"Design".to_string()),
        "opening Projects shows its children"
    );
    press(&ui, Key::DownArrow);
    press(&ui, Key::Return);
    assert_eq!(ui.get_tree_value().as_str(), "d", "Enter chooses Design");
    assert_eq!(*select_log.borrow(), vec!["d".to_string()]);

    // End goes to the last visible row (Archive). Right opens Archive; Down reaches its new child; Home then Right enters
    // Projects' first child (Design), which Enter chooses.
    press(&ui, Key::End);
    press(&ui, Key::RightArrow);
    assert_eq!(
        expanded_ids(&ui),
        vec!["p".to_string(), "a".to_string()],
        "Right asks to open Archive"
    );
    press(&ui, Key::DownArrow);
    press(&ui, Key::Return);
    assert_eq!(
        ui.get_tree_value().as_str(),
        "y",
        "Down reaches the new child"
    );
    press(&ui, Key::Home);
    press(&ui, Key::RightArrow);
    press(&ui, Key::Return);
    assert_eq!(
        ui.get_tree_value().as_str(),
        "d",
        "Right on an open node enters its first child"
    );

    // ScrollArea, keyboard. Tab lands on the area; Down scrolls, End goes to the bottom, Home to the top.
    press(&ui, Key::Tab);
    press(&ui, Key::DownArrow);
    let partway = ui.get_scroll_fraction();
    assert!(
        partway > 0.0 && partway < 1.0,
        "Down scrolls partway: {partway}"
    );
    press(&ui, Key::End);
    assert!(
        (ui.get_scroll_fraction() - 1.0).abs() < 1e-6,
        "End is the bottom"
    );
    press(&ui, Key::Home);
    assert!(ui.get_scroll_fraction().abs() < 1e-6, "Home is the top");

    // Splitter, keyboard. Tab lands on the grip; Right widens the first panel by the 16px step, Left narrows it back,
    // Home is its minimum (120px), End its maximum (the whole width, 480px).
    press(&ui, Key::Tab);
    press(&ui, Key::RightArrow);
    assert_eq!(
        panel_log.borrow().last().copied(),
        Some(256.0),
        "Right widens by 16px"
    );
    press(&ui, Key::LeftArrow);
    assert_eq!(panel_log.borrow().last().copied(), Some(240.0));
    press(&ui, Key::Home);
    assert_eq!(
        panel_log.borrow().last().copied(),
        Some(120.0),
        "Home is the minimum"
    );
    press(&ui, Key::LeftArrow);
    assert_eq!(
        panel_log.borrow().last().copied(),
        Some(120.0),
        "Left at the minimum keeps the size"
    );

    // Pointer, toolbar: a click activates an enabled item; a disabled one does nothing.
    ui.invoke_test_tool_click(3);
    ui.invoke_test_tool_click(4);
    assert_eq!(
        *tool_log.borrow(),
        vec![0, 3, 0, 5, 3],
        "only the enabled click"
    );

    // Pointer, splitter: a press and release on the grip without a move changes nothing. The grip's window position
    // comes from the form, and the events are the ones a mouse sends.
    let grip = LogicalPosition::new(ui.get_test_grip_x(), ui.get_test_grip_y());
    let logged = panel_log.borrow().len();
    ui.window()
        .dispatch_event(WindowEvent::PointerMoved { position: grip });
    ui.window().dispatch_event(WindowEvent::PointerPressed {
        position: grip,
        button: PointerEventButton::Left,
    });
    ui.window().dispatch_event(WindowEvent::PointerReleased {
        position: grip,
        button: PointerEventButton::Left,
    });
    assert_eq!(
        panel_log.borrow().last().copied(),
        Some(120.0),
        "a click does not resize"
    );
    assert_eq!(panel_log.borrow().len(), logged, "a click reports nothing");

    press(&ui, Key::End);
    assert_eq!(
        panel_log.borrow().last().copied(),
        Some(480.0),
        "End is the maximum"
    );
}
