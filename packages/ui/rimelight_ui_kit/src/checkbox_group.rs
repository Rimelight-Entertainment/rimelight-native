//! Plain rules of the CheckboxGroup component (spec `CheckboxGroup`): which values are checked, and the next list after
//! one item is toggled. Slint has no array push, so the list work is here. `wire_ui!` exposes these as the
//! `CheckboxGroupModel` global.

/// True when `item` is one of the checked values.
pub fn includes(value: &[String], item: &str) -> bool {
    value.iter().any(|v| v == item)
}

/// The checked values after `item` is set to `checked`. Checking appends the item, in the order the user checked it, and
/// does nothing when the item is already checked or when `max` is reached (0 means no limit). Unchecking removes it.
pub fn next_value(value: &[String], item: &str, checked: bool, max: i32) -> Vec<String> {
    if !checked {
        return value
            .iter()
            .filter(|v| v.as_str() != item)
            .cloned()
            .collect();
    }
    if includes(value, item) || (max > 0 && value.len() as i32 >= max) {
        return value.to_vec();
    }
    let mut next = value.to_vec();
    next.push(item.to_string());
    next
}
