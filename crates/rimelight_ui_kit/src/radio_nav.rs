//! Plain-Rust rules of the RadioGroup. The Slint RadioGroup draws its options; these functions decide which option the value
//! selects, which option the keyboard focus starts on, and where an arrow key moves the selection (skipping unusable
//! options and wrapping at the ends). The `RadioNav` global of `rimelight_ui/ui/components/radio-group.slint` is wired to
//! them by [`crate::wire_ui!`], which every app and the gallery expand.
//!
//! An option is given as `(value, disabled)`. The group's own `disabled` flag makes every option unusable.

/// The index of the option whose value is `value`, or -1 when none has it.
pub fn index_of(options: &[(String, bool)], value: &str) -> i32 {
    options
        .iter()
        .position(|(v, _)| v == value)
        .map_or(-1, |i| i as i32)
}

/// The first usable option, or -1 when the group is disabled or no option is usable.
pub fn first_enabled(options: &[(String, bool)], group_disabled: bool) -> i32 {
    if group_disabled {
        return -1;
    }
    options
        .iter()
        .position(|(_, disabled)| !disabled)
        .map_or(-1, |i| i as i32)
}

/// The next usable option from `start` in direction `dir` (1 or -1), wrapping at the ends. -1 when the group is disabled,
/// or when no option other than `start` is usable (the starting option itself is not returned).
pub fn next_enabled(options: &[(String, bool)], start: i32, dir: i32, group_disabled: bool) -> i32 {
    let len = options.len() as i64;
    if group_disabled || len == 0 {
        return -1;
    }
    let dir = if dir < 0 { -1 } else { 1 };
    for step in 1..len {
        let k = (start as i64 + step * dir).rem_euclid(len) as usize;
        if !options[k].1 {
            return k as i32;
        }
    }
    -1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opts(items: &[(&str, bool)]) -> Vec<(String, bool)> {
        items.iter().map(|(v, d)| (v.to_string(), *d)).collect()
    }

    #[test]
    fn finds_value_and_first_usable() {
        let o = opts(&[("a", true), ("b", false), ("c", false)]);
        assert_eq!(index_of(&o, "c"), 2);
        assert_eq!(index_of(&o, "z"), -1);
        assert_eq!(first_enabled(&o, false), 1);
        assert_eq!(first_enabled(&o, true), -1);
    }

    #[test]
    fn next_skips_disabled_and_wraps() {
        let o = opts(&[("a", false), ("b", true), ("c", false)]);
        assert_eq!(next_enabled(&o, 0, 1, false), 2);
        assert_eq!(next_enabled(&o, 2, 1, false), 0);
        assert_eq!(next_enabled(&o, 0, -1, false), 2);
        assert_eq!(next_enabled(&o, 0, 1, true), -1);
    }

    #[test]
    fn no_other_usable_option_gives_minus_one() {
        let o = opts(&[("a", false), ("b", true)]);
        assert_eq!(next_enabled(&o, 0, 1, false), -1);
    }
}
