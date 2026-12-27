//! Plain-Rust rules of the InputMenu's multiple selection. The InputMenu keeps its chosen values as one string, joined with
//! ",", and these functions read and change that string: toggling an item, testing whether an item is chosen, and the
//! labels of the chosen items for the trigger. The `InputMenuNav` global of `rimelight_ui/ui/components/input-menu.slint`
//! is wired to them by [`crate::wire_ui!`], which every app and the gallery expand.
//!
//! A value that contains "," cannot be told apart from two values; the InputMenu's values are expected to be plain tokens.

/// The chosen values of `value`, in order. Empty pieces (an empty value, a doubled or trailing ",") are dropped.
fn chosen(value: &str) -> Vec<&str> {
    value.split(',').filter(|piece| !piece.is_empty()).collect()
}

/// True when `item` is one of the chosen values in `value`.
pub fn has(value: &str, item: &str) -> bool {
    chosen(value).contains(&item)
}

/// `value` with `item` toggled: removed when it is chosen, added at the end when it is not. The result is joined with ",".
pub fn toggle(value: &str, item: &str) -> String {
    let mut list: Vec<&str> = chosen(value);
    match list.iter().position(|chosen_item| *chosen_item == item) {
        Some(at) => {
            list.remove(at);
        }
        None => list.push(item),
    }
    list.join(",")
}

/// The labels of the chosen items, joined with ", ", in the items' order. `options` is each item as (value, label). An
/// item whose value is not chosen is left out, and a chosen value with no item adds nothing.
pub fn labels(options: &[(String, String)], value: &str) -> String {
    let picked = chosen(value);
    options
        .iter()
        .filter(|(item_value, _)| picked.contains(&item_value.as_str()))
        .map(|(_, label)| label.as_str())
        .collect::<Vec<&str>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options() -> Vec<(String, String)> {
        vec![
            ("a".to_string(), "Apple".to_string()),
            ("b".to_string(), "Banana".to_string()),
            ("c".to_string(), "Cherry".to_string()),
        ]
    }

    #[test]
    fn has_finds_chosen_values_only() {
        assert!(has("a,c", "c"));
        assert!(!has("a,c", "b"));
        assert!(!has("", "a"));
    }

    #[test]
    fn toggle_adds_at_the_end_and_removes_when_chosen() {
        assert_eq!(toggle("", "a"), "a");
        assert_eq!(toggle("a", "b"), "a,b");
        assert_eq!(toggle("a,b", "a"), "b");
        assert_eq!(toggle("a", "a"), "");
    }

    #[test]
    fn labels_follow_the_items_order() {
        assert_eq!(labels(&options(), "c,a"), "Apple, Cherry");
        assert_eq!(labels(&options(), ""), "");
        assert_eq!(labels(&options(), "z"), "");
    }
}
