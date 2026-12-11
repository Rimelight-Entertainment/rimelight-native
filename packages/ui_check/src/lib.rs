//! Compile check for `rimelight_ui`. The crate exists so that every component in the library is type-checked by the
//! Slint compiler. It has no runtime behaviour and is not shipped (`publish = false`).
//!
//! The generated `CheckWindow` (ui/main.slint) instantiates every exported component once. The headless test in
//! `tests/compile.rs` creates it on the testing backend.
//!
//! The utility rule: the utility strings in `.slint` files (the extra argument of `Ui.box`, `Ui.text` and `Ui.layout`,
//! `class:` values and the strings of `ui:` slot blocks) must stay inside the shared subset. The classifier is
//! `rimelight_ui_kit::ui::check_token`, the same decisions the resolver makes, so there is no copy here to drift.

// Slint generated code contains unsafe vtable statics. Only this module may allow it.
#[allow(unsafe_code)]
mod generated {
    slint::include_modules!();
}

pub use generated::*;

use rimelight_ui_kit::ui::{Problem, check_token};

/// The fourth argument of `Ui.box(component, slot, variants, extra, state, ...)` (also `Ui.text` and `Ui.layout`).
const EXTRA_ARGUMENT: usize = 3;

/// Paths (relative to the repository root, `/` separators) whose utility strings fail the check. Every other file is
/// reported but does not fail. Phase 5 adds a tier's paths here when its components migrate (design README phase 2
/// step 4, and the report-then-failing plan in phase 4 and 5).
pub const FAILING_PATHS: &[&str] = &[
    "packages/ui/rimelight_ui/ui/spike/",
    "packages/gallery/ui/spike-",
];

/// Whether a repository-relative path (with `/` separators) is in `FAILING_PATHS`.
pub fn is_failing_path(relative: &str) -> bool {
    FAILING_PATHS
        .iter()
        .any(|prefix| relative.starts_with(*prefix))
}

/// One utility string that fails the subset, with the line of the `.slint` file it is on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    pub line: usize,
    pub token: String,
    pub problem: Problem,
}

/// Every utility string in a `.slint` source that fails the subset, in file order.
///
/// Scanned: the extra argument of `Ui.box`/`Ui.text`/`Ui.layout` (its string literals at the top level of that argument,
/// so ternaries count and concatenations of literals count), the value of `class:`, and every string inside a `ui: { ... }`
/// block. Other expressions (a property passed through `root.class`) are not literals and are not checked.
pub fn find_violations(text: &str) -> Vec<Violation> {
    let toks = lex(text);
    let mut found = Vec::new();
    for (index, tok) in toks.iter().enumerate() {
        let strings = match *tok {
            Tok::Word("Ui") if is_ui_call(&toks, index) => ui_call_extra(&toks[index + 4..]),
            Tok::Word("class") if toks.get(index + 1) == Some(&Tok::Punct(':')) => {
                value_strings(&toks[index + 2..], true)
            }
            Tok::Word("ui")
                if toks.get(index + 1) == Some(&Tok::Punct(':'))
                    && toks.get(index + 2) == Some(&Tok::Punct('{')) =>
            {
                value_strings(&toks[index + 3..], false)
            }
            _ => continue,
        };
        for (text, line) in strings {
            for token in text.split_whitespace() {
                if let Some(problem) = check_token(token) {
                    found.push(Violation {
                        line,
                        token: token.to_owned(),
                        problem,
                    });
                }
            }
        }
    }
    found
}

// ---------------------------------------------------------------------------------------------------------------------
// Scanning the Slint source
// ---------------------------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tok<'a> {
    /// An identifier, keyword or number (Slint identifiers may contain `-`).
    Word(&'a str),
    /// The raw text of a string literal (escapes not decoded) and the line it starts on.
    Str(&'a str, usize),
    Punct(char),
}

/// Splits Slint source into tokens, skipping whitespace and comments.
fn lex(text: &str) -> Vec<Tok<'_>> {
    let bytes = text.as_bytes();
    let mut toks = Vec::new();
    let mut line = 1;
    let mut i = 0;
    while i < bytes.len() {
        let byte = bytes[i];
        if byte == b'\n' {
            line += 1;
            i += 1;
        } else if byte.is_ascii_whitespace() {
            i += 1;
        } else if text[i..].starts_with("//") {
            i = text[i..].find('\n').map_or(bytes.len(), |end| i + end);
        } else if text[i..].starts_with("/*") {
            let end = text[i + 2..]
                .find("*/")
                .map_or(bytes.len(), |end| i + 2 + end + 2);
            line += text[i..end].matches('\n').count();
            i = end;
        } else if byte == b'"' {
            let start = i + 1;
            let mut end = start;
            while end < bytes.len() && bytes[end] != b'"' {
                if bytes[end] == b'\\' {
                    end += 1;
                }
                end += 1;
            }
            let end = end.min(bytes.len());
            toks.push(Tok::Str(&text[start..end], line));
            line += text[start..end].matches('\n').count();
            i = end + 1;
        } else if byte.is_ascii_alphanumeric() || byte == b'_' {
            let start = i;
            while i < bytes.len()
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'-')
            {
                i += 1;
            }
            toks.push(Tok::Word(&text[start..i]));
        } else {
            let ch = text[i..].chars().next().unwrap_or(' ');
            toks.push(Tok::Punct(ch));
            i += ch.len_utf8();
        }
    }
    toks
}

/// Whether the tokens at `index` are `.box(`, `.text(` or `.layout(` after `Ui`.
fn is_ui_call(toks: &[Tok<'_>], index: usize) -> bool {
    matches!(
        toks.get(index + 1..index + 4),
        Some([
            Tok::Punct('.'),
            Tok::Word("box" | "text" | "layout"),
            Tok::Punct('(')
        ])
    )
}

/// The string literals at the top level of the extra argument of a `Ui` call. `args` starts after the `(`.
fn ui_call_extra<'a>(args: &[Tok<'a>]) -> Vec<(&'a str, usize)> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut position = 0usize;
    for tok in args {
        match *tok {
            Tok::Punct('(' | '[' | '{') => depth += 1,
            Tok::Punct(')' | ']' | '}') => {
                if depth == 0 {
                    break;
                }
                depth -= 1;
            }
            Tok::Punct(',') if depth == 0 => position += 1,
            Tok::Str(text, line) if depth == 0 && position == EXTRA_ARGUMENT => {
                out.push((text, line))
            }
            _ => {}
        }
    }
    out
}

/// The string literals at the top level of a property value. The value ends at a `;`, at an unmatched closing bracket,
/// and at a `,` when `end_at_comma` is set (a `class:` value; inside a `ui: { }` block the commas separate slots).
fn value_strings<'a>(tokens: &[Tok<'a>], end_at_comma: bool) -> Vec<(&'a str, usize)> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    for tok in tokens {
        match *tok {
            Tok::Punct('(' | '[' | '{') => depth += 1,
            Tok::Punct(')' | ']' | '}') => {
                if depth == 0 {
                    break;
                }
                depth -= 1;
            }
            Tok::Punct(';') if depth == 0 => break,
            Tok::Punct(',') if depth == 0 && end_at_comma => break,
            Tok::Str(text, line) if depth == 0 => out.push((text, line)),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slint_literals_are_scanned_with_their_lines() {
        let text = r#"
            Button { class: "p-4 bogus-x"; }
            property <BoxStyle> s: Ui.box("card", "root", "", "shadow-red-500", { }, { }, Ui.env);
            Rect { ui: { root: "p-4", label: "hovr:text-muted" }; }
            Rect { ui: root.ui; class: root.class; }
        "#;
        let violations = find_violations(text);
        let found: Vec<(usize, &str)> = violations
            .iter()
            .map(|violation| (violation.line, violation.token.as_str()))
            .collect();
        assert_eq!(
            found,
            vec![
                (2, "bogus-x"),
                (3, "shadow-red-500"),
                (4, "hovr:text-muted")
            ]
        );
    }

    #[test]
    fn comments_and_other_arguments_are_not_checked() {
        let text = r#"
            // Ui.box("card", "root", "", "zzz-9", { }, { }, Ui.env);
            property <BoxStyle> s: Ui.box("card", "zzz-9", "zzz-9", root.extra, { }, { }, Ui.env);
        "#;
        assert!(find_violations(text).is_empty());
    }
}
