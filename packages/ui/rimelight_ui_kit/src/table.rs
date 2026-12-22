//! Plain-Rust rules of the Table and the List. The Slint components show the rows they are given. This module decides
//! which rows match the filters, the order of a multi-key sort, which rows a pick selects, how wide a column may be, the
//! column spans, the footer aggregation, and the sample rows the gallery and the 10,000-row test show. It has no Slint types.
//!
//! The selection flag lives on each row, so a sort moves the selection with its row. A sort clears the shift anchor,
//! because the row order has changed.

use std::cmp::Ordering;
use std::collections::HashMap;

/// The narrowest a Table column may be resized to, in logical pixels, when it has no `min-width` of its own (the web default).
pub const MIN_COLUMN_WIDTH: f32 = 40.0;

/// How many rows a pick can select.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionMode {
    /// At most one row is selected.
    Single,
    /// Any number of rows: Ctrl (or Space) toggles one, Shift selects the range from the anchor.
    Multi,
}

/// The sort of a List: the sorted column, if any, and the direction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct SortState {
    pub column: Option<usize>,
    pub descending: bool,
}

impl SortState {
    /// The state after a click or Enter on a column header. A new column sorts ascending. The same column flips its
    /// direction, so a second click reverses the order.
    pub fn request(self, column: usize) -> SortState {
        if self.column == Some(column) {
            SortState {
                column: Some(column),
                descending: !self.descending,
            }
        } else {
            SortState {
                column: Some(column),
                descending: false,
            }
        }
    }
}

/// The sort keys of a Table, in priority order: each column id with its direction (`true` for descending). This is the
/// Slint `TableSort` list, as plain pairs.
pub type SortKeys = Vec<(String, bool)>;

/// The keys after a click on the header of column `id`, as the web Table does it. A column with no key takes an ascending
/// one. A column with an ascending key turns descending. A descending key is removed. With `multi` (Shift) the change is
/// made among the other keys, else the keys become this one only (or none, after a descending click).
pub fn sort_next(sorting: &[(String, bool)], id: &str, multi: bool) -> SortKeys {
    let current: SortKeys = sorting.to_vec();
    match current.iter().position(|(column, _)| column == id) {
        None => {
            let item = (id.to_string(), false);
            if multi {
                let mut next = current;
                next.push(item);
                next
            } else {
                vec![item]
            }
        }
        Some(index) if !current[index].1 => {
            let item = (id.to_string(), true);
            if multi {
                let mut next = current;
                next[index] = item;
                next
            } else {
                vec![item]
            }
        }
        Some(_) => {
            if multi {
                current
                    .into_iter()
                    .filter(|(column, _)| column != id)
                    .collect()
            } else {
                Vec::new()
            }
        }
    }
}

/// The header indicator of column `id`: 0 for no sort, 1 ascending, 2 descending.
pub fn sort_direction(sorting: &[(String, bool)], id: &str) -> i32 {
    match sorting.iter().find(|(column, _)| column == id) {
        None => 0,
        Some((_, false)) => 1,
        Some((_, true)) => 2,
    }
}

/// A cell's sort key: a finite number sorts before any text, numbers by value, text case-insensitively.
#[derive(Debug, PartialEq)]
struct SortKey {
    number: Option<f64>,
    text: String,
}

impl SortKey {
    fn of(cell: &str) -> SortKey {
        let trimmed = cell.trim();
        // A number wrapped in symbols ("★ 10", "$3.50", "75%") sorts as that number. Cells with letters around the
        // number ("Alien 3", "10 kg") stay text, so titles sort by their text.
        let bare = trimmed
            .trim_matches(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+'));
        let wrapped_in_symbols = !bare.is_empty()
            && !trimmed
                .replacen(bare, "", 1)
                .chars()
                .any(char::is_alphanumeric);
        let number = trimmed.parse::<f64>().or_else(|e| {
            if wrapped_in_symbols {
                bare.parse::<f64>()
            } else {
                Err(e)
            }
        });
        match number {
            Ok(value) if value.is_finite() => SortKey {
                number: Some(value),
                text: String::new(),
            },
            _ => SortKey {
                number: None,
                text: trimmed.to_lowercase(),
            },
        }
    }

    /// A total order, so the sort never sees an inconsistent comparison (mixed numbers and text included).
    fn compare(&self, other: &SortKey) -> Ordering {
        match (self.number, other.number) {
            (Some(a), Some(b)) => a.total_cmp(&b),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => self.text.cmp(&other.text),
        }
    }
}

/// The rows whose any cell contains `query`, ignoring case and surrounding spaces. An empty query keeps every row. `cells`
/// gives the row's cell texts. The input is not changed.
pub fn filter_rows<T: Clone>(rows: &[T], query: &str, cells: impl Fn(&T) -> Vec<String>) -> Vec<T> {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() {
        return rows.to_vec();
    }
    rows.iter()
        .filter(|row| {
            cells(row)
                .iter()
                .any(|cell| cell.to_lowercase().contains(&needle))
        })
        .cloned()
        .collect()
}

/// The indices of the rows that match the Table's filters, in order: the rows whose any cell contains `query` (ignoring
/// case and surrounding spaces), and whose cell in each filtered column contains that filter's text. `filters` holds
/// (column index, text) pairs; an empty text or an unknown column is no filter. The Table draws, pages and groups only these
/// rows, and its footer aggregates them.
pub fn matches<T>(
    rows: &[T],
    cells: impl Fn(&T) -> Vec<String>,
    query: &str,
    filters: &[(usize, String)],
) -> Vec<i32> {
    let needle = query.trim().to_lowercase();
    let filters: Vec<(usize, String)> = filters
        .iter()
        .map(|(column, text)| (*column, text.trim().to_lowercase()))
        .filter(|(_, text)| !text.is_empty())
        .collect();
    rows.iter()
        .enumerate()
        .filter(|(_, row)| {
            let row_cells = cells(row);
            let text_match = needle.is_empty()
                || row_cells
                    .iter()
                    .any(|cell| cell.to_lowercase().contains(&needle));
            let filters_match = filters.iter().all(|(column, text)| {
                row_cells
                    .get(*column)
                    .is_some_and(|cell| cell.to_lowercase().contains(text.as_str()))
            });
            text_match && filters_match
        })
        .map(|(index, _)| index as i32)
        .collect()
}

/// The position of the column with id `id` in `column_ids`, or -1 when there is none (an empty `id` is none).
pub fn column_index(column_ids: &[String], id: &str) -> i32 {
    if id.is_empty() {
        return -1;
    }
    column_ids
        .iter()
        .position(|column| column == id)
        .map_or(-1, |index| index as i32)
}

/// The position of the row with id `id` in `row_ids`, or -1 when there is none (an empty `id` is none).
pub fn row_index(row_ids: &[String], id: &str) -> i32 {
    if id.is_empty() {
        return -1;
    }
    row_ids
        .iter()
        .position(|row| row == id)
        .map_or(-1, |index| index as i32)
}

/// The column indices in column order: the ids of `order` first (in that order), then the columns it does not name, in
/// their definition order. Ids that are not columns are ignored, and an id is listed once.
fn full_order(column_ids: &[String], order: &[String]) -> Vec<usize> {
    let mut placed = vec![false; column_ids.len()];
    let mut result = Vec::with_capacity(column_ids.len());
    for id in order {
        if let Some(index) = column_ids.iter().position(|column| column == id)
            && !placed[index]
        {
            placed[index] = true;
            result.push(index);
        }
    }
    for (index, done) in placed.iter().enumerate() {
        if !done {
            result.push(index);
        }
    }
    result
}

/// The per-column flags that decide the column layout: `pinnable` (a column may be pinned) and `hideable` (a column may be
/// hidden). They are parallel to the column ids.
pub struct ColumnFlags<'a> {
    pub pinnable: &'a [bool],
    pub hideable: &'a [bool],
}

/// The display order of the visible columns, as indices into `column_ids`. The left-pinned columns come first (in the
/// order of `left`), then the others in column order (see [`full_order`] and `order`), then the right-pinned columns (in
/// the order of `right`). A column pinned on both sides takes the left one. A column that is not pinnable is never pinned,
/// and a column that is not hideable stays shown whatever `hidden` says.
pub fn column_order(
    column_ids: &[String],
    order: &[String],
    left: &[String],
    right: &[String],
    hidden: &[String],
    flags: &ColumnFlags<'_>,
) -> Vec<i32> {
    let mut placed = hidden_flags(column_ids, hidden, flags);
    let mut result = Vec::with_capacity(column_ids.len());
    let position = |id: &String| column_ids.iter().position(|column| column == id);
    for id in left {
        if let Some(index) = position(id)
            && !placed[index]
            && flags.pinnable[index]
        {
            placed[index] = true;
            result.push(index as i32);
        }
    }
    let mut right_indices = Vec::new();
    for id in right {
        if let Some(index) = position(id)
            && !placed[index]
            && flags.pinnable[index]
            && !right_indices.contains(&index)
        {
            right_indices.push(index);
        }
    }
    for index in full_order(column_ids, order) {
        if !placed[index] && !right_indices.contains(&index) {
            placed[index] = true;
            result.push(index as i32);
        }
    }
    for index in right_indices {
        if !placed[index] {
            placed[index] = true;
            result.push(index as i32);
        }
    }
    result
}

/// Which columns count as placed before the layout: the hidden ones that may be hidden.
fn hidden_flags(column_ids: &[String], hidden: &[String], flags: &ColumnFlags<'_>) -> Vec<bool> {
    column_ids
        .iter()
        .enumerate()
        .map(|(index, id)| hidden.contains(id) && flags.hideable[index])
        .collect()
}

/// True when the column `id` is in `hidden`.
pub fn is_hidden(hidden: &[String], id: &str) -> bool {
    hidden.iter().any(|hidden_id| hidden_id == id)
}

/// The hidden column ids after the column `id` is shown or hidden: hidden becomes shown, and shown becomes hidden.
pub fn toggle_hidden(hidden: &[String], id: &str) -> Vec<String> {
    if hidden.iter().any(|hidden_id| hidden_id == id) {
        hidden
            .iter()
            .filter(|hidden_id| hidden_id.as_str() != id)
            .cloned()
            .collect()
    } else {
        let mut next = hidden.to_vec();
        next.push(id.to_string());
        next
    }
}

/// The column ids in column order after the column `from` is dragged onto the column `to`. The moved column takes the
/// place of `to`: it lands after `to` when it came from before it, and before `to` otherwise. Unknown ids leave the order
/// unchanged.
pub fn move_column(column_ids: &[String], order: &[String], from: &str, to: &str) -> Vec<String> {
    let mut ids: Vec<String> = full_order(column_ids, order)
        .into_iter()
        .map(|index| column_ids[index].clone())
        .collect();
    let (Some(from_at), Some(to_at)) = (
        ids.iter().position(|id| id == from),
        ids.iter().position(|id| id == to),
    ) else {
        return ids;
    };
    if from_at == to_at {
        return ids;
    }
    let moved = ids.remove(from_at);
    ids.insert(to_at, moved);
    ids
}

/// A page of `items` when they are paged `page_size` rows to a page. A `page_size` of 0 or less is no paging: every item is
/// on the one page. The index is clamped to the last page.
fn page_slice<T>(items: &[T], page_index: i32, page_size: i32) -> &[T] {
    let Ok(size) = usize::try_from(page_size) else {
        return items;
    };
    if size == 0 {
        return items;
    }
    let pages = items.len().div_ceil(size).max(1);
    let page = usize::try_from(page_index).unwrap_or(0).min(pages - 1);
    let start = (page * size).min(items.len());
    let end = (start + size).min(items.len());
    &items[start..end]
}

/// The matching row indices of a `matches` list (from [`matches`]), as usize.
fn hits_of(matches: &[i32]) -> Vec<usize> {
    matches
        .iter()
        .filter(|&&index| index >= 0)
        .map(|&index| index as usize)
        .collect()
}

/// The number of pages of the body rows (the matching rows that are not pinned), paged `page_size` rows to a page. A
/// `page_size` of 0 or less is one page. An empty body is one page too, so the Table always shows a page number.
pub fn page_count<T>(
    rows: &[T],
    cells: impl Fn(&T) -> Vec<String>,
    id: impl Fn(&T) -> String,
    matches: &[i32],
    pin_top: &[String],
    pin_bottom: &[String],
    page_size: i32,
) -> i32 {
    let Ok(size) = usize::try_from(page_size) else {
        return 1;
    };
    if size == 0 {
        return 1;
    }
    let parts = body(
        rows,
        &cells,
        &id,
        &hits_of(matches),
        -1,
        pin_top,
        pin_bottom,
        (0, 0),
    );
    let total = parts.groups.first().map_or(0, |(_, members)| members.len());
    total.div_ceil(size).max(1) as i32
}

/// The drawn body of a table, as row indices: the rows pinned to the top, the other matching rows by group, and the rows
/// pinned to the bottom. Without grouping, the other rows are one group and `grouped` is false.
struct Body {
    top: Vec<usize>,
    groups: Vec<(String, Vec<usize>)>,
    grouped: bool,
    bottom: Vec<usize>,
}

/// Splits the matching rows into the [`Body`] parts. A pinned row is the first matching row with its id (each row once).
/// The other rows are paged by `page` (see [`page_slice`]), then group by the cell at `group_column` (a column index, or
/// -1 for no grouping), in order of first appearance.
#[allow(clippy::too_many_arguments)]
fn body<T>(
    rows: &[T],
    cells: &impl Fn(&T) -> Vec<String>,
    id: &impl Fn(&T) -> String,
    hits: &[usize],
    group_column: i32,
    pin_top: &[String],
    pin_bottom: &[String],
    page: (i32, i32),
) -> Body {
    let find = |pin: &String, taken: &[usize]| {
        hits.iter()
            .copied()
            .find(|&index| !taken.contains(&index) && id(&rows[index]) == *pin)
    };
    let mut taken: Vec<usize> = Vec::new();
    for pin in pin_top {
        if let Some(index) = find(pin, &taken) {
            taken.push(index);
        }
    }
    let top = taken.clone();
    for pin in pin_bottom {
        if let Some(index) = find(pin, &taken) {
            taken.push(index);
        }
    }
    let bottom = taken[top.len()..].to_vec();
    let rest: Vec<usize> = hits
        .iter()
        .copied()
        .filter(|index| !taken.contains(index))
        .collect();
    let rest = page_slice(&rest, page.0, page.1).to_vec();
    match usize::try_from(group_column) {
        Ok(column) => {
            let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
            let mut position: HashMap<String, usize> = HashMap::new();
            for index in rest {
                let key = cells(&rows[index]).get(column).cloned().unwrap_or_default();
                let slot = match position.get(&key) {
                    Some(&slot) => slot,
                    None => {
                        groups.push((key.clone(), Vec::new()));
                        position.insert(key, groups.len() - 1);
                        groups.len() - 1
                    }
                };
                groups[slot].1.push(index);
            }
            Body {
                top,
                groups,
                grouped: true,
                bottom,
            }
        }
        Err(_) => Body {
            top,
            groups: vec![(String::new(), rest)],
            grouped: false,
            bottom,
        },
    }
}

/// The distinct values of the grouping column among the body rows, in the order the Table draws them. The Table draws
/// group `n` under the label `group_values(..)[n]`. An empty list when the table is not grouped.
#[allow(clippy::too_many_arguments)]
pub fn group_values<T>(
    rows: &[T],
    cells: impl Fn(&T) -> Vec<String>,
    id: impl Fn(&T) -> String,
    matches: &[i32],
    group_column: i32,
    pin_top: &[String],
    pin_bottom: &[String],
    page: (i32, i32),
) -> Vec<String> {
    let parts = body(
        rows,
        &cells,
        &id,
        &hits_of(matches),
        group_column,
        pin_top,
        pin_bottom,
        page,
    );
    if !parts.grouped {
        return Vec::new();
    }
    parts.groups.into_iter().map(|(value, _)| value).collect()
}

/// The list the Table draws below its fixed rows, in order, as indices into `rows`. A `-1` is the header, when
/// `header_in_list` is set and any row is drawn: the header is the first list item, so it scrolls with the rows. Each group
/// is a `-2 - n` (see [`group_values`]) followed by its rows, unless `collapsed` lists the group's value, which hides its
/// rows. The rows pinned to the top and bottom are not in the list (see [`pinned_split`]). No matching row gives an empty
/// list (the Table shows its empty state, with no header).
#[allow(clippy::too_many_arguments)]
pub fn list_items<T>(
    rows: &[T],
    cells: impl Fn(&T) -> Vec<String>,
    id: impl Fn(&T) -> String,
    matches: &[i32],
    header_in_list: bool,
    group_column: i32,
    pin_top: &[String],
    pin_bottom: &[String],
    page: (i32, i32),
    collapsed: &[String],
) -> Vec<i32> {
    let parts = body(
        rows,
        &cells,
        &id,
        &hits_of(matches),
        group_column,
        pin_top,
        pin_bottom,
        page,
    );
    let empty = parts.top.is_empty()
        && parts.bottom.is_empty()
        && parts.groups.iter().all(|(_, members)| members.is_empty());
    if empty {
        return Vec::new();
    }
    let mut items = Vec::new();
    if header_in_list {
        items.push(-1);
    }
    for (group, (value, members)) in parts.groups.iter().enumerate() {
        if parts.grouped {
            items.push(-2 - group as i32);
            if collapsed.contains(value) {
                continue;
            }
        }
        items.extend(members.iter().map(|&index| index as i32));
    }
    items
}

/// The matching rows pinned to the top and to the bottom, in pin order (indices into `rows`). A pinned row is drawn only
/// when it matches the filters, and each row is pinned once.
pub fn pinned_split<T>(
    rows: &[T],
    cells: impl Fn(&T) -> Vec<String>,
    id: impl Fn(&T) -> String,
    matches: &[i32],
    pin_top: &[String],
    pin_bottom: &[String],
) -> (Vec<i32>, Vec<i32>) {
    let parts = body(
        rows,
        &cells,
        &id,
        &hits_of(matches),
        -1,
        pin_top,
        pin_bottom,
        (0, 0),
    );
    (
        parts.top.iter().map(|&index| index as i32).collect(),
        parts.bottom.iter().map(|&index| index as i32).collect(),
    )
}

/// The rows of the fixed areas, in order: the header (-1, when `header` is set), the top rows, then the bottom rows.
pub fn pinned_rows(header: bool, top: &[i32], bottom: &[i32]) -> Vec<i32> {
    let mut items = Vec::with_capacity(usize::from(header) + top.len() + bottom.len());
    if header {
        items.push(-1);
    }
    items.extend_from_slice(top);
    items.extend_from_slice(bottom);
    items
}

/// The keyboard order of the drawn rows: the top rows, the list, then the bottom rows.
pub fn concat_items(top: &[i32], list: &[i32], bottom: &[i32]) -> Vec<i32> {
    top.iter().chain(list).chain(bottom).copied().collect()
}

/// The number of rows of each group, in the order of [`group_values`]. Empty when the table is not grouped. The counts are
/// of the paged body rows, so a group shows the rows that are drawn under it.
#[allow(clippy::too_many_arguments)]
pub fn group_counts<T>(
    rows: &[T],
    cells: impl Fn(&T) -> Vec<String>,
    id: impl Fn(&T) -> String,
    matches: &[i32],
    group_column: i32,
    pin_top: &[String],
    pin_bottom: &[String],
    page: (i32, i32),
) -> Vec<i32> {
    let parts = body(
        rows,
        &cells,
        &id,
        &hits_of(matches),
        group_column,
        pin_top,
        pin_bottom,
        page,
    );
    if !parts.grouped {
        return Vec::new();
    }
    parts
        .groups
        .iter()
        .map(|(_, members)| members.len() as i32)
        .collect()
}

/// The width of each visible column, in display order. `declared` holds each column's width, where 0 sizes it to the
/// content: the sized columns keep their width, and the others share what `available` leaves over. Each width is then
/// kept between its `min` and `max` (a 0 in either means no limit; `min` 0 falls back to nothing, `max` 0 to none).
pub fn column_widths(declared: &[f32], min: &[f32], max: &[f32], available: f32) -> Vec<f32> {
    let fixed: f32 = declared.iter().filter(|width| **width > 0.0).sum();
    let fluid = declared.iter().filter(|width| **width <= 0.0).count();
    let share = if fluid == 0 {
        0.0
    } else {
        (available - fixed).max(0.0) / fluid as f32
    };
    declared
        .iter()
        .enumerate()
        .map(|(index, &width)| {
            let mut value = if width > 0.0 { width } else { share };
            let lo = min.get(index).copied().unwrap_or(0.0);
            let hi = max.get(index).copied().unwrap_or(0.0);
            if lo > 0.0 {
                value = value.max(lo);
            }
            if hi > 0.0 {
                value = value.min(hi);
            }
            value
        })
        .collect()
}

/// The sum of the widths.
pub fn total_width(widths: &[f32]) -> f32 {
    widths.iter().sum()
}

/// How many visible columns are pinned to the left and to the right, as `[left, right]`. The counts follow [`column_order`]:
/// a hidden column is not counted, and a column pinned on both sides counts on the left only.
pub fn column_pin_counts(
    column_ids: &[String],
    left: &[String],
    right: &[String],
    hidden: &[String],
    flags: &ColumnFlags<'_>,
) -> Vec<i32> {
    let mut placed = hidden_flags(column_ids, hidden, flags);
    let position = |id: &String| column_ids.iter().position(|column| column == id);
    let mut left_count = 0;
    for id in left {
        if let Some(index) = position(id)
            && !placed[index]
            && flags.pinnable[index]
        {
            placed[index] = true;
            left_count += 1;
        }
    }
    let mut right_count = 0;
    for id in right {
        if let Some(index) = position(id)
            && !placed[index]
            && flags.pinnable[index]
        {
            placed[index] = true;
            right_count += 1;
        }
    }
    vec![left_count, right_count]
}

/// The x of each visible column in a row, in display order. The first `left` columns are pinned to the left edge: they
/// keep their place while the row scrolls, so `scroll` (how far the body is scrolled right) is added to them. The last
/// `right` columns are pinned to the right edge of a `view` wide body, so they stay flush with it. The rest sit at their
/// left edge in the row. The row itself is scrolled by `-scroll`, so a column at its natural edge moves with the body.
pub fn column_cell_x(
    widths: &[f32],
    left: usize,
    right: usize,
    scroll: f32,
    view: f32,
) -> Vec<f32> {
    let count = widths.len();
    let right_start = count.saturating_sub(right);
    let mut out = vec![0.0; count];
    let mut edge = 0.0;
    for index in 0..count {
        if index < left {
            out[index] = edge + scroll;
            edge += widths[index];
        } else if index >= right_start {
            let after: f32 = widths[index + 1..].iter().sum();
            out[index] = view - after - widths[index] + scroll;
        } else {
            out[index] = edge;
            edge += widths[index];
        }
    }
    out
}

/// The display positions in the order their cells are drawn: the unpinned ones first, then the left-pinned, then the
/// right-pinned, so a pinned cell is drawn over the scrolled cells under it.
pub fn column_draw_order(count: usize, left: usize, right: usize) -> Vec<i32> {
    let left = left.min(count);
    let right_start = count.saturating_sub(right).max(left);
    (left..right_start)
        .chain(0..left)
        .chain(right_start..count)
        .map(|index| index as i32)
        .collect()
}

/// The display position of the column whose span (`xs[i]` to `xs[i] + widths[i]`) holds `x`, or -1 when none does.
pub fn column_at(xs: &[f32], widths: &[f32], x: f32) -> i32 {
    xs.iter()
        .zip(widths)
        .position(|(&left, &width)| x >= left && x < left + width)
        .map_or(-1, |index| index as i32)
}

/// The cells one row draws, by display position, for its spans. `display_ids` are the column ids in display order, and
/// `spans` are the row's (column id, colspan) pairs. The result holds, for each display position, the number of columns its
/// cell covers: 1 for a plain cell, more for the cell a span starts, and 0 for a cell a span covers (not drawn). A span
/// stops at a cell another span starts or covers, and a span from an unknown column is ignored.
pub fn span_plan(display_ids: &[String], spans: &[(String, i32)]) -> Vec<i32> {
    let count = display_ids.len();
    let mut plan = vec![1; count];
    let mut taken = vec![false; count];
    for (id, colspan) in spans {
        let Some(start) = display_ids.iter().position(|column| column == id) else {
            continue;
        };
        if taken[start] {
            continue;
        }
        let wanted = (*colspan).max(1) as usize;
        let mut len = 1;
        while len < wanted && start + len < count && !taken[start + len] {
            len += 1;
        }
        taken[start] = true;
        plan[start] = len as i32;
        for covered in start + 1..start + len {
            taken[covered] = true;
            plan[covered] = 0;
        }
    }
    plan
}

/// The width of each drawn cell, by display position, for a row's span plan (see [`span_plan`]). A cell a span covers has
/// width 0, and a span's cell is as wide as the columns it covers.
pub fn span_widths(widths: &[f32], plan: &[i32]) -> Vec<f32> {
    (0..widths.len())
        .map(|position| {
            let cols = plan.get(position).copied().unwrap_or(1);
            if cols <= 0 {
                return 0.0;
            }
            let end = (position + cols as usize).min(widths.len());
            widths[position..end].iter().sum()
        })
        .collect()
}

/// The footer value of a column over its matching rows: `kind` is 0 for none (an empty text), 1 for count (the non-empty
/// cells), and 2 to 5 for the sum, the average, the minimum and the maximum of the numeric cells. A column with no numbers
/// has an empty value for the numeric kinds.
pub fn aggregate(values: &[String], kind: i32) -> String {
    if kind == 1 {
        return values
            .iter()
            .filter(|value| !value.is_empty())
            .count()
            .to_string();
    }
    let numbers: Vec<f64> = values
        .iter()
        .filter_map(|value| value.trim().parse::<f64>().ok())
        .filter(|value| value.is_finite())
        .collect();
    if numbers.is_empty() {
        return String::new();
    }
    let result = match kind {
        2 => numbers.iter().sum::<f64>(),
        3 => numbers.iter().sum::<f64>() / numbers.len() as f64,
        4 => numbers.iter().copied().fold(f64::INFINITY, f64::min),
        5 => numbers.iter().copied().fold(f64::NEG_INFINITY, f64::max),
        _ => return String::new(),
    };
    format_number(result)
}

fn format_number(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{}", value as i64)
    } else {
        format!("{value:.2}")
    }
}

/// The new selection after a pick of row `target` (an index into `rows`, or -1 for none). `shown` is the drawn order from
/// [`concat_items`]. A plain pick selects only that row. Ctrl toggles it and keeps the others. Shift selects the rows from
/// `anchor` to `target` in the drawn order (a plain pick when there is no anchor in view). Disabled rows are never selected.
#[allow(clippy::too_many_arguments)]
pub fn selection_ids<T>(
    rows: &[T],
    id: impl Fn(&T) -> String,
    disabled: impl Fn(&T) -> bool,
    shown: &[i32],
    selected: &[String],
    anchor: i32,
    target: i32,
    shift: bool,
    ctrl: bool,
) -> Vec<String> {
    let Some(row) = usize::try_from(target).ok().and_then(|t| rows.get(t)) else {
        return selected.to_vec();
    };
    if disabled(row) {
        return selected.to_vec();
    }
    let target_id = id(row);
    let order: Vec<usize> = shown
        .iter()
        .filter(|&&i| i >= 0)
        .map(|&i| i as usize)
        .collect();
    if shift {
        let from = usize::try_from(anchor)
            .ok()
            .and_then(|a| order.iter().position(|&i| i == a));
        let to = order.iter().position(|&i| i == target as usize);
        if let (Some(from), Some(to)) = (from, to) {
            let (lo, hi) = (from.min(to), from.max(to));
            return order[lo..=hi]
                .iter()
                .filter_map(|&i| rows.get(i))
                .filter(|r| !disabled(r))
                .map(id)
                .collect();
        }
        return vec![target_id];
    }
    if ctrl {
        let mut next: Vec<String> = selected.to_vec();
        match next.iter().position(|s| *s == target_id) {
            Some(index) => {
                next.remove(index);
            }
            None => next.push(target_id),
        }
        return next;
    }
    vec![target_id]
}

/// True when any row has an icon, so the icon column keeps its space on every row.
pub fn any_icon<T>(rows: &[T], icon: impl Fn(&T) -> String) -> bool {
    rows.iter().any(|row| !icon(row).is_empty())
}

/// The table as CSV: a line of the column headers, then one line per row, with `\n` line ends. A field with a comma, a
/// quote or a line break is quoted, and its quotes are doubled.
pub fn export_csv(headers: &[String], rows: &[Vec<String>]) -> String {
    let mut out = String::new();
    push_csv_line(&mut out, headers);
    for row in rows {
        push_csv_line(&mut out, row);
    }
    out
}

fn push_csv_line(out: &mut String, fields: &[String]) {
    for (index, field) in fields.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        if field.contains([',', '"', '\n', '\r']) {
            out.push('"');
            out.push_str(&field.replace('"', "\"\""));
            out.push('"');
        } else {
            out.push_str(field);
        }
    }
    out.push('\n');
}

/// The table as JSON: an array with one object per row, keyed by the column headers. Every value is a string. A cell
/// the row lacks is an empty string.
pub fn export_json(headers: &[String], rows: &[Vec<String>]) -> String {
    let mut out = String::from("[");
    for (row_index, row) in rows.iter().enumerate() {
        if row_index > 0 {
            out.push(',');
        }
        out.push('{');
        for (column, header) in headers.iter().enumerate() {
            if column > 0 {
                out.push(',');
            }
            push_json_string(&mut out, header);
            out.push(':');
            push_json_string(&mut out, row.get(column).map_or("", String::as_str));
        }
        out.push('}');
    }
    out.push(']');
    out
}

fn push_json_string(out: &mut String, text: &str) {
    out.push('"');
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// The rows sorted by the keys in priority order. `cell(row, column)` gives the text of a row's cell in a column, and each
/// key is (column index, descending). Rows equal on every key keep their order, also when descending. Nulls and text sort
/// as in [`SortKey`]. With no keys the rows keep their order. The input is not changed.
pub fn sort_rows<T: Clone>(
    rows: &[T],
    cell: impl Fn(&T, usize) -> String,
    keys: &[(usize, bool)],
) -> Vec<T> {
    if keys.is_empty() {
        return rows.to_vec();
    }
    let mut keyed: Vec<(Vec<SortKey>, usize)> = rows
        .iter()
        .enumerate()
        .map(|(index, row)| {
            let parts = keys
                .iter()
                .map(|(column, _)| SortKey::of(&cell(row, *column)))
                .collect();
            (parts, index)
        })
        .collect();
    keyed.sort_by(|a, b| {
        for (position, (_, descending)) in keys.iter().enumerate() {
            let ordering = a.0[position].compare(&b.0[position]);
            if ordering != Ordering::Equal {
                return if *descending {
                    ordering.reverse()
                } else {
                    ordering
                };
            }
        }
        Ordering::Equal
    });
    keyed
        .into_iter()
        .map(|(_, index)| rows[index].clone())
        .collect()
}

/// Applies a pick to the selection flags of a list or table. `ctrl` toggles the row. `shift` selects every row from the
/// anchor to the row (replacing the selection), and keeps the anchor. A plain pick selects only the row and makes it the
/// anchor. In single mode a pick selects only the row; a toggle (`ctrl`) on a selected row clears it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub mode: SelectionMode,
    anchor: Option<usize>,
}

impl Selection {
    pub fn new(mode: SelectionMode) -> Selection {
        Selection { mode, anchor: None }
    }

    /// The row a shift-pick extends from, or `None` before any pick (and after a sort).
    pub fn anchor(&self) -> Option<usize> {
        self.anchor
    }

    /// Forgets the anchor. Call it after a sort, which changes the row order.
    pub fn reset_anchor(&mut self) {
        self.anchor = None;
    }

    pub fn pick(&mut self, flags: &mut [bool], index: usize, shift: bool, ctrl: bool) {
        if index >= flags.len() {
            return;
        }
        match self.mode {
            SelectionMode::Single => {
                if ctrl && flags[index] {
                    flags[index] = false;
                } else {
                    flags.fill(false);
                    flags[index] = true;
                }
                self.anchor = Some(index);
            }
            SelectionMode::Multi => {
                if let Some(anchor) = self.anchor.filter(|&a| a < flags.len()).filter(|_| shift) {
                    flags.fill(false);
                    let (from, to) = (anchor.min(index), anchor.max(index));
                    flags[from..=to].fill(true);
                    return;
                }
                if ctrl {
                    flags[index] = !flags[index];
                } else {
                    flags.fill(false);
                    flags[index] = true;
                }
                self.anchor = Some(index);
            }
        }
    }
}

/// The width of a column after a drag, kept between its `min` and `max` (0 means no limit on that side), and never below
/// [`MIN_COLUMN_WIDTH`] when there is no `min`.
pub fn clamp_width(width: f32) -> f32 {
    width.max(MIN_COLUMN_WIDTH)
}

/// The column names of the sample Table.
pub const SAMPLE_COLUMNS: [&str; 4] = ["Name", "Team", "Status", "Score"];

const TEAMS: [&str; 5] = ["Design", "Platform", "Support", "Growth", "Finance"];
const STATUSES: [&str; 3] = ["Open", "Review", "Done"];

/// `count` generated rows of the sample Table, one cell per column in [`SAMPLE_COLUMNS`]. The names are `Item 00001`
/// and up. The scores are `(index * 37) % 1000`, so they are numbers in a shuffled order. Deterministic.
pub fn sample_rows(count: usize) -> Vec<[String; 4]> {
    (0..count)
        .map(|index| {
            [
                format!("Item {:05}", index + 1),
                TEAMS[index % TEAMS.len()].to_string(),
                STATUSES[(index / 3) % STATUSES.len()].to_string(),
                ((index * 37) % 1000).to_string(),
            ]
        })
        .collect()
}

/// The labels of the sample List: `Entry 00001` and up.
pub fn sample_list_labels(count: usize) -> Vec<String> {
    (0..count)
        .map(|index| format!("Entry {:05}", index + 1))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(rows: &[&str]) -> Vec<String> {
        rows.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_new_column_sorts_ascending_and_the_same_column_flips() {
        let first = SortState::default().request(2);
        assert_eq!(
            first,
            SortState {
                column: Some(2),
                descending: false
            }
        );
        let second = first.request(2);
        assert_eq!(
            second,
            SortState {
                column: Some(2),
                descending: true
            }
        );
        let third = second.request(2);
        assert!(!third.descending, "a third click sorts ascending again");
    }

    #[test]
    fn a_header_click_cycles_one_key_and_shift_adds_keys() {
        let keys = sort_next(&[], "name", false);
        assert_eq!(keys, vec![("name".to_string(), false)]);
        let keys = sort_next(&keys, "name", false);
        assert_eq!(keys, vec![("name".to_string(), true)]);
        assert!(sort_next(&keys, "name", false).is_empty());
        let keys = sort_next(&[("name".into(), false)], "team", true);
        assert_eq!(
            keys,
            vec![("name".to_string(), false), ("team".to_string(), false)]
        );
        let keys = sort_next(&keys, "name", true);
        assert_eq!(
            keys,
            vec![("name".to_string(), true), ("team".to_string(), false)]
        );
        let keys = sort_next(&keys, "name", true);
        assert_eq!(keys, vec![("team".to_string(), false)]);
        assert_eq!(sort_direction(&keys, "team"), 1);
        assert_eq!(sort_direction(&keys, "name"), 0);
    }

    #[test]
    fn numbers_sort_by_value_and_before_text() {
        let rows = names(&["10", "9", "x", "2", "", "NaN", "apple"]);
        let sorted = sort_rows(&rows, |r, _| r.clone(), &[(0, false)]);
        assert_eq!(sorted, names(&["2", "9", "10", "", "apple", "NaN", "x"]));
    }

    #[test]
    fn numbers_wrapped_in_symbols_sort_by_value_but_titles_stay_text() {
        let rows = names(&["★ 10", "★ 9", "$3.50", "75%"]);
        let sorted = sort_rows(&rows, |r, _| r.clone(), &[(0, false)]);
        assert_eq!(sorted, names(&["$3.50", "★ 9", "★ 10", "75%"]));
        let titles = names(&["Alien 3", "Alien", "Brave"]);
        let sorted = sort_rows(&titles, |r, _| r.clone(), &[(0, false)]);
        assert_eq!(sorted, names(&["Alien", "Alien 3", "Brave"]));
    }

    #[test]
    fn text_sorts_case_insensitively_and_descending_reverses() {
        let rows = names(&["beta", "Alpha", "gamma"]);
        let asc = sort_rows(&rows, |r, _| r.clone(), &[(0, false)]);
        assert_eq!(asc, names(&["Alpha", "beta", "gamma"]));
        let desc = sort_rows(&rows, |r, _| r.clone(), &[(0, true)]);
        assert_eq!(desc, names(&["gamma", "beta", "Alpha"]));
    }

    #[test]
    fn equal_keys_keep_their_order_in_both_directions() {
        let rows = vec![("a", 1), ("b", 2), ("c", 1), ("d", 2)];
        let asc = sort_rows(&rows, |r, _| r.1.to_string(), &[(0, false)]);
        assert_eq!(asc, vec![("a", 1), ("c", 1), ("b", 2), ("d", 2)]);
        let desc = sort_rows(&rows, |r, _| r.1.to_string(), &[(0, true)]);
        assert_eq!(desc, vec![("b", 2), ("d", 2), ("a", 1), ("c", 1)]);
    }

    #[test]
    fn a_second_key_breaks_ties_of_the_first() {
        let rows = vec![("a", "x", 2), ("b", "y", 1), ("c", "x", 1)];
        let sorted = sort_rows(
            &rows,
            |r, column| {
                if column == 0 {
                    r.1.to_string()
                } else {
                    r.2.to_string()
                }
            },
            &[(0, false), (1, false)],
        );
        assert_eq!(sorted, vec![("c", "x", 1), ("a", "x", 2), ("b", "y", 1)]);
    }

    #[test]
    fn filters_keep_the_rows_that_match_every_column() {
        let rows = vec![
            vec!["Ann".to_string(), "Design".to_string()],
            vec!["Ben".to_string(), "Design".to_string()],
        ];
        let cells = |r: &Vec<String>| r.clone();
        assert_eq!(matches(&rows, cells, "", &[]), vec![0, 1]);
        assert_eq!(matches(&rows, cells, "ann", &[]), vec![0]);
        assert_eq!(matches(&rows, cells, "", &[(0, "b".into())]), vec![1]);
        assert_eq!(
            matches(
                &rows,
                cells,
                "design",
                &[(0, "a".into()), (1, "des".into())]
            ),
            vec![0]
        );
        assert_eq!(matches(&rows, cells, "", &[(0, "".into())]), vec![0, 1]);
    }

    #[test]
    fn a_plain_pick_selects_only_that_row() {
        let mut sel = Selection::new(SelectionMode::Multi);
        let mut flags = vec![false; 5];
        sel.pick(&mut flags, 1, false, false);
        sel.pick(&mut flags, 3, false, false);
        assert_eq!(flags, vec![false, false, false, true, false]);
        assert_eq!(sel.anchor(), Some(3));
    }

    #[test]
    fn ctrl_toggles_and_keeps_the_others() {
        let mut sel = Selection::new(SelectionMode::Multi);
        let mut flags = vec![false; 4];
        sel.pick(&mut flags, 0, false, true);
        sel.pick(&mut flags, 2, false, true);
        assert_eq!(flags, vec![true, false, true, false]);
        sel.pick(&mut flags, 0, false, true);
        assert_eq!(flags, vec![false, false, true, false]);
    }

    #[test]
    fn shift_selects_the_range_from_the_anchor_and_keeps_it() {
        let mut sel = Selection::new(SelectionMode::Multi);
        let mut flags = vec![false; 6];
        sel.pick(&mut flags, 4, false, false);
        sel.pick(&mut flags, 1, true, false);
        assert_eq!(flags, vec![false, true, true, true, true, false]);
        assert_eq!(
            sel.anchor(),
            Some(4),
            "the anchor stays where the range began"
        );
        sel.pick(&mut flags, 5, true, false);
        assert_eq!(flags, vec![false, false, false, false, true, true]);
    }

    #[test]
    fn shift_without_an_anchor_is_a_plain_pick() {
        let mut sel = Selection::new(SelectionMode::Multi);
        let mut flags = vec![true, false, false];
        sel.pick(&mut flags, 2, true, false);
        assert_eq!(flags, vec![false, false, true]);
    }

    #[test]
    fn single_mode_keeps_one_row_and_a_toggle_clears_it() {
        let mut sel = Selection::new(SelectionMode::Single);
        let mut flags = vec![false; 3];
        sel.pick(&mut flags, 0, false, false);
        sel.pick(&mut flags, 2, true, true);
        assert_eq!(
            flags,
            vec![false, false, true],
            "shift and ctrl do not add rows in single mode"
        );
        sel.pick(&mut flags, 2, false, true);
        assert_eq!(flags, vec![false, false, false]);
    }

    #[test]
    fn picks_outside_the_list_do_nothing() {
        let mut sel = Selection::new(SelectionMode::Multi);
        let mut flags = vec![false; 2];
        sel.pick(&mut flags, 2, false, false);
        assert_eq!(flags, vec![false, false]);
        assert_eq!(sel.anchor(), None);
    }

    #[test]
    fn reset_anchor_forgets_the_range_start() {
        let mut sel = Selection::new(SelectionMode::Multi);
        let mut flags = vec![false; 3];
        sel.pick(&mut flags, 1, false, false);
        sel.reset_anchor();
        sel.pick(&mut flags, 2, true, false);
        assert_eq!(
            flags,
            vec![false, false, true],
            "no anchor, so shift is a plain pick"
        );
    }

    #[test]
    fn widths_respect_min_and_max_and_share_the_rest() {
        let widths = column_widths(
            &[100.0, 0.0, 0.0],
            &[0.0, 80.0, 0.0],
            &[300.0, 0.0, 120.0],
            400.0,
        );
        assert_eq!(widths, vec![100.0, 150.0, 120.0]);
        assert_eq!(column_widths(&[0.0], &[0.0], &[0.0], 200.0), vec![200.0]);
    }

    #[test]
    fn a_span_covers_the_columns_after_its_start() {
        let ids: Vec<String> = ["a", "b", "c", "d"].iter().map(|s| s.to_string()).collect();
        let plan = span_plan(&ids, &[("b".to_string(), 2)]);
        assert_eq!(plan, vec![1, 2, 0, 1]);
        assert_eq!(
            span_widths(&[10.0, 20.0, 30.0, 40.0], &plan),
            vec![10.0, 50.0, 0.0, 40.0]
        );
        let overrun = span_plan(&ids, &[("d".to_string(), 5)]);
        assert_eq!(overrun, vec![1, 1, 1, 1]);
    }

    #[test]
    fn footer_aggregates_over_the_numbers_and_counts_the_cells() {
        let values = names(&["2", "4", "", "x"]);
        assert_eq!(aggregate(&values, 1), "3");
        assert_eq!(aggregate(&values, 2), "6");
        assert_eq!(aggregate(&values, 3), "3");
        assert_eq!(aggregate(&values, 4), "2");
        assert_eq!(aggregate(&values, 5), "4");
        assert_eq!(aggregate(&names(&["1", "2"]), 3), "1.50");
        assert_eq!(aggregate(&names(&["x"]), 2), "");
        assert_eq!(aggregate(&values, 0), "");
    }

    #[test]
    fn width_never_goes_below_the_minimum() {
        assert_eq!(clamp_width(200.0), 200.0);
        assert_eq!(clamp_width(10.0), MIN_COLUMN_WIDTH);
        assert_eq!(clamp_width(-40.0), MIN_COLUMN_WIDTH);
    }

    #[test]
    fn sample_rows_are_generated_and_deterministic() {
        let rows = sample_rows(10_000);
        assert_eq!(rows.len(), 10_000);
        assert_eq!(rows[0][0], "Item 00001");
        assert_eq!(rows[9_999][0], "Item 10000");
        assert_eq!(rows[1][3], "37");
        assert_eq!(rows, sample_rows(10_000));
        let labels = sample_list_labels(3);
        assert_eq!(labels, vec!["Entry 00001", "Entry 00002", "Entry 00003"]);
    }
}
