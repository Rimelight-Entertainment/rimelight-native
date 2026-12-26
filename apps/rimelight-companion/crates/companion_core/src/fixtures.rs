//! A small content pack for tests, also those of the crates above this one (the `fixtures` feature).

use serde_json::{Value, json};

use crate::pack::Library;

/// Invented content: no names or numbers of the game are in this repository.
pub fn pack() -> Vec<u8> {
    let item = |id: &str, name: &str, price: &str, more: Value| {
        let mut page = json!({
            "id": id, "name": name, "address": format!("items/{id}"), "intro": ["A thing to test with."],
            "sections": [{ "name": "", "facts": [["Price", [price, " gold"]], ["Kind", [{ "text": "Fruit" }]]] }],
        });
        let page_map = page.as_object_mut().expect("an object");
        page_map.extend(more.as_object().cloned().unwrap_or_default());
        page
    };
    let english = json!([
        { "type": "Item", "label": "Item", "plural": "Items", "address": "items", "pages": [
            item("apple", "Red Apple", "12", json!({
                "sections": [{ "name": "Shop", "facts": [
                    ["Price", ["12", " gold"]],
                    ["Kind", [{ "text": "Fruit" }]],
                    ["Used in", [{ "text": "Pie_1", "to": "recipes/pie" }, " and more"]],
                ] }],
                "blocks": [
                    { "id": "a", "type": "SectionBlock", "props": { "title": [{ "type": "text", "text": "Taste" }] }, "children": [
                        { "id": "b", "type": "ParagraphBlock", "props": { "text": [
                            { "type": "text", "text": "Goes in a " },
                            { "type": "mention", "text": "Pie", "to": "recipes/pie" },
                            { "type": "text", "text": " very well", "marks": ["bold"] },
                        ] } },
                    ] },
                    { "id": "c", "type": "DividerBlock", "props": {} },
                ],
            })),
            item("pear", "Énea Pear", "9", json!({})),
        ] },
        { "type": "Recipe", "label": "Recipe", "plural": "Recipes", "address": "recipes", "pages": [
            { "id": "pie", "name": "Pie", "address": "recipes/pie", "intro": ["Needs an apple."], "sections": [] },
        ] },
        { "type": "Card", "label": "Card", "plural": "Cards", "address": "cards", "pages": [
            { "id": "ace", "name": "Ace", "address": "cards/ace", "sections": [] },
        ] },
    ]);
    let mut portuguese = english.clone();
    portuguese[0]["plural"] = json!("Itens");
    portuguese[0]["pages"][0]["name"] = json!("Maçã");
    json!({ "format": 1, "pack": "public", "types": {}, "wiki": { "en": english, "pt-BR": portuguese } })
        .to_string()
        .into_bytes()
}

pub fn library() -> Library {
    Library::read(&pack(), "1.2.0").expect("the pack")
}
