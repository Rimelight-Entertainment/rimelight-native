//! Plain-Rust rules of the chat components. The Slint ChatPrompt decides whether a submit is blank and calls back with the text
//! as typed. Slint 1.19 has no string trim, so the text a conversation receives is trimmed here, as the web ChatPrompt trims
//! before it calls `onSubmit`. The app applies [`submitted_text`] in its submit handler.

/// The text a prompt submits: the text without its leading and trailing whitespace, or `None` when nothing is left (a blank
/// prompt is never submitted).
pub fn submitted_text(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::submitted_text;

    #[test]
    fn trims_leading_and_trailing_whitespace() {
        assert_eq!(
            submitted_text("  hello there \n"),
            Some("hello there".to_string())
        );
    }

    #[test]
    fn keeps_inner_line_breaks() {
        assert_eq!(submitted_text("a\n  b"), Some("a\n  b".to_string()));
    }

    #[test]
    fn blank_text_is_never_submitted() {
        assert_eq!(submitted_text(""), None);
        assert_eq!(submitted_text(" \t\r\n "), None);
    }
}
