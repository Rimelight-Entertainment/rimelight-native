//! The options of the LocaleSelector: each locale as a select row, labelled with its own name when the locale has one and
//! with its code when it has none. The native side has no Intl, so the names come from the caller's `LocaleItem.label`.

/// The label of a locale row: `label` when it is not empty, else `code`.
pub fn locale_label(label: &str, code: &str) -> String {
    if label.trim().is_empty() {
        code.to_string()
    } else {
        label.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::locale_label;

    #[test]
    fn the_label_falls_back_to_the_code() {
        assert_eq!(locale_label("Deutsch", "de"), "Deutsch");
        assert_eq!(locale_label("  ", "de"), "de");
        assert_eq!(locale_label("", "pt-BR"), "pt-BR");
    }
}
