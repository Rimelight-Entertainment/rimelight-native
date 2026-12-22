//! Plain rules of the Accordion component (spec `Accordion`). `AccordionModel.toggled` is the multiple-mode toggle: the open
//! values with `key` removed when it is there, else with `key` added. `wire_ui!` exposes it as the `AccordionModel` global.

/// The open values after a press on `key` in multiple mode.
pub fn toggled(value: &[String], key: &str) -> Vec<String> {
    if value.iter().any(|open| open == key) {
        value
            .iter()
            .filter(|open| open.as_str() != key)
            .cloned()
            .collect()
    } else {
        let mut next = value.to_vec();
        next.push(key.to_string());
        next
    }
}

#[cfg(test)]
mod tests {
    use super::toggled;

    #[test]
    fn toggles_a_key_in_and_out() {
        let open = vec!["a".to_string()];
        assert_eq!(toggled(&open, "b"), vec!["a".to_string(), "b".to_string()]);
        assert_eq!(toggled(&open, "a"), Vec::<String>::new());
    }
}
