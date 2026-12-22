//! Plain rules of the Listbox component (spec `Listbox`): the selection after a pick. Rows are (value, disabled) pairs in
//! list order. Slint has no array push, so the selection work is here. `wire_ui!` exposes these as the `ListboxModel`
//! global.

/// True when `item` is one of the selected values.
pub fn includes(value: &[String], item: &str) -> bool {
    value.iter().any(|v| v == item)
}

/// The selection after a pick on row `index`.
///
/// - A plain pick selects only that row.
/// - `shift` selects the rows from `anchor` to `index` (when `anchor` is not a row, from `index` only).
/// - `toggle` (Ctrl-click, or Space) adds or removes the row; with `shift` the range is added to the selection.
/// - A single-select list (`multiple` false) always selects only the row.
///
/// Disabled rows are never selected, and a pick on one returns the selection unchanged.
pub fn select(
    rows: &[(String, bool)],
    value: &[String],
    anchor: i32,
    index: i32,
    shift: bool,
    toggle: bool,
    multiple: bool,
) -> Vec<String> {
    let n = rows.len() as i32;
    if index < 0 || index >= n {
        return value.to_vec();
    }
    let (row, disabled) = &rows[index as usize];
    if *disabled {
        return value.to_vec();
    }
    if !multiple {
        return vec![row.clone()];
    }
    if shift {
        let from = if (0..n).contains(&anchor) {
            anchor
        } else {
            index
        };
        let (lo, hi) = (from.min(index), from.max(index));
        let range: Vec<String> = (lo..=hi)
            .map(|i| &rows[i as usize])
            .filter(|(_, d)| !*d)
            .map(|(v, _)| v.clone())
            .collect();
        if toggle {
            let mut next = value.to_vec();
            for v in range {
                if !next.contains(&v) {
                    next.push(v);
                }
            }
            return next;
        }
        return range;
    }
    if toggle {
        if includes(value, row) {
            return value
                .iter()
                .filter(|v| v.as_str() != row.as_str())
                .cloned()
                .collect();
        }
        let mut next = value.to_vec();
        next.push(row.clone());
        return next;
    }
    vec![row.clone()]
}
