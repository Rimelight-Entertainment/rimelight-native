//! A list's table: the plain rows and columns of the table component. The window glue (`table_glue!`) turns them into the
//! generated `TableColumn` and `TableDataRow`, in the app crate where those types are in scope.

/// Expands, in the app crate, `Table` (the columns, the rows and the ids of the selected rows) and `table`, which builds
/// a `Table` from the columns (title and width) and the rows (id, selected, cells). A row's id is its id; a column's id is
/// its position ("0", "1", ...), so a cell reads by column position.
#[macro_export]
macro_rules! table_glue {
    ($TableColumn:ident, $TableDataRow:ident) => {
        /// A list's table: its columns, its rows (each with its id), and the ids of the selected rows.
        pub struct Table {
            pub columns: $crate::__slint::ModelRc<$TableColumn>,
            pub rows: $crate::__slint::ModelRc<$TableDataRow>,
            pub selected: $crate::__slint::ModelRc<$crate::__slint::SharedString>,
        }

        /// Builds a [`Table`] from the columns (title and width) and the rows (id, selected, cells).
        pub fn table(columns: &[(&str, f32)], rows: Vec<(String, bool, Vec<String>)>) -> Table {
            let columns: Vec<$TableColumn> = columns
                .iter()
                .enumerate()
                .map(|(index, (title, width))| $TableColumn {
                    id: index.to_string().into(),
                    header: (*title).into(),
                    width: *width,
                    ..Default::default()
                })
                .collect();
            let selected: Vec<$crate::__slint::SharedString> = rows
                .iter()
                .filter(|(_, selected, _)| *selected)
                .map(|(id, _, _)| $crate::__slint::SharedString::from(id.as_str()))
                .collect();
            let table_rows: Vec<$TableDataRow> = rows
                .into_iter()
                .map(|(id, _, cells)| $TableDataRow {
                    id: id.into(),
                    cells: $crate::__slint::ModelRc::new($crate::__slint::VecModel::from(
                        cells
                            .into_iter()
                            .map($crate::__slint::SharedString::from)
                            .collect::<Vec<_>>(),
                    )),
                    ..Default::default()
                })
                .collect();
            Table {
                columns: $crate::__slint::ModelRc::new($crate::__slint::VecModel::from(columns)),
                rows: $crate::__slint::ModelRc::new($crate::__slint::VecModel::from(table_rows)),
                selected: $crate::__slint::ModelRc::new($crate::__slint::VecModel::from(selected)),
            }
        }
    };
}
