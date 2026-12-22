//! P0.17 batch 5 tests: the virtual List and the Table with 10,000 rows. Everything runs in one test function, because the
//! testing backend can be installed once per process (as in `tier3_b4.rs`).
//!
//! Keys are real events (`Window::dispatch_event` with `KeyPressed` and `KeyReleased`). The List's clicks are its own
//! press path, exposed as test hooks. The Table keeps its focus row inside the component, so its steps read what it
//! reports: the chosen ids (`update-selected`) and the sort it asks for (`update-sorting`).
//!
//! The caller's part (the sort on the ids the Table reports) is written in this file. The test checks that the List lays
//! out only the rows on screen, and it measures a frame time with 10,000 rows (see the end).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use rimelight_ui_kit::table::{
    SAMPLE_COLUMNS, Selection, SelectionMode, sample_list_labels, sample_rows, sort_rows,
};
use slint::platform::{Key, WindowEvent};
use slint::{ComponentHandle as _, Model as _, ModelRc, SharedString, VecModel};

const ROWS: usize = 10_000;
const FRAMES: usize = 20;
const COLUMN_IDS: [&str; 4] = ["name", "team", "status", "score"];

pub use rimelight_ui_test_slint::tier3_b5::*;

fn list_model() -> Rc<VecModel<ListRow>> {
    Rc::new(VecModel::from(
        sample_list_labels(ROWS)
            .into_iter()
            .map(|label| ListRow {
                label: label.into(),
                selected: false,
            })
            .collect::<Vec<_>>(),
    ))
}

fn table_row(index: usize, cells: [String; 4]) -> TableDataRow {
    TableDataRow {
        id: SharedString::from(format!("r{index}")),
        cells: ModelRc::new(VecModel::from(
            cells
                .into_iter()
                .map(SharedString::from)
                .collect::<Vec<_>>(),
        )),
        ..Default::default()
    }
}

fn table_model() -> Rc<VecModel<TableDataRow>> {
    Rc::new(VecModel::from(
        sample_rows(ROWS)
            .into_iter()
            .enumerate()
            .map(|(index, cells)| table_row(index, cells))
            .collect::<Vec<_>>(),
    ))
}

fn column_model() -> Rc<VecModel<TableColumn>> {
    let widths = [200.0, 160.0, 140.0, 120.0];
    Rc::new(VecModel::from(
        SAMPLE_COLUMNS
            .iter()
            .zip(COLUMN_IDS)
            .zip(widths)
            .map(|((header, id), width)| TableColumn {
                id: id.into(),
                header: (*header).into(),
                field: id.into(),
                width,
                sortable: true,
                ..Default::default()
            })
            .collect::<Vec<_>>(),
    ))
}

fn press(ui: &B5Form, key: Key) {
    let text: SharedString = key.into();
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text });
}

/// Writes the flags the selection decided onto the list rows that changed.
fn apply_list_flags(model: &VecModel<ListRow>, flags: &[bool]) {
    for (index, flag) in flags.iter().enumerate() {
        if let Some(mut row) = model.row_data(index)
            && row.selected != *flag
        {
            row.selected = *flag;
            model.set_row_data(index, row);
        }
    }
}

fn selected_indices(flags: impl Iterator<Item = bool>) -> Vec<usize> {
    flags
        .enumerate()
        .filter(|(_, selected)| *selected)
        .map(|(index, _)| index)
        .collect()
}

fn strings(model: ModelRc<SharedString>) -> Vec<String> {
    model.iter().map(|s| s.to_string()).collect()
}

fn cell(model: &VecModel<TableDataRow>, row: usize, column: usize) -> String {
    model
        .row_data(row)
        .and_then(|r| r.cells.row_data(column))
        .map(|s| s.to_string())
        .unwrap_or_default()
}

pub fn tier3_batch5_list_and_table() {
    // The software renderer, so the frame timing below can render a frame (the testing backend with the software renderer).
    crate::support::init();
    let ui = B5Form::new().expect("create the form");
    style::install_ui(&ui, |_| {});
    style::install_ui_strings(&ui, false);

    let list = list_model();
    let table = table_model();
    let columns = column_model();
    ui.set_list_rows(ModelRc::new(list.clone()));
    ui.set_table_rows(ModelRc::new(table.clone()));
    ui.set_columns(ModelRc::new(columns.clone()));
    ui.show().expect("show the form");

    // The caller's wiring. A List pick goes through the selection rules, and the flags go back on the rows.
    let list_selection = Rc::new(RefCell::new(Selection::new(SelectionMode::Multi)));
    let list_picks = Rc::new(Cell::new(0usize));
    {
        let (model, selection, picks) = (list.clone(), list_selection.clone(), list_picks.clone());
        ui.on_list_picked(move |index, shift, ctrl| {
            picks.set(picks.get() + 1);
            let mut flags: Vec<bool> = model.iter().map(|r| r.selected).collect();
            selection
                .borrow_mut()
                .pick(&mut flags, index as usize, shift, ctrl);
            apply_list_flags(&model, &flags);
        });
    }
    // The caller's sort: the Table asks for a column id and a direction, and the rows are sorted by that column.
    {
        let model = table.clone();
        ui.on_table_sort(move |id, descending| {
            let Some(column) = COLUMN_IDS.iter().position(|c| *c == id.as_str()) else {
                return;
            };
            let rows: Vec<TableDataRow> = model.iter().collect();
            model.set_vec(sort_rows(
                &rows,
                |row, column| row.cells.row_data(column).unwrap_or_default().to_string(),
                &[(column, descending)],
            ));
        });
    }

    // Virtualisation: at the top, the first rows are on screen and the 10,000th is not.
    assert!(ui.invoke_test_list_on_screen(0), "Entry 00001 is on screen");
    assert!(
        !ui.invoke_test_list_on_screen(ROWS as i32 - 1),
        "a far row is not on screen"
    );

    // The List keys. Tab gives the list the focus (it is the first Tab stop).
    press(&ui, Key::Tab);
    press(&ui, Key::DownArrow);
    assert_eq!(ui.get_list_focus(), 1, "Down moves one row");
    press(&ui, Key::End);
    assert_eq!(
        ui.get_list_focus(),
        ROWS as i32 - 1,
        "End reaches the last row"
    );
    assert!(
        ui.invoke_test_list_on_screen(ROWS as i32 - 1),
        "the last row is on screen"
    );
    assert!(
        !ui.invoke_test_list_on_screen(0),
        "the first row is off screen"
    );
    press(&ui, Key::Home);
    assert_eq!(ui.get_list_focus(), 0, "Home returns to the first row");
    press(&ui, Key::PageDown);
    assert!(
        ui.get_list_focus() > 1 && ui.get_list_focus() < ROWS as i32 - 1,
        "Page Down moves by a page, not to the end: {}",
        ui.get_list_focus()
    );
    press(&ui, Key::Home);
    press(&ui, Key::UpArrow);
    assert_eq!(ui.get_list_focus(), 0, "Up stops at the first row");

    // Space toggles the focus row; Return selects only it.
    press(&ui, Key::Space);
    assert_eq!(list_picks.get(), 1);
    assert!(list.row_data(0).unwrap().selected, "Space selects row 0");
    press(&ui, Key::Space);
    assert!(
        !list.row_data(0).unwrap().selected,
        "a second Space clears it"
    );
    press(&ui, Key::DownArrow);
    press(&ui, Key::DownArrow);
    press(&ui, Key::Return);
    assert_eq!(
        selected_indices(list.iter().map(|r| r.selected)),
        vec![2],
        "Return selects only the focus row"
    );

    // A click on a row selects only that row and calls the callback. Entry 00005 is row 4.
    ui.invoke_test_list_pick(4);
    assert_eq!(
        selected_indices(list.iter().map(|r| r.selected)),
        vec![4],
        "a click on Entry 00005 selects only it"
    );
    assert_eq!(ui.get_list_focus(), 4, "a click moves the focus row");

    // The Table: Tab moves from the list to the table. Down moves to the body, End to its last row. Space chooses the
    // focus row (a toggle), so the chosen ids are that row alone; a second Space clears it.
    press(&ui, Key::Tab);
    press(&ui, Key::DownArrow);
    press(&ui, Key::End);
    press(&ui, Key::Space);
    assert_eq!(
        strings(ui.get_table_selected()),
        vec![format!("r{}", ROWS - 1)],
        "Space chooses the last table row"
    );
    press(&ui, Key::Space);
    assert!(
        ui.get_table_selected().iter().next().is_none(),
        "a second Space clears it"
    );
    press(&ui, Key::Home);
    press(&ui, Key::Space);
    assert_eq!(
        strings(ui.get_table_selected()),
        vec!["r0".to_string()],
        "Home then Space chooses the first table row"
    );
    press(&ui, Key::Space);
    assert!(ui.get_table_selected().iter().next().is_none());

    // Sort from the keyboard: the header, Right to Score (column 3), Return sorts ascending, Return again descending.
    ui.invoke_focus_table_header();
    press(&ui, Key::RightArrow);
    press(&ui, Key::RightArrow);
    press(&ui, Key::RightArrow);
    press(&ui, Key::Return);
    assert_eq!(ui.get_sort_column().as_str(), "score");
    assert!(!ui.get_sort_descending(), "the first sort is ascending");
    let scores: Vec<f64> = table
        .iter()
        .map(|r| r.cells.row_data(3).unwrap().parse::<f64>().unwrap())
        .collect();
    assert!(scores.windows(2).all(|w| w[0] <= w[1]), "ascending scores");
    assert_eq!(scores[0], 0.0);
    press(&ui, Key::Return);
    assert!(ui.get_sort_descending(), "the second sort is descending");
    assert_eq!(
        cell(&table, 0, 3),
        "999",
        "descending puts the largest score first"
    );
    let scores: Vec<f64> = table
        .iter()
        .map(|r| r.cells.row_data(3).unwrap().parse::<f64>().unwrap())
        .collect();
    assert!(scores.windows(2).all(|w| w[0] >= w[1]), "descending scores");

    // Another column: Left twice to Team, Return sorts ascending by team.
    press(&ui, Key::LeftArrow);
    press(&ui, Key::LeftArrow);
    press(&ui, Key::Return);
    assert_eq!(ui.get_sort_column().as_str(), "team");
    assert!(!ui.get_sort_descending());
    assert_eq!(
        cell(&table, 0, 1),
        "Design",
        "ascending by team starts with Design"
    );
    assert_eq!(table.row_count(), ROWS, "a sort keeps every row");

    // Frame time with 10,000 rows. Each sample is one Page Down in the table and then one full software render of the
    // window (`Window::take_snapshot`). Only the render is timed. Down from the header moves to the body.
    press(&ui, Key::DownArrow);
    press(&ui, Key::Home);
    let mut frames: Vec<Duration> = Vec::with_capacity(FRAMES);
    for _ in 0..FRAMES {
        press(&ui, Key::PageDown);
        let started = Instant::now();
        ui.window().take_snapshot().expect("render a frame");
        frames.push(started.elapsed());
    }
    let millis: Vec<f64> = frames.iter().map(|d| d.as_secs_f64() * 1000.0).collect();
    let avg = millis.iter().sum::<f64>() / millis.len() as f64;
    let max = millis.iter().cloned().fold(f64::MIN, f64::max);
    let min = millis.iter().cloned().fold(f64::MAX, f64::min);
    println!("table 10k frame time, N={FRAMES}: avg {avg:.2} ms, max {max:.2} ms, min {min:.2} ms");
}
