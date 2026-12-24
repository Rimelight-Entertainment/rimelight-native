//! Controller rules on small pages: the key map, the markdown shortcuts (with the registry's block names), the add-block
//! dialog filtered by the registry, the emoji picker, the link prompt, the locale fallback, Up and Down across blocks,
//! comments, the grip's block selection and block menu, markdown escaping and the embed URL. The pages are built through
//! the editor API, so the tests do not depend on the import format.

use loro::LoroDoc;
use rimelight_content::editor::{EditorDoc, MarkKind, Mention, Span, TextValue};
use rimelight_editor::{
    BlockMenuView, CommentRequest, CommentView, ControllerEffect, EditorController, Key, KeyInput,
    Keymap, Mods, Platform, editor_actions, embed_url, registry_field_specs, to_markdown,
};
use serde_json::json;

/// The id prefix the tests' app gives the editor's actions (the template's prefix, as an app like Space passes it).
const PREFIX: &str = "test.editor.";

/// The keymap of a test app: the editor's default actions under [`PREFIX`], on `platform`.
fn keymap(platform: Platform) -> Keymap {
    Keymap::new(editor_actions(PREFIX), platform)
}

/// A page with one paragraph per entry of `paragraphs` (an empty string leaves the paragraph empty), on the Windows and
/// Linux keys (Ctrl is the primary modifier). The keys are fixed by platform, so the tests read the same on any OS.
fn page(paragraphs: &[&str]) -> EditorController {
    page_on(Platform::Other, paragraphs)
}

/// [`page`] on the keys of `platform`.
fn page_on(platform: Platform, paragraphs: &[&str]) -> EditorController {
    let mut doc = EditorDoc::from_doc(LoroDoc::new());
    let mut after: Option<String> = None;
    for text in paragraphs {
        let id = doc
            .insert_block(None, after.as_deref(), "ParagraphBlock")
            .expect("insert paragraph");
        if !text.is_empty() {
            doc.replace_text(&id, "text", "en", text)
                .expect("fill paragraph");
        }
        after = Some(id);
    }
    EditorController::new(doc, "en", keymap(platform), PREFIX)
}

fn key(name: Key) -> KeyInput {
    KeyInput {
        key: name,
        mods: Mods::default(),
    }
}

fn with(name: Key, mods: Mods) -> KeyInput {
    KeyInput { key: name, mods }
}

fn ctrl() -> Mods {
    Mods {
        control: true,
        ..Mods::default()
    }
}

fn ctrl_alt() -> Mods {
    Mods {
        control: true,
        alt: true,
        ..Mods::default()
    }
}

fn text_in(c: &EditorController, row: usize, locale: &str) -> String {
    let id = c.rows()[row].id.clone();
    c.doc().text(&id, "text", locale).plain
}

fn focus_row(effects: &[ControllerEffect]) -> Option<usize> {
    effects.iter().find_map(|e| match e {
        ControllerEffect::Focus { row, .. } => Some(*row),
        _ => None,
    })
}

/// Types `typed` into row `row` as the first key-by-key edit would: the caret moves to the end, then the text changes.
fn type_into(c: &mut EditorController, row: usize, typed: &str) {
    let end = typed.len();
    c.caret_moved(row, end, end);
    c.text_edited(row, typed);
}

#[test]
fn enter_splits_the_block_at_the_caret() {
    let mut c = page(&["hello world"]);
    c.caret_moved(0, 5, 5);
    let result = c.key(0, key(Key::Enter));
    assert!(result.handled);
    assert_eq!(c.rows().len(), 2);
    assert_eq!(text_in(&c, 0, "en"), "hello");
    assert_eq!(text_in(&c, 1, "en"), " world");
    assert_eq!(focus_row(&result.effects), Some(1));
}

#[test]
fn shift_enter_is_left_to_the_text_input() {
    let mut c = page(&["hello"]);
    c.caret_moved(0, 2, 2);
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    let result = c.key(0, with(Key::Enter, shift));
    assert!(!result.handled);
    assert_eq!(c.rows().len(), 1);
}

#[test]
fn backspace_at_the_start_merges_into_the_previous_block() {
    let mut c = page(&["one", "two"]);
    c.caret_moved(1, 0, 0);
    let result = c.key(1, key(Key::Backspace));
    assert!(result.handled);
    assert_eq!(c.rows().len(), 1);
    assert_eq!(text_in(&c, 0, "en"), "onetwo");
}

#[test]
fn backspace_inside_text_is_left_to_the_text_input() {
    let mut c = page(&["one"]);
    c.caret_moved(0, 2, 2);
    assert!(!c.key(0, key(Key::Backspace)).handled);
}

#[test]
fn tab_is_left_to_the_text_input() {
    // Indent and outdent are gone from the editor: Tab and Shift+Tab are not the editor's keys, and nothing moves.
    let mut c = page(&["one", "two"]);
    c.caret_moved(1, 0, 0);
    let shift = Mods {
        shift: true,
        ..Mods::default()
    };
    assert!(!c.key(1, key(Key::Tab)).handled);
    assert!(!c.key(1, with(Key::Tab, shift)).handled);
    assert_eq!(c.rows().len(), 2);
    assert!(c.rows().iter().all(|r| r.depth == 0));
}

#[test]
fn ctrl_b_bolds_the_selection() {
    let mut c = page(&["hello"]);
    c.caret_moved(0, 0, 5);
    assert!(
        c.key(
            0,
            KeyInput {
                key: Key::Char('b'),
                mods: ctrl()
            }
        )
        .handled
    );
    let id = c.rows()[0].id.clone();
    let value = c.doc().text(&id, "text", "en");
    assert!(
        value
            .spans
            .iter()
            .any(|s| s.marks.contains(&MarkKind::Bold))
    );
    assert_eq!(to_markdown(&value), "**hello**");
}

#[test]
fn up_on_the_first_line_moves_to_the_previous_block() {
    let mut c = page(&["alpha", "beta"]);
    c.caret_moved(1, 2, 2);
    let result = c.key(1, key(Key::Up));
    assert!(result.handled);
    // The column is kept: the caret lands near x = 2 of "alpha" (exact offset depends on the glyph advances).
    assert_eq!(focus_row(&result.effects), Some(0));
}

#[test]
fn down_on_the_last_line_moves_to_the_next_block() {
    let mut c = page(&["alpha", "beta"]);
    c.caret_moved(0, 5, 5);
    let result = c.key(0, key(Key::Down));
    assert!(result.handled);
    assert_eq!(focus_row(&result.effects), Some(1));
}

#[test]
fn up_inside_a_multi_line_block_is_left_to_the_text_input() {
    let mut c = page(&["line one\nline two"]);
    c.caret_moved(0, 12, 12);
    assert!(!c.key(0, key(Key::Up)).handled);
}

/// The block types the add-block dialog offers now (its rows without the headings).
fn offered(c: &EditorController) -> Vec<String> {
    c.add_block_rows()
        .into_iter()
        .filter(|r| !r.heading)
        .map(|r| r.block_type)
        .collect()
}

/// Picks `block_type` in the add-block dialog, as a click does.
fn pick(c: &mut EditorController, block_type: &str) -> Vec<ControllerEffect> {
    let row = c
        .add_block_rows()
        .iter()
        .position(|r| !r.heading && r.block_type == block_type)
        .expect("the dialog offers the block type");
    c.add_block_picked(row)
}

#[test]
fn a_slash_is_just_a_character() {
    // The `/` menu is gone: typing a slash leaves the dialog shut and the character in the text.
    let mut c = page(&[""]);
    c.caret_moved(0, 1, 1);
    c.text_edited(0, "/");
    assert!(!c.add_block_open());
    assert_eq!(text_in(&c, 0, "en"), "/");
}

#[test]
fn the_toolbar_insert_opens_the_dialog_and_a_pick_adds_at_the_end() {
    let mut c = page(&["one"]);
    c.toolbar("insert");
    assert!(c.add_block_open());
    let effects = pick(&mut c, "DividerBlock");
    assert!(!c.add_block_open());
    assert_eq!(c.rows().len(), 2);
    assert_eq!(c.rows()[1].block_type, "DividerBlock");
    assert_eq!(focus_row(&effects), Some(1));
}

#[test]
fn ctrl_shift_enter_opens_the_add_block_dialog() {
    let mut c = page(&["one"]);
    let shift_ctrl = Mods {
        control: true,
        shift: true,
        ..Mods::default()
    };
    c.caret_moved(0, 0, 0);
    assert!(c.key(0, with(Key::Enter, shift_ctrl)).handled);
    assert!(c.add_block_open());
    // Plain Enter still splits the block: it does not open the dialog.
    let mut d = page(&["one"]);
    d.caret_moved(0, 0, 0);
    d.key(0, key(Key::Enter));
    assert!(!d.add_block_open());
}

#[test]
fn the_add_block_dialog_filters_by_label_and_keywords() {
    let mut c = page(&[""]);
    c.toolbar("insert");
    // "hr" is a keyword of Divider only.
    c.add_block_query("hr");
    assert_eq!(offered(&c), vec!["DividerBlock".to_string()]);

    c.add_block_query("bullet");
    assert_eq!(offered(&c), vec!["UnorderedListBlock".to_string()]);
}

#[test]
fn the_add_block_dialog_groups_block_types_under_category_headings() {
    let mut c = page(&[""]);
    c.toolbar("insert");
    let rows = c.add_block_rows();
    assert!(rows[0].heading, "the first row is a heading");
    assert_eq!(rows[0].label, "Text");
    assert!(rows.iter().any(|r| r.heading && r.label == "Structure"));
    // A heading is never the highlight: the first highlighted row is a block type.
    let first = c.add_block_highlight().expect("a highlight");
    assert!(!rows[first].heading);
}

#[test]
fn the_dialog_highlight_moves_over_block_types_and_stops_at_the_ends() {
    let mut c = page(&["one"]);
    c.toolbar("insert");
    let rows = c.add_block_rows();
    let first = c.add_block_highlight().expect("a highlight");
    c.add_block_move(1);
    let second = c.add_block_highlight().expect("a highlight");
    assert!(second > first && !rows[second].heading);

    for _ in 0..60 {
        c.add_block_move(1);
    }
    assert_eq!(c.add_block_highlight(), Some(rows.len() - 1));
    c.add_block_move(-1000);
    assert_eq!(c.add_block_highlight(), Some(first));
}

#[test]
fn enter_picks_the_highlighted_match_and_a_heading_does_nothing() {
    let mut c = page(&[""]);
    c.toolbar("insert");
    c.add_block_query("hr");
    let highlighted = c.add_block_highlight().expect("the first match");
    c.add_block_picked(highlighted);
    assert_eq!(c.rows()[1].block_type, "DividerBlock");

    let mut d = page(&["one"]);
    d.toolbar("insert");
    assert!(d.add_block_picked(0).is_empty());
    assert!(d.add_block_open(), "a heading leaves the dialog open");
    assert_eq!(d.rows().len(), 1);
}

#[test]
fn the_dialog_offers_root_blocks_and_not_nested_only_blocks() {
    let mut c = page(&[""]);
    c.toolbar("insert");
    let offered = offered(&c);
    assert!(offered.contains(&"ParagraphBlock".to_string()));
    assert!(offered.contains(&"DividerBlock".to_string()));
    for nested in [
        "ListItemBlock",
        "TabItemBlock",
        "StepItemBlock",
        "CardBlock",
        "SceneBlock",
        "DialogueBlock",
    ] {
        assert!(
            !offered.contains(&nested.to_string()),
            "{nested} must not be offered at the root"
        );
    }
}

#[test]
fn web_only_blocks_are_offered_only_with_a_web_base() {
    let mut c = page(&[""]);
    c.toolbar("insert");
    assert!(!offered(&c).contains(&"LivePreviewBlock".to_string()));
    let _ = c.set_web_base(Some("https://example.test".to_string()));
    assert!(offered(&c).contains(&"LivePreviewBlock".to_string()));
}

#[test]
fn inside_a_callout_the_dialog_offers_only_what_the_callout_allows() {
    let mut doc = EditorDoc::from_doc(LoroDoc::new());
    let callout = doc
        .insert_block(None, None, "CalloutBlock")
        .expect("callout");
    // The callout starts with one paragraph (its initial child); this is the second.
    doc.insert_block(Some(callout.as_str()), None, "ParagraphBlock")
        .expect("child");
    let mut c = EditorController::new(doc, "en", keymap(Platform::Other), PREFIX);
    // Row 1 is the callout's child paragraph (row 0 is the callout itself). Its block menu adds below it.
    c.grip_clicked(1);
    c.block_menu_chosen("add-below");
    let types = offered(&c);
    assert!(
        types.contains(&"ParagraphBlock".to_string()),
        "offered: {types:?}"
    );
    assert!(types.contains(&"CodeBlock".to_string()));
    assert!(types.contains(&"UnorderedListBlock".to_string()));
    assert!(!types.contains(&"DividerBlock".to_string()));
    assert!(!types.contains(&"SectionBlock".to_string()));
}

#[test]
fn the_dialog_inserts_above_and_below_the_grip_block() {
    let mut c = page(&["one", "two"]);
    c.grip_clicked(1);
    c.block_menu_chosen("add-above");
    pick(&mut c, "DividerBlock");
    let types: Vec<&str> = c.rows().iter().map(|r| r.block_type.as_str()).collect();
    assert_eq!(types, ["ParagraphBlock", "DividerBlock", "ParagraphBlock"]);

    // "two" is row 2 now. Add below it.
    c.grip_clicked(2);
    c.block_menu_chosen("add-below");
    let effects = pick(&mut c, "QuoteBlock");
    assert_eq!(c.rows()[3].block_type, "QuoteBlock");
    assert_eq!(text_in(&c, 2, "en"), "two");
    assert_eq!(focus_row(&effects), Some(3));
}

#[test]
fn above_the_first_block_puts_the_new_block_first() {
    let mut c = page(&["one"]);
    c.grip_clicked(0);
    c.block_menu_chosen("add-above");
    pick(&mut c, "DividerBlock");
    assert_eq!(c.rows()[0].block_type, "DividerBlock");
    assert_eq!(text_in(&c, 1, "en"), "one");
}

#[test]
fn hash_space_turns_an_empty_paragraph_into_a_section() {
    let mut c = page(&[""]);
    c.caret_moved(0, 0, 0);
    c.text_edited(0, "# ");
    assert_eq!(c.rows()[0].block_type, "SectionBlock");
}

#[test]
fn any_hash_marker_makes_a_section() {
    // The hash count does not set the depth yet: a section's heading level comes from its nesting (see README).
    let mut c = page(&[""]);
    c.caret_moved(0, 0, 0);
    c.text_edited(0, "### ");
    assert_eq!(c.rows()[0].block_type, "SectionBlock");
    assert_eq!(c.rows()[0].heading_level, Some(2));
}

#[test]
fn each_markdown_shortcut_uses_its_registry_block() {
    let cases: [(&str, &str); 6] = [
        ("> ", "QuoteBlock"),
        ("```", "CodeBlock"),
        ("---", "DividerBlock"),
        ("* ", "UnorderedListBlock"),
        ("1. ", "OrderedListBlock"),
        ("## ", "SectionBlock"),
    ];
    for (marker, expected) in cases {
        let mut c = page(&[""]);
        c.caret_moved(0, 0, 0);
        c.text_edited(0, marker);
        let types: Vec<&str> = c.rows().iter().map(|r| r.block_type.as_str()).collect();
        assert!(
            types.contains(&expected),
            "{marker:?} gave {types:?}, expected {expected}"
        );
    }
}

#[test]
fn dash_space_starts_a_list_with_a_list_item() {
    let mut c = page(&["one", ""]);
    c.caret_moved(1, 0, 0);
    c.text_edited(1, "- ");
    let rows = c.rows();
    assert!(rows.iter().any(|r| r.block_type == "UnorderedListBlock"));
    let item = rows
        .iter()
        .find(|r| r.block_type == "ListItemBlock")
        .expect("a list item");
    assert_eq!(item.depth, 1);
}

#[test]
fn a_code_fence_says_nothing_once_the_block_is_code() {
    let mut c = page(&[""]);
    c.caret_moved(0, 0, 0);
    c.text_edited(0, "```");
    // The paragraph became a code block. Shortcuts only run on paragraphs, so a fence typed in code stays text.
    assert_eq!(c.rows()[0].block_type, "CodeBlock");
    c.caret_moved(0, 3, 3);
    c.text_edited(0, "```x");
    assert_eq!(c.rows()[0].block_type, "CodeBlock");
}

#[test]
fn a_colon_opens_the_emoji_picker_and_enter_inserts_the_match() {
    let mut c = page(&[""]);
    c.caret_moved(0, 1, 1);
    c.text_edited(0, ":");
    assert!(c.emoji_menu_open());
    type_into(&mut c, 0, ":sm");
    let items = c.emoji_menu_items();
    assert_eq!(items.first().map(|e| e.shortcode.as_str()), Some("smile"));

    let result = c.key(0, key(Key::Enter));
    assert!(result.handled);
    assert!(!c.emoji_menu_open());
    assert_eq!(text_in(&c, 0, "en"), "😄");
}

#[test]
fn a_colon_in_the_middle_of_a_word_does_not_open_the_picker() {
    let mut c = page(&["12"]);
    c.caret_moved(0, 2, 2);
    c.text_edited(0, "12:");
    assert!(!c.emoji_menu_open());
}

#[test]
fn ctrl_k_links_the_selection_and_remove_clears_it() {
    let mut c = page(&["hello"]);
    c.caret_moved(0, 0, 5);
    assert!(
        c.key(
            0,
            KeyInput {
                key: Key::Char('k'),
                mods: ctrl()
            }
        )
        .handled
    );
    assert!(c.link_prompt().is_some());
    c.link_submit("https://example.test", false);
    assert!(c.link_prompt().is_none());

    let id = c.rows()[0].id.clone();
    let has_link = |c: &EditorController| {
        c.doc()
            .text(&id, "text", "en")
            .spans
            .iter()
            .any(|s| s.link.as_deref() == Some("https://example.test"))
    };
    assert!(has_link(&c));

    // Reopening on the linked text shows its URL; Remove link clears it.
    c.caret_moved(0, 0, 5);
    c.key(
        0,
        KeyInput {
            key: Key::Char('k'),
            mods: ctrl(),
        },
    );
    let prompt = c.link_prompt().expect("prompt");
    assert!(prompt.has_link);
    assert_eq!(prompt.url, "https://example.test");
    c.link_remove();
    assert!(!has_link(&c));
}

#[test]
fn ctrl_k_without_a_selection_says_so() {
    let mut c = page(&["hello"]);
    c.caret_moved(0, 2, 2);
    let result = c.key(
        0,
        KeyInput {
            key: Key::Char('k'),
            mods: ctrl(),
        },
    );
    assert!(
        result
            .effects
            .iter()
            .any(|e| matches!(e, ControllerEffect::Error(_)))
    );
    assert!(c.link_prompt().is_none());
}

#[test]
fn a_locale_without_text_shows_the_english_text_until_typed_in() {
    let mut c = page(&["hello"]);
    let offered = c.locale_choices();
    assert!(offered.iter().any(|l| l.code == "pt-BR" && !l.present));
    assert!(
        offered
            .iter()
            .any(|l| l.code == "en" && l.present && l.active)
    );

    c.locale_chosen("pt-BR");
    let view = c.row_views().remove(0);
    assert!(view.fallback);
    assert_eq!(view.text, "hello");

    // The first key creates the locale's text: the English copy, then the typed character.
    let result = c.key(
        0,
        KeyInput {
            key: Key::Char('x'),
            mods: Mods::default(),
        },
    );
    assert!(result.handled);
    assert_eq!(text_in(&c, 0, "pt-BR"), "hellox");
    assert!(!c.row_views()[0].fallback);
    assert_eq!(text_in(&c, 0, "en"), "hello");
}

#[test]
fn enter_in_a_fallback_row_does_nothing() {
    let mut c = page(&["hello"]);
    c.locale_chosen("es");
    let result = c.key(0, key(Key::Enter));
    assert!(result.handled);
    assert_eq!(c.rows().len(), 1);
    assert_eq!(text_in(&c, 0, "es"), "");
}

#[test]
fn ctrl_alt_m_opens_the_comment_panel_for_the_block() {
    let mut c = page(&["note"]);
    c.caret_moved(0, 0, 0);
    let result = c.key(
        0,
        KeyInput {
            key: Key::Char('m'),
            mods: ctrl_alt(),
        },
    );
    assert!(result.handled);
    let id = c.rows()[0].id.clone();
    assert!(
        result
            .effects
            .contains(&ControllerEffect::CommentRequested {
                ids: vec![id.clone()]
            })
    );
    let panel = c.comment_panel().expect("panel");
    assert_eq!(panel.scope, id);
}

#[test]
fn comments_show_as_threads_with_a_badge_and_resolve_is_a_request() {
    let mut c = page(&["note"]);
    let id = c.rows()[0].id.clone();
    c.comment_scope_changed(&id);
    c.set_comments(vec![
        CommentView {
            id: "c1".into(),
            block_id: id.clone(),
            parent_id: None,
            author: "Ana".into(),
            body: "Check this".into(),
            created_at: "today".into(),
            resolved: false,
        },
        CommentView {
            id: "c2".into(),
            block_id: id.clone(),
            parent_id: Some("c1".into()),
            author: "Bo".into(),
            body: "Done".into(),
            created_at: "today".into(),
            resolved: false,
        },
    ]);
    assert_eq!(c.row_views()[0].comment_count, 1);
    let panel = c.comment_panel().expect("panel");
    assert_eq!(panel.rows.len(), 2);
    assert_eq!(panel.rows[1].depth, 1);

    let effects = c.comment_resolve("c1");
    assert_eq!(
        effects,
        vec![ControllerEffect::Comment {
            request: CommentRequest::Resolve { id: "c1".into() }
        }]
    );
    assert!(
        c.comment_submit(&id, "", "   ")
            .iter()
            .any(|e| matches!(e, ControllerEffect::Error(_)))
    );
    let sent = c.comment_submit(&id, "c1", " thanks ");
    assert_eq!(
        sent,
        vec![ControllerEffect::Comment {
            request: CommentRequest::Submit {
                block_id: id,
                parent_id: Some("c1".into()),
                body: "thanks".into(),
            }
        }]
    );
}

#[test]
fn the_grip_selects_the_block_and_opens_its_menu() {
    let mut c = page(&["one", "two"]);
    c.grip_clicked(1);
    let id = c.rows()[1].id.clone();
    assert_eq!(c.selection(), vec![id]);
    assert_eq!(
        c.block_menu(),
        Some(BlockMenuView {
            can_up: true,
            can_down: false
        })
    );
}

#[test]
fn the_block_menu_disables_move_at_the_ends() {
    let mut c = page(&["one", "two"]);
    c.grip_clicked(0);
    assert_eq!(
        c.block_menu(),
        Some(BlockMenuView {
            can_up: false,
            can_down: true
        })
    );
    c.block_menu_dismissed();
    assert_eq!(c.block_menu(), None);
}

#[test]
fn the_block_menu_moves_and_selects() {
    let mut c = page(&["one", "two"]);
    c.grip_clicked(0);
    c.block_menu_chosen("move-down");
    assert_eq!(text_in(&c, 0, "en"), "two");
    assert_eq!(text_in(&c, 1, "en"), "one");

    c.grip_clicked(0);
    c.block_menu_chosen("select");
    let id = c.rows()[0].id.clone();
    assert_eq!(c.selection(), vec![id]);
}

#[test]
fn the_block_menu_duplicates_above_and_below_and_deletes() {
    let mut c = page(&["one"]);
    let original = c.rows()[0].id.clone();

    // Duplicate below: the copy is the second block and takes the focus.
    c.grip_clicked(0);
    let effects = c.block_menu_chosen("duplicate-below");
    assert_eq!(c.rows().len(), 2);
    assert_eq!(c.rows()[0].id, original);
    assert_eq!(focus_row(&effects), Some(1));

    // Duplicate above: the copy is first, over the original, and takes the focus.
    c.grip_clicked(0);
    let effects = c.block_menu_chosen("duplicate-above");
    assert_eq!(c.rows().len(), 3);
    assert_eq!(c.rows()[1].id, original);
    assert_eq!(focus_row(&effects), Some(0));

    c.grip_clicked(0);
    c.block_menu_chosen("delete");
    assert_eq!(c.rows().len(), 2);
    assert!(c.block_menu().is_none());
}

#[test]
fn the_block_menu_has_no_indent_or_outdent() {
    let mut c = page(&["one", "two"]);
    let before: Vec<String> = c.rows().iter().map(|r| r.id.clone()).collect();
    c.grip_clicked(1);
    c.block_menu_chosen("indent");
    c.block_menu_chosen("outdent");
    let after: Vec<String> = c.rows().iter().map(|r| r.id.clone()).collect();
    assert_eq!(before, after);
}

fn ctrl_shift() -> Mods {
    Mods {
        control: true,
        shift: true,
        ..Mods::default()
    }
}

fn ctrl_alt_shift() -> Mods {
    Mods {
        control: true,
        alt: true,
        shift: true,
        ..Mods::default()
    }
}

#[test]
fn ctrl_shift_a_selects_the_focused_block() {
    let mut c = page(&["one", "two"]);
    c.caret_moved(1, 0, 0);
    c.key(
        1,
        KeyInput {
            key: Key::Char('A'),
            mods: ctrl_shift(),
        },
    );
    let id = c.rows()[1].id.clone();
    assert_eq!(c.selection(), vec![id]);
}

#[test]
fn cmd_shift_a_selects_on_macos_keys() {
    let mut c = page_on(Platform::Mac, &["one"]);
    c.caret_moved(0, 0, 0);
    let result = c.key(
        0,
        KeyInput {
            key: Key::Char('a'),
            mods: Mods {
                meta: true,
                shift: true,
                ..Mods::default()
            },
        },
    );
    assert!(result.handled);
    assert_eq!(c.selection().len(), 1);
}

#[test]
fn ctrl_shift_a_is_not_a_shortcut_on_macos() {
    // On macOS Ctrl is not the primary modifier: Ctrl+Shift+A is left to the OS and the text field.
    let mut c = page_on(Platform::Mac, &["one"]);
    c.caret_moved(0, 0, 0);
    let result = c.key(0, with(Key::Char('A'), ctrl_shift()));
    assert!(!result.handled);
    assert!(c.selection().is_empty());
}

#[test]
fn cmd_shift_a_is_not_a_shortcut_on_windows() {
    // On Windows and Linux the Windows key is not the primary modifier.
    let mut c = page_on(Platform::Other, &["one"]);
    c.caret_moved(0, 0, 0);
    let result = c.key(
        0,
        KeyInput {
            key: Key::Char('A'),
            mods: Mods {
                meta: true,
                shift: true,
                ..Mods::default()
            },
        },
    );
    assert!(!result.handled);
    assert!(c.selection().is_empty());
}

#[test]
fn ctrl_shift_up_and_down_move_the_focused_block() {
    let mut c = page(&["one", "two", "three"]);
    c.caret_moved(1, 0, 0);
    let result = c.key(1, with(Key::Down, ctrl_shift()));
    assert!(result.handled);
    assert_eq!(text_in(&c, 0, "en"), "one");
    assert_eq!(text_in(&c, 1, "en"), "three");
    assert_eq!(text_in(&c, 2, "en"), "two");
    assert_eq!(focus_row(&result.effects), Some(2));

    let result = c.key(2, with(Key::Up, ctrl_shift()));
    assert!(result.handled);
    assert_eq!(text_in(&c, 1, "en"), "two");
    assert_eq!(text_in(&c, 2, "en"), "three");
}

#[test]
fn ctrl_shift_up_on_the_first_block_does_nothing() {
    let mut c = page(&["one", "two"]);
    c.caret_moved(0, 0, 0);
    let result = c.key(0, with(Key::Up, ctrl_shift()));
    assert!(result.handled);
    assert_eq!(text_in(&c, 0, "en"), "one");
    assert_eq!(text_in(&c, 1, "en"), "two");
}

#[test]
fn ctrl_alt_up_and_down_open_the_add_block_dialog() {
    let mut c = page(&["one"]);
    c.caret_moved(0, 0, 0);
    let result = c.key(0, with(Key::Down, ctrl_alt()));
    assert!(result.handled);
    assert!(c.add_block_open());
    c.add_block_dismissed();

    let result = c.key(0, with(Key::Up, ctrl_alt()));
    assert!(result.handled);
    assert!(c.add_block_open());
}

#[test]
fn ctrl_shift_d_duplicates_the_focused_block_below() {
    let mut c = page(&["one"]);
    let original = c.rows()[0].id.clone();
    c.caret_moved(0, 0, 0);
    let result = c.key(
        0,
        KeyInput {
            key: Key::Char('D'),
            mods: ctrl_shift(),
        },
    );
    assert!(result.handled);
    assert_eq!(c.rows().len(), 2);
    assert_eq!(c.rows()[0].id, original);
    assert_eq!(focus_row(&result.effects), Some(1));
}

#[test]
fn ctrl_alt_shift_d_duplicates_the_focused_block_above() {
    let mut c = page(&["one"]);
    let original = c.rows()[0].id.clone();
    c.caret_moved(0, 0, 0);
    let result = c.key(
        0,
        KeyInput {
            key: Key::Char('d'),
            mods: ctrl_alt_shift(),
        },
    );
    assert!(result.handled);
    assert_eq!(c.rows().len(), 2);
    assert_eq!(c.rows()[1].id, original);
    assert_eq!(focus_row(&result.effects), Some(0));
}

#[test]
fn ctrl_shift_backspace_deletes_the_focused_block() {
    let mut c = page(&["one", "two"]);
    c.caret_moved(0, 0, 0);
    let result = c.key(0, with(Key::Backspace, ctrl_shift()));
    assert!(result.handled);
    assert_eq!(c.rows().len(), 1);
    assert_eq!(text_in(&c, 0, "en"), "two");
    assert_eq!(focus_row(&result.effects), Some(0));
}

#[test]
fn block_shortcuts_act_on_the_block_selection_and_keep_it() {
    let mut c = page(&["one", "two", "three"]);
    c.caret_moved(0, 0, 0);
    c.key(
        0,
        KeyInput {
            key: Key::Char('A'),
            mods: ctrl_shift(),
        },
    );
    let one = c.rows()[0].id.clone();

    // Moving the selection keeps it; the focus is not moved into the text.
    let result = c.key(0, with(Key::Down, ctrl_shift()));
    assert!(result.handled);
    assert_eq!(text_in(&c, 1, "en"), "one");
    assert_eq!(c.selection(), vec![one.clone()]);
    assert_eq!(focus_row(&result.effects), None);

    // Duplicating the selection below selects the copy.
    let result = c.key(1, with(Key::Char('D'), ctrl_shift()));
    assert!(result.handled);
    assert_eq!(c.rows().len(), 4);
    let copy = c.rows()[2].id.clone();
    assert_eq!(c.selection(), vec![copy]);

    // Deleting the selection removes the copy and leaves no selection.
    c.key(2, with(Key::Backspace, ctrl_shift()));
    assert_eq!(c.rows().len(), 3);
    assert!(c.selection().is_empty());
    assert_eq!(text_in(&c, 1, "en"), "one");
}

#[test]
fn block_shortcut_comments_the_selection() {
    let mut c = page(&["one", "two"]);
    c.caret_moved(1, 0, 0);
    c.key(
        1,
        KeyInput {
            key: Key::Char('A'),
            mods: ctrl_shift(),
        },
    );
    let id = c.rows()[1].id.clone();
    let result = c.key(
        1,
        KeyInput {
            key: Key::Char('m'),
            mods: ctrl_alt(),
        },
    );
    assert!(
        result
            .effects
            .contains(&ControllerEffect::CommentRequested { ids: vec![id] })
    );
}

#[test]
fn the_move_down_shortcut_gives_the_same_order_as_the_block_menu() {
    let mut by_menu = page(&["one", "two"]);
    by_menu.grip_clicked(0);
    by_menu.block_menu_chosen("move-down");

    let mut by_key = page(&["one", "two"]);
    by_key.caret_moved(0, 0, 0);
    by_key.key(0, with(Key::Down, ctrl_shift()));

    assert_eq!(text_in(&by_key, 0, "en"), "two");
    assert_eq!(text_in(&by_key, 1, "en"), "one");
    assert_eq!(text_in(&by_menu, 0, "en"), text_in(&by_key, 0, "en"));
    assert_eq!(text_in(&by_menu, 1, "en"), text_in(&by_key, 1, "en"));
}

#[test]
fn escape_and_clear_selection_end_the_block_selection() {
    let mut c = page(&["one", "two"]);
    c.grip_clicked(0);
    assert!(c.key(0, key(Key::Escape)).handled);
    assert!(c.selection().is_empty());

    c.grip_clicked(0);
    assert_eq!(c.clear_selection(), vec![ControllerEffect::RowsChanged]);
    assert!(
        c.clear_selection().is_empty(),
        "nothing selected: nothing to end"
    );
}

#[test]
fn presence_gives_one_entry_per_co_editor() {
    use rimelight_content::sync::{Cursor, RemoteCursor};
    let mut c = page(&["one"]);
    let id = c.rows()[0].id.clone();
    let cursor = |user: &str| RemoteCursor {
        user_id: user.into(),
        name: "Ana".into(),
        color: "#3b82f6".into(),
        cursor: Some(Cursor {
            block: id.clone(),
            field: "text".into(),
            locale: "en".into(),
            anchor: 1,
            head: 1,
        }),
    };
    c.set_remote_cursors(vec![cursor("u1"), cursor("u1"), cursor("u2")]);
    assert_eq!(c.presence_views().len(), 2);
    assert_eq!(c.presence_views()[0].initial, "A");
    assert!(c.row_views()[0].presence.is_some());
}

#[test]
fn to_markdown_escapes_user_text() {
    let value = TextValue {
        plain: "*a* [b]".into(),
        spans: vec![Span {
            range: 0..7,
            marks: Vec::new(),
            link: None,
            mention: None,
            emoji: false,
            icon: None,
        }],
    };
    assert_eq!(to_markdown(&value), "\\*a\\* \\[b\\]");
}

#[test]
fn to_markdown_draws_a_mention_as_a_link() {
    let value = TextValue {
        plain: "@Ana".into(),
        spans: vec![Span {
            range: 0..4,
            marks: Vec::new(),
            link: None,
            mention: Some(Mention {
                entry_id: "e-1".into(),
                collection: "people".into(),
                slug: "ana".into(),
                title: Some("Ana".into()),
            }),
            emoji: false,
            icon: None,
        }],
    };
    assert_eq!(to_markdown(&value), "[@Ana](mention:e-1)");
}

#[test]
fn a_leading_dash_in_user_text_cannot_start_a_list() {
    let value = TextValue {
        plain: "- not a list".into(),
        spans: vec![Span {
            range: 0..12,
            marks: Vec::new(),
            link: None,
            mention: None,
            emoji: false,
            icon: None,
        }],
    };
    assert_eq!(to_markdown(&value), "\\- not a list");
}

#[test]
fn slint_control_codes_map_to_keys() {
    let input = KeyInput::from_slint("\u{0008}", Mods::default());
    assert_eq!(input.key, Key::Backspace);
    let up = KeyInput::from_slint("\u{F700}", Mods::default());
    assert_eq!(up.key, Key::Up);
    let letter = KeyInput::from_slint("b", ctrl());
    assert_eq!(letter.key, Key::Char('b'));
}

#[test]
fn embed_url_carries_the_block_json_in_the_fragment() {
    let block = json!({"id": "b1", "type": "LivePreviewBlock", "props": {"height": 320}});
    let url = embed_url("https://example.test/", &block);
    assert!(url.starts_with("https://example.test/embed/block#"));
    assert!(!url.contains("//embed"));
}

// ----- RadarChart: list fields and their invariants -----

/// A page with one RadarChart block (five axes, one series, steps 5), focused, with the registry's inspector fields.
/// It is imported rather than built, so its setup is not in the undo history.
fn radar_page() -> EditorController {
    let page = json!({
        "meta": { "slug": "radar-test", "type": "docs", "title": { "en": "Radar" } },
        "content": {
            "properties": {},
            "blocks": [{
                "id": "radar",
                "type": "RadarChart",
                "props": {
                    "steps": 5,
                    "axes": [
                        { "label": "Offense" },
                        { "label": "Utility" },
                        { "label": "Defense" },
                        { "label": "Mobility" },
                        { "label": "Support" }
                    ],
                    "series": [{ "name": "Character", "values": [5, 3, 2, 4, 1] }]
                }
            }]
        }
    });
    let doc = rimelight_content::doc::import_page(&page).expect("radar page imports");
    let mut c = EditorController::new(
        EditorDoc::from_doc(doc),
        "en",
        keymap(Platform::Other),
        PREFIX,
    );
    c.set_field_specs(registry_field_specs());
    c.caret_moved(0, 0, 0);
    c
}

/// The props of the radar block.
fn radar_props(c: &EditorController) -> serde_json::Map<String, serde_json::Value> {
    let id = c.rows()[0].id.clone();
    c.doc().row(&id, "en").expect("the radar row").props
}

fn axis_labels(props: &serde_json::Map<String, serde_json::Value>) -> Vec<String> {
    props["axes"]
        .as_array()
        .expect("axes is a list")
        .iter()
        .map(|axis| axis["label"].as_str().unwrap_or_default().to_string())
        .collect()
}

fn has_error(effects: &[ControllerEffect]) -> bool {
    effects
        .iter()
        .any(|e| matches!(e, ControllerEffect::Error(_)))
}

#[test]
fn adding_an_axis_appends_zero_to_every_series() {
    let mut c = radar_page();
    assert!(!has_error(&c.list_add("axes")));
    let props = radar_props(&c);
    assert_eq!(axis_labels(&props).len(), 6);
    assert_eq!(props["series"][0]["values"], json!([5, 3, 2, 4, 1, 0]));
}

#[test]
fn removing_an_axis_removes_its_entry_from_every_series() {
    let mut c = radar_page();
    assert!(!has_error(&c.list_remove("axes", 1)));
    let props = radar_props(&c);
    assert_eq!(
        axis_labels(&props),
        ["Offense", "Defense", "Mobility", "Support"]
    );
    assert_eq!(props["series"][0]["values"], json!([5, 2, 4, 1]));
}

#[test]
fn moving_an_axis_reorders_its_entry_in_every_series() {
    let mut c = radar_page();
    assert!(!has_error(&c.list_move("axes", 0, 1)));
    let props = radar_props(&c);
    assert_eq!(
        axis_labels(&props),
        ["Utility", "Offense", "Defense", "Mobility", "Support"]
    );
    assert_eq!(props["series"][0]["values"], json!([3, 5, 2, 4, 1]));
    // A move past the end changes nothing.
    assert!(!has_error(&c.list_move("axes", 4, 1)));
    assert_eq!(
        radar_props(&c)["series"][0]["values"],
        json!([3, 5, 2, 4, 1])
    );
}

#[test]
fn axes_stop_at_their_row_bounds() {
    let mut c = radar_page();
    for _ in 0..7 {
        assert!(!has_error(&c.list_add("axes")));
    }
    assert_eq!(axis_labels(&radar_props(&c)).len(), 12);
    assert!(has_error(&c.list_add("axes")));
    assert_eq!(axis_labels(&radar_props(&c)).len(), 12);

    for _ in 0..9 {
        assert!(!has_error(&c.list_remove("axes", 0)));
    }
    assert_eq!(axis_labels(&radar_props(&c)).len(), 3);
    assert!(has_error(&c.list_remove("axes", 0)));
    assert_eq!(axis_labels(&radar_props(&c)).len(), 3);
}

#[test]
fn a_new_series_row_has_zero_for_every_axis() {
    let mut c = radar_page();
    assert!(!has_error(&c.list_add("series")));
    let props = radar_props(&c);
    assert_eq!(props["series"][1]["values"], json!([0, 0, 0, 0, 0]));
}

#[test]
fn lowering_steps_clamps_the_entries_that_use_it() {
    let mut c = radar_page();
    c.inspector_changed("steps", "3");
    let props = radar_props(&c);
    assert_eq!(props["steps"].as_f64(), Some(3.0));
    assert_eq!(props["series"][0]["values"], json!([3, 3, 2, 3, 1]));
}

#[test]
fn steps_are_held_to_one_through_ten() {
    let mut c = radar_page();
    c.inspector_changed("steps", "42");
    assert_eq!(radar_props(&c)["steps"].as_f64(), Some(10.0));
    c.inspector_changed("steps", "0");
    assert_eq!(radar_props(&c)["steps"].as_f64(), Some(1.0));
}

#[test]
fn a_values_stepper_stays_between_zero_and_steps() {
    let mut c = radar_page();
    c.list_step("series", 0, "values", 0, 1); // 5 is already the top at steps 5
    c.list_step("series", 0, "values", 2, 1); // 2 becomes 3
    c.list_step("series", 0, "values", 4, -5); // 1 is held at 0
    assert_eq!(
        radar_props(&c)["series"][0]["values"],
        json!([5, 3, 3, 4, 0])
    );
}

#[test]
fn a_list_edit_with_its_entries_is_one_undo_step() {
    let mut c = radar_page();
    c.list_remove("axes", 0);
    assert_eq!(axis_labels(&radar_props(&c)).len(), 4);
    c.undo();
    let props = radar_props(&c);
    assert_eq!(axis_labels(&props).len(), 5);
    assert_eq!(props["series"][0]["values"], json!([5, 3, 2, 4, 1]));
}

#[test]
fn the_inspector_shows_one_stepper_per_axis() {
    let c = radar_page();
    let field = c
        .inspector_fields()
        .into_iter()
        .find(|f| f.key == "series")
        .expect("the series field");
    let list = field.list.expect("series is a list");
    assert_eq!(list.rows.len(), 1);
    assert!(list.can_add);
    // The series list has a minimum of one row, so its only row cannot be removed.
    assert!(!list.can_remove);
    let values = list.rows[0]
        .cells
        .iter()
        .find(|cell| cell.key == "values")
        .expect("a values cell");
    let labels: Vec<&str> = values.axis_labels.iter().map(String::as_str).collect();
    assert_eq!(
        labels,
        ["Offense", "Utility", "Defense", "Mobility", "Support"]
    );
    assert_eq!(values.steps, vec![5, 3, 2, 4, 1]);
    assert_eq!(values.max, 5);
}

// ----- Drag and drop of a block by its grip -----

#[test]
fn a_drop_moves_the_block_before_the_target_row() {
    let mut c = page(&["one", "two", "three"]);
    assert!(c.drag_allowed(2, 0, 0));
    let effects = c.drag_dropped(2, 0, 0);
    assert!(!has_error(&effects));
    let texts: Vec<String> = (0..3).map(|row| text_in(&c, row, "en")).collect();
    assert_eq!(texts, ["three", "one", "two"]);
}

#[test]
fn a_drop_below_the_last_row_moves_the_block_to_the_end() {
    let mut c = page(&["one", "two", "three"]);
    // Row 3 is the end of the page: "one" lands after "three".
    assert!(c.drag_allowed(0, 3, 0));
    c.drag_dropped(0, 3, 0);
    let texts: Vec<String> = (0..3).map(|row| text_in(&c, row, "en")).collect();
    assert_eq!(texts, ["two", "three", "one"]);
}

#[test]
fn a_drop_onto_the_same_spot_changes_nothing() {
    let mut c = page(&["one", "two", "three"]);
    // Before itself, and just after itself, are both no-ops: no indicator, and a drop does nothing.
    assert!(!c.drag_allowed(1, 1, 0));
    assert!(!c.drag_allowed(1, 2, 0));
    assert!(c.drag_dropped(1, 2, 0).is_empty());
    let texts: Vec<String> = (0..3).map(|row| text_in(&c, row, "en")).collect();
    assert_eq!(texts, ["one", "two", "three"]);
}

#[test]
fn a_drop_past_the_end_of_the_rows_is_refused() {
    let c = page(&["one", "two"]);
    assert!(!c.drag_allowed(0, 3, 0));
}
