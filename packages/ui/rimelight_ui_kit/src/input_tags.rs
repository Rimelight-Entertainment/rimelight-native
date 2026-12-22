//! Plain rules of the InputTags component (spec `InputTags`): adding and removing tags, the trimmed entry text, and the
//! overflow label. Slint has no array push, so the list work is here. `wire_ui!` exposes these as the `InputTagsModel`
//! global. The tag type is generic here: the macro passes the generated `TagItem`.

/// The entry text with its surrounding blanks removed.
pub fn trimmed(text: &str) -> String {
    text.trim().to_string()
}

/// The overflow label: `template` with `{count}` replaced by `count`.
pub fn more_label(template: &str, count: i32) -> String {
    template.replace("{count}", &count.to_string())
}

/// The tags with `tag` added at the end. Duplicates are kept, as the web field keeps them.
pub fn append<T: Clone>(tags: &[T], tag: T) -> Vec<T> {
    let mut next = tags.to_vec();
    next.push(tag);
    next
}

/// The tags without the one at `index` (unchanged when `index` is out of range).
pub fn remove_at<T: Clone>(tags: &[T], index: i32) -> Vec<T> {
    tags.iter()
        .enumerate()
        .filter(|(i, _)| *i as i32 != index)
        .map(|(_, t)| t.clone())
        .collect()
}
