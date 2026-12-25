//! Types, checks, the compiler and release classes, on invented content.

use game_content::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use uuid::Uuid;

fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

const KIND: u128 = 1;
const FRUIT: u128 = 2;
const COLOUR: u128 = 11;
const PARENT: u128 = 12;
const NAME: u128 = 21;
const FAMILY: u128 = 22;
const CAP: u128 = 23;
const TASTE: u128 = 24;
const SECRET: u128 = 25;
const SWEET: u128 = 31;
const TREE_FRUIT: u128 = 101;
const APPLE: u128 = 201;

fn types() -> Vec<TypeDef> {
    serde_json::from_value(json!([
        { "id": id(KIND), "name": "Kind", "class": "kind", "label": "Kind", "plural": "Kinds", "key": "kind", "field": [
            { "id": id(COLOUR), "name": "colour", "label": "Colour", "kind": "colour", "needed_by": ["client"], "default": "#ffffff" },
            { "id": id(PARENT), "name": "parent", "label": "Parent", "kind": "ref", "to": ["Kind"], "needed_by": ["server", "client"] },
        ]},
        { "id": id(FRUIT), "name": "Fruit", "class": "entity", "label": "Fruit", "plural": "Fruits", "key": "fruit",
          "codes": { "from": 100, "to": 199 }, "field": [
            { "id": id(NAME), "name": "name", "label": "Name", "kind": "text", "translated": true, "required": true, "max_length": 20, "needed_by": ["client"] },
            { "id": id(FAMILY), "name": "family", "label": "Family", "kind": "ref", "to": ["Kind"], "within": "kind.fruit", "required": true, "needed_by": ["server", "client"] },
            { "id": id(CAP), "name": "cap", "label": "Cap", "kind": "integer", "min": 1, "default": 50, "needed_by": ["server", "client", "api"] },
            { "id": id(TASTE), "name": "taste", "label": "Taste", "kind": "enum", "needed_by": ["client"], "option": [
                { "id": id(SWEET), "name": "very_sweet", "label": "Very sweet" },
            ]},
            { "id": id(SECRET), "name": "luck", "label": "Luck", "kind": "integer", "needed_by": ["server"] },
        ]},
    ]))
    .unwrap()
}

fn record(n: u128, ty: u128, key: &str, code: Option<u32>, values: &[(u128, Value)]) -> Record {
    Record {
        id: id(n),
        type_id: id(ty),
        key: key.into(),
        code,
        retired: false,
        used_by_code: false,
        mark: None,
        values: values.iter().map(|(f, v)| (id(*f), v.clone())).collect(),
        marks: Default::default(),
        roles: Default::default(),
        limits: Default::default(),
    }
}

fn release() -> Release {
    let records = [
        record(100, KIND, "kind.fruit", None, &[]),
        record(
            TREE_FRUIT,
            KIND,
            "kind.fruit.tree",
            None,
            &[(PARENT, json!(id(100)))],
        ),
        record(
            APPLE,
            FRUIT,
            "fruit.apple",
            Some(101),
            &[
                (NAME, json!({ "text": { "en": "Apple", "pt-BR": "Maçã" } })),
                (FAMILY, json!(id(TREE_FRUIT))),
                (TASTE, json!(id(SWEET))),
                (SECRET, json!(7)),
            ],
        ),
    ];
    Release {
        types: types(),
        records: records.into_iter().map(|r| (r.id, r)).collect(),
        languages: vec!["pt-BR".into()],
        ..Release::default()
    }
}

fn with(change: impl FnOnce(&mut Record)) -> Release {
    let mut release = release();
    change(release.records.get_mut(&id(APPLE)).unwrap());
    release
}

fn all_packs(release: &Release) -> Compiled {
    compile(release, &PackKind::ALL).unwrap()
}

fn errors(release: &Release) -> Vec<String> {
    let mut problems = check(release, None);
    problems.retain(|p| p.severity == Severity::Error);
    problems.into_iter().map(|p| p.text).collect()
}

#[test]
fn canonical_json_is_one_exact_string() {
    let value = json!({ "b": [1, true, null], "a": { "é": "x\n\"", "Z": -5 } });
    assert_eq!(
        canonical::to_string(&value).unwrap(),
        r#"{"a":{"Z":-5,"é":"x\n\""},"b":[1,true,null]}"#
    );
    // The website writes this one too, in its test/space-game-content.test.ts.
    let value = json!({ "b": [1, 0, true, null], "a": { "z": "Maçã \"x\"\n\u{1}", "A": "" } });
    assert_eq!(
        canonical::to_string(&value).unwrap(),
        r#"{"a":{"A":"","z":"Maçã \"x\"\n\u0001"},"b":[1,0,true,null]}"#
    );
    assert!(canonical::to_string(&json!(1.5)).is_err());
    assert!(canonical::to_string(&json!(MAX_INTEGER + 1)).is_err());
    let again: Value = serde_json::from_str(&canonical::to_pretty(&value).unwrap()).unwrap();
    assert_eq!(again, value);
    assert_eq!(
        canonical::sha256(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn a_record_keeps_its_hash_through_storage() {
    let record = release().records[&id(APPLE)].clone();
    let stored: Record = serde_json::from_str(&record.canonical().unwrap()).unwrap();
    assert_eq!(stored, record);
    assert_eq!(stored.hash().unwrap(), record.hash().unwrap());
}

#[test]
fn a_good_release_has_no_problems() {
    assert_eq!(check(&release(), None), vec![]);
}

#[test]
fn values_must_fit_their_fields() {
    let cases = [
        (CAP, json!(0), "fruit.apple, Cap: must be at least 1"),
        (CAP, json!("5"), "fruit.apple, Cap: must be a whole number"),
        (
            TASTE,
            json!(id(9)),
            "fruit.apple, Taste: must be one of the options",
        ),
        (
            FAMILY,
            json!(id(9)),
            "fruit.apple, Family: it points to a record that doesn't exist",
        ),
        (
            FAMILY,
            json!(id(APPLE)),
            "fruit.apple, Family: it can't point to fruit.apple",
        ),
        (
            NAME,
            json!("Apple"),
            "fruit.apple, Name: must have a text for each language",
        ),
        (NAME, Value::Null, "fruit.apple, Name: it needs a value"),
        (
            NAME,
            json!({ "text": { "en": "An apple of great length", "pt-BR": "Maçã" } }),
            "fruit.apple, Name: must have at most 20 characters",
        ),
    ];
    for (field, value, expected) in cases {
        let release = with(|r| drop(r.values.insert(id(field), value)));
        assert_eq!(errors(&release), [expected]);
    }
}

#[test]
fn references_respect_branches_loops_and_retirement() {
    let mut other_branch = release();
    let berry = record(102, KIND, "kind.tool", None, &[]);
    other_branch.records.insert(berry.id, berry);
    let apple = other_branch.records.get_mut(&id(APPLE)).unwrap();
    apple.values.insert(id(FAMILY), json!(id(102)));
    assert_eq!(
        errors(&other_branch),
        ["fruit.apple, Family: kind.tool isn't part of kind.fruit"]
    );

    let mut looped = release();
    let root = looped.records.get_mut(&id(100)).unwrap();
    root.values.insert(id(PARENT), json!(id(TREE_FRUIT)));
    assert_eq!(errors(&looped).len(), 2);

    let mut retired = release();
    retired.records.get_mut(&id(TREE_FRUIT)).unwrap().retired = true;
    assert_eq!(
        errors(&retired),
        ["fruit.apple, Family: it points to kind.fruit.tree, which is retired"]
    );
}

#[test]
fn keys_and_codes_are_unique_and_fit_the_type() {
    let mut twice = release();
    let mut copy = twice.records[&id(APPLE)].clone();
    copy.id = id(300);
    twice.records.insert(copy.id, copy);
    assert_eq!(
        errors(&twice),
        [
            "fruit.apple: another record has this key",
            "fruit.apple: #101 already belongs to fruit.apple"
        ]
    );
    assert_eq!(
        errors(&with(|r| r.code = Some(500))),
        ["fruit.apple: #500 isn't a code for Fruits"]
    );
    assert_eq!(errors(&with(|r| r.key = "veg.apple".into())).len(), 1);
}

#[test]
fn translations_are_needed_only_where_a_language_is_on() {
    let untranslated = json!({ "text": { "en": "Apple" } });
    let mut release = with(|r| drop(r.values.insert(id(NAME), untranslated)));
    assert_eq!(
        errors(&release),
        ["fruit.apple, Name: the pt-BR text isn't translated yet"]
    );
    // The same gap is already live, so it only warns. A changed text is a new gap.
    let live = release.clone();
    let severities: Vec<_> = check(&release, Some(&live))
        .iter()
        .map(|p| p.severity)
        .collect();
    assert_eq!(severities, [Severity::Warning]);
    release.languages.clear();
    assert_eq!(check(&release, None), vec![]);
}

#[test]
fn changing_the_english_text_asks_for_the_translations_again() {
    let mut text = Text::default();
    text.set("en", "Apple");
    text.set("pt-BR", "Maçã");
    assert!(text.check.is_empty());
    text.set("en", "Red apple");
    assert_eq!(text.check, ["pt-BR"]);
    text.set("pt-BR", "Maçã");
    assert!(text.check.is_empty());
}

#[test]
fn a_live_record_cannot_disappear() {
    let live = release();
    let mut next = release();
    next.records.remove(&id(APPLE));
    let problems = check(&next, Some(&live));
    assert_eq!(problems.len(), 1);
    assert!(problems[0].text.contains("retired but not removed"));
}

#[test]
fn packs_hold_what_each_reader_needs() {
    let packs = all_packs(&release());
    let apple = |pack: &Value| pack["types"]["Fruit"][id(APPLE).to_string()].clone();
    assert_eq!(
        apple(packs.pack(PackKind::Client)),
        json!({
            "key": "fruit.apple", "code": 101, "name": { "en": "Apple", "pt-BR": "Maçã" },
            "family": id(TREE_FRUIT), "cap": 50, "taste": "very_sweet",
        })
    );
    assert_eq!(apple(packs.pack(PackKind::Server))["luck"], 7);
    assert_eq!(
        apple(packs.pack(PackKind::Rules)),
        json!({ "key": "fruit.apple", "code": 101, "cap": 50 })
    );
}

#[test]
fn hidden_values_stay_out_of_the_client_or_carry_their_mark() {
    // The client needs the name, so it can't be internal.
    let internal = with(|r| {
        r.marks.insert(id(NAME), Mark::Internal);
    });
    assert_eq!(errors(&internal).len(), 1);
    let client = all_packs(&internal).pack(PackKind::Client).to_string();
    assert!(!client.contains("Apple"));

    let not_listed = with(|r| {
        r.marks.insert(id(NAME), Mark::NotListed);
    });
    assert!(errors(&not_listed).is_empty());
    let packs = all_packs(&not_listed);
    let apple = &packs.pack(PackKind::Client)["types"]["Fruit"][id(APPLE).to_string()];
    assert_eq!(apple["not_listed"], json!(["name"]));
}

#[test]
fn the_public_pack_shows_nothing_hidden_and_staff_see_the_marks() {
    let mut release = with(|r| {
        r.marks.insert(id(SECRET), Mark::Internal);
        r.marks.insert(id(CAP), Mark::NotListed);
    });
    let tree = release.records.get_mut(&id(TREE_FRUIT)).unwrap();
    tree.mark = Some(Mark::NotListed);
    let packs = all_packs(&release);
    let public = &packs.pack(PackKind::Public)["types"];
    assert_eq!(
        public["Fruit"][id(APPLE).to_string()],
        json!({ "key": "fruit.apple", "code": 101, "name": { "en": "Apple", "pt-BR": "Maçã" }, "taste": "very_sweet" })
    );
    assert!(public["Kind"].get(id(TREE_FRUIT).to_string()).is_none());
    let staff = &packs.pack(PackKind::Staff)["types"]["Fruit"][id(APPLE).to_string()];
    assert_eq!(staff["luck"], 7);
    assert_eq!(
        staff["marks"],
        json!({ "luck": "internal", "cap": "not_listed" })
    );
}

/// Fruits with internal notes, which the game doesn't need, and stories, which only staff read.
fn stories() -> Release {
    let mut release = release();
    let notes: FieldDef = serde_json::from_value(
        json!({ "id": id(26), "name": "notes", "label": "Notes", "kind": "text", "max_length": 50 }),
    )
    .unwrap();
    release
        .types
        .iter_mut()
        .find(|t| t.id == id(FRUIT))
        .unwrap()
        .fields
        .push(notes);
    let more: Vec<TypeDef> = serde_json::from_value(json!([
        { "id": id(5), "name": "Story", "class": "entity", "label": "Story", "plural": "Stories", "key": "story", "field": [
            { "id": id(50), "name": "about", "label": "About", "kind": "ref", "to": ["Story"] },
            { "id": id(51), "name": "parts", "label": "Parts", "kind": "struct", "shape": "Part", "repeat": "list" },
        ]},
        { "id": id(6), "name": "Part", "class": "struct", "label": "Part", "field": [
            { "id": id(60), "name": "text", "label": "Text", "kind": "text", "required": true, "max_length": 50 },
        ]},
    ]))
    .unwrap();
    release.types.extend(more);
    let part = |n: u128, text: &str| json!({ "id": id(n), "value": { id(60).to_string(): text } });
    let mut twist = part(611, "The twist");
    twist["mark"] = json!("internal");
    twist["roles"] = json!(["writer"]);
    let mut open = record(
        301,
        5,
        "story.open",
        None,
        &[(51, json!([part(610, "Once"), twist]))],
    );
    open.mark = Some(Mark::Internal);
    let mut ending = record(302, 5, "story.ending", None, &[]);
    ending.mark = Some(Mark::Internal);
    ending.roles = roles(&["lead", "writer"]);
    release.records.extend([open, ending].map(|r| (r.id, r)));
    let apple = release.records.get_mut(&id(APPLE)).unwrap();
    apple.values.insert(id(26), json!("Grows on the moon"));
    apple.marks.insert(id(26), Mark::Internal);
    apple.limits.insert(id(26), roles(&["writer"]));
    release
}

fn roles(names: &[&str]) -> Roles {
    names.iter().map(|n| n.to_string()).collect()
}

#[test]
fn role_limits_are_for_internal_content_the_game_does_not_need() {
    let release = stories();
    assert_eq!(errors(&release), [""; 0]);
    let packs = all_packs(&release);
    for kind in [
        PackKind::Server,
        PackKind::Client,
        PackKind::Rules,
        PackKind::Public,
    ] {
        let text = packs.pack(kind).to_string();
        for hidden in ["moon", "twist", "story.ending"] {
            assert!(!text.contains(hidden), "{hidden} in {}", kind.name());
        }
    }
    let staff = &packs.pack(PackKind::Staff)["types"];
    assert_eq!(
        staff["Fruit"][id(APPLE).to_string()]["limits"],
        json!({ "notes": ["writer"] })
    );
    let story = &staff["Story"];
    assert_eq!(
        story[id(301).to_string()]["parts"][1]["roles"],
        json!(["writer"])
    );
    assert_eq!(
        story[id(302).to_string()]["roles"],
        json!(["lead", "writer"])
    );

    let changed = |n: u128, change: &dyn Fn(&mut Record)| {
        let mut release = stories();
        change(release.records.get_mut(&id(n)).unwrap());
        errors(&release)
    };
    let public = changed(APPLE, &|r| {
        r.marks.clear();
    });
    assert_eq!(
        public,
        ["fruit.apple, Notes: only something internal can be limited to roles"]
    );
    let needed = changed(APPLE, &|r| {
        r.marks.insert(id(SECRET), Mark::Internal);
        r.limits.insert(id(SECRET), roles(&["writer"]));
    });
    assert_eq!(
        needed,
        ["fruit.apple, Luck: the game needs this, so it can't be limited to roles"]
    );
    // Everyone who sees a link may see where it leads.
    let link = |r: &mut Record| {
        r.values.insert(id(50), json!(id(302)));
    };
    assert_eq!(changed(301, &link).len(), 1);
    let narrower = changed(301, &|r| {
        link(r);
        r.limits.insert(id(50), roles(&["writer"]));
    });
    assert_eq!(narrower, [""; 0]);
}

#[test]
fn someone_who_sees_less_makes_the_same_game_packs() {
    let whole = stories();
    let stored = |r: &Record| (r.canonical().unwrap(), r.hash().unwrap());
    let mut page =
        json!({ "types": whole.types, "live": null, "languages": ["pt-BR"], "next": null });
    let (mut records, mut unseen) = (Vec::new(), Vec::new());
    for record in whole.records.values() {
        let (_, hash) = stored(record);
        if !record.roles.is_empty() {
            unseen.push(json!({ "id": record.id, "live": null, "draft": hash }));
            continue;
        }
        let mut seen = record.clone();
        seen.values.remove(&id(26));
        if let Some(parts) = seen.values.get_mut(&id(51)).and_then(Value::as_array_mut) {
            parts.retain(|p| p.get("roles").is_none());
        }
        let (body, own) = stored(&seen);
        let whole = (own != hash).then_some(hash);
        let draft = json!({ "body": body, "hash": own, "whole": whole, "ready": true, "needs_build": false });
        records.push(json!({ "live": null, "draft": draft }));
    }
    page["records"] = json!(records);
    page["unseen"] = json!(unseen);
    let mut stage = Stage::default();
    stage.add(serde_json::from_value(page).unwrap()).unwrap();
    let (seen, left_out) = stage.passing();
    assert_eq!(left_out, []);
    assert_eq!(seen.filtered.len(), 3);
    let (all, some) = (all_packs(&whole), all_packs(&seen));
    assert_eq!(some.content_hash, all.content_hash);
    for kind in PackKind::GAME {
        assert_eq!(some.pack(kind), all.pack(kind));
    }
}

/// A nest whose eggs are picked by weight. The third is internal, and the second is of a fruit that isn't listed.
fn nest() -> Release {
    let mut release = release();
    let types: Vec<TypeDef> = serde_json::from_value(json!([
        { "id": id(5), "name": "Nest", "class": "entity", "label": "Nest", "plural": "Nests", "key": "nest", "field": [
            { "id": id(51), "name": "eggs", "label": "Eggs", "kind": "struct", "shape": "Egg", "repeat": "list", "needed_by": ["server"] } ]},
        { "id": id(6), "name": "Egg", "class": "struct", "label": "Egg", "field": [
            { "id": id(61), "name": "fruit", "label": "Fruit", "kind": "ref", "to": ["Fruit"], "required": true, "needed_by": ["server"] },
            { "id": id(62), "name": "weight", "label": "Weight", "kind": "integer", "share": true, "needed_by": ["server"] } ]},
    ]))
    .unwrap();
    release.types.extend(types);
    let mut pear = release.records[&id(APPLE)].clone();
    (pear.id, pear.key, pear.code) = (id(202), "fruit.pear".into(), Some(102));
    pear.mark = Some(Mark::NotListed);
    pear.marks.clear();
    let egg = |n: u128, fruit: u128, weight: i64| json!({ "id": id(n), "value": { (id(61).to_string()): id(fruit), (id(62).to_string()): weight } });
    let mut secret = egg(73, APPLE, 5);
    secret["mark"] = json!("internal");
    let eggs = json!([egg(71, APPLE, 70), egg(72, 202, 25), secret]);
    let nest = record(500, 5, "nest.old", None, &[(51, eggs)]);
    release.records.extend([(pear.id, pear), (nest.id, nest)]);
    release
}

#[test]
fn hidden_items_count_as_other() {
    let release = nest();
    assert_eq!(errors(&release), Vec::<String>::new());
    let packs = all_packs(&release);
    let eggs = |kind| &packs.pack(kind)["types"]["Nest"][id(500).to_string()]["eggs"];
    assert_eq!(
        *eggs(PackKind::Public),
        json!([{ "id": id(71), "fruit": id(APPLE), "weight": 70 }, { "other": 30 }])
    );
    assert_eq!(eggs(PackKind::Server).as_array().unwrap().len(), 3);
    // It also passes the check that hidden values change nothing the public sees.
    let built = build(None, &release, false, None).unwrap();
    // The website's files are in a pack of their own.
    assert_eq!(built.packs.len(), PackKind::ALL.len() + 1);
}

#[test]
fn a_release_names_the_images_it_needs() {
    const ICON: u128 = 26;
    let mut release = with(|r| drop(r.values.insert(id(ICON), json!("ab".repeat(32)))));
    release.types[1].fields.push(
        serde_json::from_value(json!({
            "id": id(ICON), "name": "icon", "label": "Icon", "kind": "image", "needed_by": ["client"]
        }))
        .unwrap(),
    );
    assert_eq!(errors(&release), Vec::<String>::new());
    let packs = all_packs(&release);
    let icon = &packs.pack(PackKind::Client)["types"]["Fruit"][id(APPLE).to_string()]["icon"];
    let images: Vec<String> = release.images().into_iter().collect();
    assert_eq!(images, [icon.as_str().unwrap()]);
}

#[test]
fn the_class_follows_what_changed() {
    let live = release();
    let class = |next: &Release| classify(&live, next, false).unwrap().map(|c| c.class);
    assert_eq!(class(&live), None);
    let name = json!({ "text": { "en": "Pear", "pt-BR": "Pera" } });
    let text = with(|r| drop(r.values.insert(id(NAME), name)));
    assert_eq!(class(&text), Some(ReleaseClass::Text));
    let marked = with(|r| r.mark = Some(Mark::NotListed));
    assert_eq!(class(&marked), Some(ReleaseClass::Text));
    let data = with(|r| drop(r.values.insert(id(CAP), json!(60))));
    assert_eq!(class(&data), Some(ReleaseClass::Data));
    let constant = with(|r| r.used_by_code = true);
    assert_eq!(class(&constant), Some(ReleaseClass::Game));
    let mut label = live.clone();
    label.types[1].fields[0].label = "Title".into();
    assert_eq!(class(&label), Some(ReleaseClass::Text));
    let mut structure = live.clone();
    structure.types[1].fields[2].name = "limit".into();
    assert_eq!(class(&structure), Some(ReleaseClass::Game));
    assert_eq!(
        classify(&live, &text, true).unwrap().unwrap().class,
        ReleaseClass::Game
    );
}

#[test]
fn a_server_only_field_leaves_the_client_fingerprint_alone() {
    let before = all_packs(&release());
    let mut next = release();
    next.types[1].fields.remove(4);
    let after = all_packs(&next);
    assert_eq!(before.client_fingerprint, after.client_fingerprint);
    assert_ne!(before.server_fingerprint, after.server_fingerprint);
}

#[test]
fn mistakes_in_types_are_named() {
    let mut release = release();
    release.records.clear();
    release.types[1].fields[2].min = Some(100);
    release.types[1].fields[4].name = "Luck".into();
    release.types[1].fields[1].to = vec!["Tree".into()];
    assert_eq!(
        errors(&release),
        [
            "Fruit: family: there is no type named Tree",
            "Fruit: cap: the default must be at least 100",
            "Fruit: Luck: the name must be in snake_case",
        ]
    );
}

#[test]
fn generated_code_has_only_the_named_records() {
    let files = cpp::generate(&with(|r| r.used_by_code = true)).unwrap();
    let ids = &files["GTContentIds.h"];
    assert!(ids.contains("FruitApple(0x00000000, 0x00000000, 0x00000000, 0x000000C9)"));
    assert!(!ids.contains("KindFruit"));
    let header = &files["GTFruitContent.h"];
    assert!(header.contains("enum class EGTFruitTaste : uint8"));
    assert!(header.contains("FGTKindRef Family;"));
    assert!(
        files["GTFruitContent.cpp"].contains("{TEXT(\"very_sweet\"), EGTFruitTaste::VerySweet}")
    );
    let packs = all_packs(&with(|r| r.used_by_code = true));
    assert!(ids.contains(&packs.server_fingerprint) && ids.contains(&packs.client_fingerprint));
}

fn stage(live: Release, drafts: &[(Record, bool)]) -> Stage {
    Stage {
        types: live.types.clone(),
        languages: live.languages.clone(),
        live: Some(("0.1.0".into(), live)),
        drafts: drafts
            .iter()
            .map(|(record, ready)| {
                let draft = Draft {
                    record: record.clone(),
                    hash: record.hash().unwrap(),
                    filtered: false,
                    ready: *ready,
                    needs_build: false,
                };
                (record.id, draft)
            })
            .collect(),
        ..Stage::default()
    }
}

fn apple(change: impl FnOnce(&mut Record)) -> Record {
    let mut apple = release().records[&id(APPLE)].clone();
    change(&mut apple);
    apple
}

#[test]
fn a_candidate_takes_only_ready_drafts() {
    let pear = record(202, FRUIT, "fruit.pear", Some(102), &[]);
    let bigger = apple(|a| drop(a.values.insert(id(CAP), json!(60))));
    let stage = stage(release(), &[(bigger.clone(), true), (pear, false)]);
    let candidate = stage.candidate(&Default::default(), false);
    assert_eq!(candidate.records, [(id(APPLE), bigger.hash().unwrap())]);
    assert!(!candidate.release.records.contains_key(&id(202)));
    let built = build(stage.live(), &candidate.release, false, None).unwrap();
    assert_eq!(built.class, ReleaseClass::Data);
    let request = built.candidate_request(&candidate, &stage, false).unwrap();
    assert_eq!(request["rules_pack"], json!(built.packs[2].hash));
    assert_eq!(request["records"][0]["id"], json!(id(APPLE)));

    let none = stage.candidate(&[id(APPLE)].into(), false);
    assert!(none.records.is_empty());
    assert!(matches!(
        build(stage.live(), &none.release, false, None),
        Err(StageError::Nothing)
    ));
}

#[test]
fn a_fix_goes_out_while_new_fields_wait() {
    let fixed = apple(|r| drop(r.values.insert(id(CAP), json!(60))));
    let mut stage = stage(release(), &[(fixed, true)]);
    assert!(!stage.types_changed());
    let field = json!({ "id": id(99), "name": "ripe", "label": "Ripe", "kind": "boolean", "needed_by": ["client"] });
    stage.types[0]
        .fields
        .push(serde_json::from_value(field).unwrap());
    assert!(stage.types_changed());
    let class = |stage: &Stage, live_types| {
        let next = stage.candidate(&Default::default(), live_types);
        let built = build(stage.live(), &next.release, next.needs_build, None).unwrap();
        (built.class, next.waiting)
    };
    assert_eq!(class(&stage, false), (ReleaseClass::Game, vec![]));
    assert_eq!(class(&stage, true), (ReleaseClass::Data, vec![]));
    // A draft with a value in the new field waits for it.
    let draft = stage.drafts.get_mut(&id(APPLE)).unwrap();
    draft.record.values.insert(id(99), json!(true));
    let next = stage.candidate(&Default::default(), true);
    assert_eq!(
        (next.records, next.waiting),
        (vec![], vec!["fruit.apple".to_string()])
    );
}

#[test]
fn a_dev_build_leaves_out_what_fails() {
    // The kind has no valid key, so the fruit that points to it falls out too.
    let nuts = record(102, KIND, "Nuts!", None, &[(PARENT, json!(id(100)))]);
    let hazel = record(
        203,
        FRUIT,
        "fruit.hazel",
        Some(103),
        &[
            (
                NAME,
                json!({ "text": { "en": "Hazelnut", "pt-BR": "Avelã" } }),
            ),
            (FAMILY, json!(id(102))),
        ],
    );
    let bigger = apple(|a| drop(a.values.insert(id(CAP), json!(60))));
    let stage = stage(release(), &[(nuts, true), (hazel, true), (bigger, false)]);
    let (built, left_out) = stage.passing();
    assert_eq!(built.records[&id(APPLE)].values[&id(CAP)], json!(60));
    assert!(!built.records.contains_key(&id(102)) && !built.records.contains_key(&id(203)));
    assert!(left_out.iter().any(|p| p.subject == Some(id(203))));
}

#[test]
fn a_restore_keeps_what_was_added_and_what_the_client_needs() {
    let mut old = release();
    let secret = old.records.get_mut(&id(APPLE)).unwrap();
    secret.mark = Some(Mark::Internal);
    secret
        .values
        .insert(id(999), json!("from a field that is gone"));
    let mut live = release();
    let pear = apple(|p| {
        p.id = id(202);
        p.key = "fruit.pear".into();
        p.code = Some(102);
    });
    live.records.insert(id(202), pear);
    let stage = stage(live, &[]);
    let restored = stage.restore(&old);
    assert_eq!(restored.changed.len(), 2);
    assert!(restored.release.records[&id(202)].retired);
    let apple = &restored.release.records[&id(APPLE)];
    assert_eq!(apple.mark, Some(Mark::NotListed));
    assert_eq!(apple.mark_of(id(NAME)), Some(Mark::NotListed));
    assert_eq!(
        apple.mark_of(id(SECRET)),
        Some(Mark::Internal),
        "the client doesn't need it"
    );
    assert!(!apple.values.contains_key(&id(999)));
    assert!(
        restored
            .notes
            .iter()
            .any(|n| n.contains("its field is gone"))
    );
    assert!(
        restored
            .notes
            .iter()
            .any(|n| n.contains("stays as retired"))
    );
    build(stage.live(), &restored.release, false, Some(&old)).unwrap();
}

#[test]
fn a_restore_may_miss_translations() {
    let mut old = release();
    let name = json!({ "text": { "en": "Old apple" } });
    let values = &mut old.records.get_mut(&id(APPLE)).unwrap().values;
    values.insert(id(NAME), name);
    let mut live = release();
    live.languages = vec!["pt-BR".into()];
    let stage = stage(live, &[]);
    let restored = stage.restore(&old);
    assert!(build(stage.live(), &restored.release, false, None).is_err());
    let built = build(stage.live(), &restored.release, false, Some(&old)).unwrap();
    assert_eq!(built.warnings.len(), 1);
}

#[test]
fn the_review_reads_like_people_write() {
    let mut before = release();
    let marks = &mut before.records.get_mut(&id(APPLE)).unwrap().marks;
    marks.insert(id(TASTE), Mark::NotListed);
    let mut after = release();
    let values = &mut after.records.get_mut(&id(APPLE)).unwrap().values;
    values.insert(id(FAMILY), json!(id(100)));
    let found = changes(Some(&before), &after);
    assert_eq!(found.len(), 1);
    assert_eq!(
        (found[0].kind, found[0].key.as_str()),
        (ChangeKind::Changed, "fruit.apple")
    );
    assert_eq!(found[0].now_public, ["Taste"]);
    let family = found[0]
        .fields
        .iter()
        .find(|f| f.label == "Family")
        .unwrap();
    assert_eq!(
        (family.before.as_str(), family.after.as_str()),
        ("kind.fruit.tree", "kind.fruit")
    );
    assert!(
        changes(None, &after)
            .iter()
            .all(|c| c.kind == ChangeKind::New)
    );
}

/// How long a full release takes with 10,000 entities and 3 languages. Run it with
/// `cargo test -p game_content --release -- --ignored --nocapture`.
#[test]
#[ignore = "a measurement, not a check"]
fn a_large_release_compiles_in_time() {
    let mut live = release();
    live.languages = vec!["es".into(), "pt-BR".into()];
    let words = "A sentence about it that is about as long as most descriptions are.";
    let fruit = live.types.iter_mut().find(|t| t.id == id(FRUIT)).unwrap();
    fruit.codes = Some(CodeRange {
        from: 100,
        to: 20_000,
    });
    fruit.fields[0].max_length = Some(400);
    fruit.fields[0].name = "display_name".into();
    live.records.remove(&id(APPLE));
    for n in 0..10_000_u32 {
        let name = json!({ "text": { "en": format!("{words} {n}"), "es": words, "pt-BR": words } });
        let fruit = record(
            1000 + u128::from(n),
            FRUIT,
            &format!("fruit.n{n}"),
            Some(100 + n),
            &[
                (NAME, name),
                (FAMILY, json!(id(TREE_FRUIT))),
                (TASTE, json!(id(SWEET))),
                (CAP, json!(n + 1)),
                (SECRET, json!(n)),
            ],
        );
        live.records.insert(fruit.id, fruit);
    }
    let changed = live.records.get_mut(&id(1000)).unwrap();
    let mut bigger = changed.clone();
    bigger.values.insert(id(CAP), json!(5));
    let stage = stage(live, &[(bigger, true)]);
    let start = std::time::Instant::now();
    let candidate = stage.candidate(&Default::default(), false);
    let built = build(stage.live(), &candidate.release, false, None).unwrap();
    println!("built in {:?}", start.elapsed());
    for pack in &built.packs {
        println!("{} pack: {} KB", pack.kind.name(), pack.text.len() / 1024);
    }
    assert!(start.elapsed().as_secs() < 120);
}

/// A quest with kept steps, a gate that can hold gates, a table per level and a decimal.
fn quest_types() -> Vec<TypeDef> {
    serde_json::from_value(json!([
        { "id": id(1), "name": "Quest", "class": "entity", "label": "Quest", "plural": "Quests", "key": "quest", "field": [
            { "id": id(10), "name": "starts", "label": "Starts", "kind": "date_time", "needed_by": ["server"] },
            { "id": id(11), "name": "needs", "label": "Needs", "kind": "variant", "shape": "Gate", "repeat": "list", "needed_by": ["server", "client"] },
            { "id": id(12), "name": "steps", "label": "Steps", "kind": "struct", "shape": "Step", "repeat": "kept_list", "needed_by": ["server", "client"] },
            { "id": id(13), "name": "gold", "label": "Gold", "kind": "integer", "min": 0, "repeat": "table", "levels": { "from": 1, "to": 3 }, "needed_by": ["server", "api"] },
            { "id": id(14), "name": "bonus", "label": "Bonus", "kind": "percent", "places": 1, "max": 1000, "needed_by": ["server"] },
        ]},
        { "id": id(2), "name": "Gate", "class": "variant", "label": "Gate", "case": [
            { "id": id(20), "name": "any_of", "label": "Any of", "field": [
                { "id": id(21), "name": "gates", "label": "Gates", "kind": "variant", "shape": "Gate", "repeat": "list" },
            ]},
            { "id": id(22), "name": "done", "label": "Quest done", "field": [
                { "id": id(23), "name": "quest", "label": "Quest", "kind": "ref", "to": ["Quest"], "required": true },
            ]},
        ]},
        { "id": id(3), "name": "Step", "class": "struct", "label": "Step", "field": [
            { "id": id(30), "name": "text", "label": "Text", "kind": "text", "translated": true, "required": true, "token": [{ "name": "count", "example": "3" }] },
            { "id": id(31), "name": "next", "label": "Next", "kind": "item", "items_of": "steps" },
            { "id": id(32), "name": "chance", "label": "Chance", "kind": "percent", "places": 2, "needed_by": ["server"] },
        ]},
    ]))
    .unwrap()
}

fn step(n: u128, text: &str, next: Option<u128>) -> Value {
    let mut value =
        json!({ id(30).to_string(): { "text": { "en": text } }, id(32).to_string(): 1250 });
    if let Some(next) = next {
        value[id(31).to_string()] = json!(id(next));
    }
    json!({ "id": id(n), "value": value })
}

fn gate_done(n: u128, quest: u128) -> Value {
    json!({ "id": id(n), "value": { "case": id(22), "values": { id(23).to_string(): id(quest) } } })
}

fn quests() -> Release {
    let inner = json!([gate_done(500, 100)]);
    let any = json!({ "id": id(501), "value": { "case": id(20), "values": { id(21).to_string(): inner } } });
    let records = [
        record(100, 1, "quest.first", None, &[(13, json!([1, 2, 3]))]),
        record(
            101,
            1,
            "quest.second",
            None,
            &[
                (10, json!("2026-12-24T10:00:00Z")),
                (11, json!([any])),
                (
                    12,
                    json!([
                        step(200, "Get {count}|plural(one=nut,other=nuts)", Some(201)),
                        step(201, "Rest", None)
                    ]),
                ),
                (13, json!([10, 20, 30])),
                (14, json!(125)),
            ],
        ),
    ];
    Release {
        types: quest_types(),
        records: records.into_iter().map(|r| (r.id, r)).collect(),
        languages: Vec::new(),
        ..Release::default()
    }
}

fn second(change: impl FnOnce(&mut Record)) -> Release {
    let mut release = quests();
    change(release.records.get_mut(&id(101)).unwrap());
    release
}

#[test]
fn parts_lists_and_tables_are_packed_by_name() {
    let release = quests();
    assert_eq!(errors(&release), [""; 0]);
    let compiled = all_packs(&release);
    let quest = &compiled.pack(PackKind::Server)["types"]["Quest"][id(101).to_string()];
    assert_eq!(
        quest["needs"],
        json!([{ "id": id(501), "case": "any_of", "gates": [{ "id": id(500), "case": "done", "quest": id(100) }] }])
    );
    assert_eq!(quest["steps"][0]["next"], json!(id(201)));
    assert_eq!(quest["steps"][0]["chance"], 1250);
    assert_eq!(quest["gold"], json!([10, 20, 30]));
    let client = &compiled.pack(PackKind::Client)["types"]["Quest"][id(101).to_string()];
    assert_eq!(
        client["steps"][0].get("chance"),
        None,
        "only servers have it"
    );
    assert_eq!(
        compiled.pack(PackKind::Rules)["types"]["Quest"][id(101).to_string()]["gold"],
        json!([10, 20, 30])
    );
    assert!(
        compiled.pack(PackKind::Server)["types"]
            .get("Gate")
            .is_none(),
        "a part has no table"
    );
    assert_eq!(all_packs(&quests()), compiled, "twice gives the same");
}

#[test]
fn mistakes_inside_parts_are_named() {
    let says = |field: u128, value: Value| {
        errors(&second(|r| {
            r.values.insert(id(field), value);
        }))
    };
    let only =
        |found: Vec<String>, text: &str| assert_eq!(found, [format!("quest.second, {text}")]);
    only(
        says(13, json!([1, 2])),
        "Gold: must have a value for each level from 1 to 3",
    );
    only(
        says(13, json!([1, -2, 3])),
        "Gold: level 2: must be at least 0",
    );
    only(says(14, json!(1001)), "Bonus: must be at most 100%");
    only(
        says(10, json!("2026-02-30T10:00:00Z")),
        "Starts: must be a moment such as 2026-12-24T10:00:00Z",
    );
    only(
        says(12, json!([step(200, "Go", Some(9))])),
        "Steps: item 1, Next: it points to an item that doesn't exist",
    );
    only(
        says(12, json!([step(200, "Go {who}", None)])),
        "Steps: item 1: Text: has {who}, which this text can't fill in",
    );
    only(
        says(12, json!([step(200, "", None)])),
        "Steps: item 1, Text: it has no English text",
    );
    only(
        says(12, json!([step(200, "Go", None), step(200, "On", None)])),
        "Steps: item 2: needs an id of its own",
    );
    only(
        says(11, json!([gate_done(500, 999)])),
        "Needs: item 1, Quest: it points to a record that doesn't exist",
    );
    only(
        says(11, json!([gate_done(500, 101)])),
        "Needs: item 1, Quest: it leads back to itself",
    );
    let mut deep = json!([gate_done(500, 100)]);
    for n in 0..8 {
        deep = json!([{ "id": id(600 + n), "value": { "case": id(20), "values": { id(21).to_string(): deep } } }]);
    }
    assert!(says(11, deep)[0].ends_with("has more than 8 parts inside each other"));
}

#[test]
fn a_kept_item_is_retired_and_a_hidden_one_stays_out_of_the_client() {
    let live = quests();
    let steps = |value: Value| {
        second(|r| {
            r.values.insert(id(12), value);
        })
    };
    let gone = steps(json!([step(201, "Rest", None)]));
    let found: Vec<String> = check(&gone, Some(&live))
        .into_iter()
        .map(|p| p.text)
        .collect();
    assert_eq!(
        found,
        ["quest.second, Steps: item 1 has been live, so it can be retired but not removed"]
    );
    let mut old = step(200, "Get {count}", None);
    old["retired"] = json!(true);
    old["mark"] = json!("not_listed");
    let kept = steps(json!([old, step(201, "Rest", None)]));
    assert!(check(&kept, Some(&live)).is_empty());
    let packed = all_packs(&kept);
    let first = &packed.pack(PackKind::Client)["types"]["Quest"][id(101).to_string()]["steps"][0];
    assert_eq!(
        (&first["retired"], &first["not_listed"]),
        (&json!(true), &json!(true))
    );
    let mut old = step(200, "Get {count}", None);
    old["mark"] = json!("internal");
    assert!(errors(&steps(json!([old])))[0].contains("can't be internal"));
}

#[test]
fn a_review_compares_lists_item_by_item() {
    let next = second(|r| {
        r.values.insert(
            id(12),
            json!([step(201, "Sleep", None), step(202, "Eat", None)]),
        );
        r.values.insert(id(13), json!([10, 25, 30]));
    });
    let found = change(&quests(), &next, id(101)).unwrap();
    let rows: Vec<(&str, &str, &str)> = found
        .fields
        .iter()
        .map(|f| (f.label.as_str(), f.before.as_str(), f.after.as_str()))
        .collect();
    let first = format!(
        "Text Get {{count}}|plural(one=nut,other=nuts); Next item {}; Chance 12.5%",
        id(201)
    );
    assert_eq!(
        rows,
        [
            (
                "Steps, item 1",
                "Text Rest; Chance 12.5%",
                "Text Sleep; Chance 12.5%"
            ),
            ("Steps, item 2", "", "Text Eat; Chance 12.5%"),
            ("Steps, removed", first.as_str(), ""),
            ("Gold", "1: 10\n2: 20\n3: 30", "1: 10\n2: 25\n3: 30"),
        ]
    );
    let used: Vec<_> = next
        .used_by(id(100))
        .into_iter()
        .map(|(r, f)| (r.key.as_str(), f))
        .collect();
    assert_eq!(used, [("quest.second", "Needs")]);
}

#[test]
fn mistakes_in_parts_of_types_are_named() {
    let says = |change: &dyn Fn(&mut Vec<TypeDef>)| {
        let mut release = Release {
            types: quest_types(),
            ..Release::default()
        };
        change(&mut release.types);
        errors(&release).join("\n")
    };
    assert_eq!(says(&|_| {}), "");
    assert!(says(&|t| t[1].cases[0].fields[0].repeat = None).contains("only in a list"));
    assert!(
        says(&|t| t[0].fields[2].shape = Some("Gate".into()))
            .contains("must name a struct or variant")
    );
    assert!(says(&|t| t[0].fields[3].levels = None).contains("a table needs its levels"));
    assert!(says(&|t| t[0].fields[4].places = None).contains("between 1 and 6 decimal places"));
    assert!(says(&|t| t[2].key = "step".into()).contains("a part of a record"));
}

#[test]
fn a_preview_is_never_released() {
    let mut types = quest_types();
    types[0].preview = true;
    let mut stage = Stage {
        types,
        ..Stage::default()
    };
    for record in quests().records.into_values() {
        let hash = record.hash().unwrap();
        stage.drafts.insert(
            record.id,
            Draft {
                record,
                hash,
                filtered: false,
                ready: true,
                needs_build: false,
            },
        );
    }
    assert_eq!(stage.everything().records.len(), 2);
    let (passing, left_out) = stage.passing();
    assert!(passing.records.is_empty() && left_out.is_empty());
    assert!(passing.type_by_name("Quest").is_none());
    assert!(
        stage
            .candidate(&Default::default(), false)
            .records
            .is_empty()
    );
}

#[test]
fn new_fields_take_the_values_of_the_ones_they_replace() {
    let old = quest_types();
    let field = |json: Value| -> FieldDef { serde_json::from_value(json).unwrap() };
    let mut new = quest_types();
    // Whole gold per level becomes a decimal, and the bonus moves into a struct.
    new[0].fields[3] = field(
        json!({ "id": id(40), "name": "gold", "label": "Gold", "kind": "decimal", "places": 2,
        "repeat": "table", "levels": { "from": 1, "to": 3 }, "needed_by": ["server"], "from": { "field": id(13) } }),
    );
    new[0].fields[4] = field(
        json!({ "id": id(41), "name": "extra", "label": "Extra", "kind": "struct", "shape": "Extra",
        "needed_by": ["server"] }),
    );
    new.push(serde_json::from_value(json!({ "id": id(4), "name": "Extra", "class": "struct", "label": "Extra", "field": [
        { "id": id(42), "name": "bonus", "label": "Bonus", "kind": "integer", "from": { "field": id(14), "convert": "round" } },
    ]})).unwrap());
    assert!(type_changes(&old, &new).is_empty());
    let mut record = quests().records[&id(101)].clone();
    record.marks.insert(id(14), Mark::Internal);
    let next = converted(&old, &new, &record).unwrap().unwrap();
    assert_eq!(next.values[&id(40)], json!([1000, 2000, 3000]));
    assert_eq!(
        next.values[&id(41)],
        json!({ id(42).to_string(): 13 }),
        "12.5 rounds away from zero"
    );
    assert!(!next.values.contains_key(&id(13)) && !next.values.contains_key(&id(14)));
    assert_eq!(
        next.marks[&id(41)],
        Mark::Internal,
        "what was hidden stays hidden"
    );
    assert_eq!(converted(&old, &new, &next).unwrap(), None);

    new.last_mut().unwrap().fields[0]
        .from
        .as_mut()
        .unwrap()
        .convert = None;
    assert!(
        converted(&old, &new, &record)
            .unwrap_err()
            .contains("would lose decimals")
    );
    let mut same_id = quest_types();
    same_id[0].fields[4].kind = FieldKind::Decimal;
    assert!(type_changes(&old, &same_id)[0].contains("another kind of value"));
}

#[test]
fn generated_code_reads_parts() {
    let files = cpp::generate(&quests()).unwrap();
    let shapes = &files["GTContentShapes.h"];
    // A gate holds a list of gates, which Unreal's properties can't describe.
    assert!(shapes.contains("\t/** Gates. */\n\tTArray<FGTGateData> Gates;"));
    assert!(
        shapes.contains(
            "UPROPERTY(BlueprintReadOnly, Category = \"Gate\")\n\tFGTGateAnyOfData AnyOf;"
        )
    );
    assert!(
        files["GTContentShapes.cpp"].contains("case EGTGateCase::Done:\n\t\tDone.Read(Reader);")
    );
    let quest = &files["GTQuestContent.cpp"];
    assert!(quest.contains("Reader.List<int64>(TEXT(\"gold\"), Gold, 1, [](const FGTContentReader& Each, int64& Value) { Each.Integer(TEXT(\"\"), Value); });"));
    assert!(quest.contains("Reader.Decimal(TEXT(\"bonus\"), Bonus, 1);"));
}

const PAGE: u128 = 3;
const TITLE: u128 = 61;
const ENTITY: u128 = 62;
const TEXT: u128 = 63;
const APPLE_PAGE: u128 = 601;

fn words(text: &str) -> Value {
    json!({ "type": "text", "text": text })
}

fn paragraph(n: u128, nodes: Vec<Value>) -> Value {
    json!({ "id": id(n), "type": "ParagraphBlock", "props": { "text": { "en": nodes } } })
}

/// The website's files by path. Each one is what its hash says.
fn website(packs: &Compiled) -> BTreeMap<String, Value> {
    let list = packs.pack(PackKind::Web);
    let part = packs.pack(PackKind::WebPart);
    let paths = list["parts"][0]["files"].as_object().unwrap();
    let read = |hash: &Value| {
        let text = part["files"][hash.as_str().unwrap()]["text"]
            .as_str()
            .unwrap();
        assert_eq!(canonical::sha256(text.as_bytes()), *hash);
        serde_json::from_str(text).unwrap()
    };
    paths
        .iter()
        .map(|(p, hash)| (p.clone(), read(hash)))
        .collect()
}

/// The release with a public page about the apple. One of its blocks is internal.
fn paged(change: impl FnOnce(&mut Record)) -> Release {
    let mut release = release();
    release.languages.clear();
    // Only a type with this field, or a title, has pages.
    let fruit = release
        .types
        .iter_mut()
        .find(|t| t.name == "Fruit")
        .unwrap();
    fruit.fields[0].name = "display_name".into();
    let page: TypeDef = serde_json::from_value(json!({
        "id": id(PAGE), "name": "Page", "class": "page", "label": "Page", "plural": "Pages", "key": "page", "field": [
            { "id": id(TITLE), "name": "title", "label": "Title", "kind": "text", "translated": true, "required": true },
            { "id": id(ENTITY), "name": "entity", "label": "About", "kind": "ref", "to": ["Fruit"] },
            { "id": id(TEXT), "name": "text", "label": "Text", "kind": "blocks" },
        ],
    }))
    .unwrap();
    release.types.push(page);
    let cap = json!({ "type": "value", "record": id(APPLE), "field": id(CAP) });
    let mut secret = paragraph(702, vec![words("Secret orchard")]);
    secret["visibility"] = json!("internal");
    let section = json!({
        "id": id(703), "type": "SectionBlock", "props": {}, "children": [paragraph(704, vec![words("Inside")])],
    });
    let mut record = record(
        APPLE_PAGE,
        PAGE,
        "page.apple",
        None,
        &[
            (TITLE, json!({ "text": { "en": "All about apples" } })),
            (ENTITY, json!(id(APPLE))),
            (
                TEXT,
                json!([
                    paragraph(701, vec![words("At most "), cap]),
                    secret,
                    section
                ]),
            ),
        ],
    );
    change(&mut record);
    release.records.insert(record.id, record);
    release
}

#[test]
fn a_page_is_for_the_website_and_not_for_the_game() {
    let release = paged(|_| {});
    assert_eq!(errors(&release), Vec::<String>::new());
    let mut without = release.clone();
    without.records.remove(&id(APPLE_PAGE));
    let class = classify(&without, &release, false).unwrap().unwrap().class;
    assert_eq!(class, ReleaseClass::Text);

    let packs = all_packs(&release);
    for kind in PackKind::GAME {
        assert!(packs.pack(kind)["types"].get("Page").is_none());
    }
    assert!(
        cpp::generate(&release)
            .unwrap()
            .values()
            .all(|file| !file.contains("Page"))
    );
    let staff = &packs.pack(PackKind::Staff)["types"]["Page"][id(APPLE_PAGE).to_string()]["text"];
    assert_eq!(staff[1]["visibility"], "internal");

    let web = website(&packs);
    let apple = &web["en/fruits/apple"];
    assert_eq!(apple["name"], "Apple");
    let blocks = apple["blocks"].as_array().unwrap();
    assert_eq!(blocks.len(), 2);
    assert_eq!(blocks[0]["props"]["text"][1]["text"], "50");
    assert_eq!(
        blocks[1]["children"][0]["props"]["text"][0]["text"],
        "Inside"
    );
    assert!(!packs.pack(PackKind::WebPart).to_string().contains("Secret"));
    // The page is found through what it is about.
    assert!(!web.contains_key("en/pages/apple"));
    assert!(!web.contains_key("en/pages"));
    // The index names the list by its hash, and the list the page.
    let fruits = &web["en/index"]["types"][0];
    assert_eq!(
        fruits["file"],
        canonical::sha256(canonical::to_string(&web["en/fruits"]).unwrap().as_bytes())
    );
    let row = &web["en/fruits"]["records"][0];
    assert_eq!(row["address"], "fruits/apple");
    assert_eq!(
        row["file"],
        canonical::sha256(canonical::to_string(apple).unwrap().as_bytes())
    );
    // The companion app gets the same pages in one file.
    let public = packs.pack(PackKind::Public);
    let fruits = &public["wiki"]["en"][0];
    assert_eq!(
        (&fruits["plural"], &fruits["pages"][0]),
        (&json!("Fruits"), apple)
    );
    assert!(!public.to_string().contains("Secret"));
    build(None, &release, false, None).unwrap();
}

#[test]
fn an_internal_page_leaves_the_facts_of_its_entity() {
    let release = paged(|page| page.mark = Some(Mark::Internal));
    let packs = all_packs(&release);
    let apple = &website(&packs)["en/fruits/apple"];
    assert!(apple["sections"].to_string().contains("50"));
    assert!(apple.get("blocks").is_none());
}

/// Lore, with an address of its own unless there is none.
fn lore(address: Option<&str>) -> Release {
    const ADDRESS: u128 = 64;
    let mut release = paged(|page| {
        page.values.remove(&id(ENTITY));
        if let Some(address) = address {
            page.values.insert(id(ADDRESS), json!(address));
        }
    });
    let ty = release.types.iter_mut().find(|t| t.name == "Page").unwrap();
    let field = json!({ "id": id(ADDRESS), "name": "address", "label": "Address", "kind": "text" });
    ty.fields.push(serde_json::from_value(field).unwrap());
    release
}

#[test]
fn a_page_can_have_an_address_of_its_own() {
    let web = website(&all_packs(&lore(None)));
    assert_eq!(web["en/pages/apple"]["name"], "All about apples");
    let mut other = lore(Some("The First Apple!"));
    let web = website(&all_packs(&other));
    assert!(web.contains_key("en/pages/the-first-apple"));
    assert!(!web.contains_key("en/pages/apple"));

    let mut twin = other.records[&id(APPLE_PAGE)].clone();
    (twin.id, twin.key) = (id(602), "page.twin".into());
    twin.values.remove(&id(TEXT));
    other.records.insert(twin.id, twin);
    assert_eq!(
        errors(&other),
        [
            "page.twin, Address: its address on the wiki, pages/the-first-apple, already belongs to page.apple"
        ]
    );
}

#[test]
fn patch_notes_tell_what_readers_notice() {
    let before = paged(|_| {});
    let mut after = before.clone();
    let apple = after.records.get_mut(&id(APPLE)).unwrap();
    apple.values.insert(id(CAP), json!(60));
    let changes = public_changes(&before, &after);
    let (record, change) = &changes[0];
    assert_eq!((changes.len(), *record), (1, id(APPLE)));
    assert_eq!(change["address"], "fruits/apple");
    assert_eq!(change["en"]["kind"], "changed");
    let facts = change["en"]["facts"].as_array().unwrap();
    assert_eq!(facts.len(), 1);
    assert_eq!(
        facts[0].as_array().unwrap()[1..],
        [json!("50"), json!("60")]
    );

    // A type can say which way is better for players.
    let says = |release: &Release, better: Better| {
        let mut release = release.clone();
        let fruit = release.types.iter_mut().find(|t| t.name == "Fruit");
        let cap = fruit.unwrap().fields.iter_mut().find(|f| f.id == id(CAP));
        cap.unwrap().better = Some(better);
        release
    };
    for (better, verdict) in [(Better::More, "better"), (Better::Less, "worse")] {
        let changes = public_changes(&before, &says(&after, better));
        assert_eq!(changes[0].1["en"]["facts"][0][3], verdict);
    }

    // What was hidden is new, and nothing tells that it was there. What becomes hidden is left out.
    let mut hidden = after.clone();
    hidden.records.get_mut(&id(APPLE)).unwrap().mark = Some(Mark::Internal);
    hidden.records.remove(&id(APPLE_PAGE));
    let apple_in = |changes: Vec<(Uuid, Value)>| changes.into_iter().find(|(r, _)| *r == id(APPLE));
    let (_, change) = apple_in(public_changes(&hidden, &after)).unwrap();
    assert_eq!(change["en"]["kind"], "new");
    assert_eq!(change["en"]["facts"], json!([]));
    assert!(apple_in(public_changes(&after, &hidden)).is_none());

    // The value of a field that was hidden isn't told either.
    let mut unlisted = before.clone();
    unlisted.records.remove(&id(APPLE_PAGE));
    let apple = unlisted.records.get_mut(&id(APPLE)).unwrap();
    apple.marks.insert(id(CAP), Mark::NotListed);
    let (_, change) = apple_in(public_changes(&unlisted, &after)).unwrap();
    assert_eq!(change["en"]["facts"][0][1], Value::Null);
}

#[test]
fn a_page_shows_only_what_its_readers_may_see() {
    let mut release = paged(|_| {});
    let apple = release.records.get_mut(&id(APPLE)).unwrap();
    apple.marks.insert(id(CAP), Mark::NotListed);
    assert_eq!(
        errors(&release),
        ["page.apple, Text: block 1: it shows something of fruit.apple that isn't public"]
    );
    let twice = |page: &mut Record| {
        let blocks = page.values.get_mut(&id(TEXT)).unwrap();
        blocks[2]["children"][0]["id"] = json!(id(701));
    };
    assert_eq!(
        errors(&paged(twice)),
        ["page.apple, Text: has a block without an id of its own"]
    );
    let mut translated = paged(|_| {});
    translated.languages = vec!["pt-BR".into()];
    let found = errors(&translated);
    assert!(
        found.contains(&"page.apple, Text: block 1: the pt-BR text isn't translated yet".into())
    );
    assert!(!found.iter().any(|e| e.contains("block 2")), "{found:?}");
}

#[test]
fn an_internal_document_is_in_no_release() {
    let doc = |mark| {
        paged(|page| {
            page.mark = mark;
            page.values.remove(&id(ENTITY));
        })
        .records[&id(APPLE_PAGE)]
            .clone()
    };
    let mut live = paged(|_| {});
    live.records.remove(&id(APPLE_PAGE));
    let internal = stage(live.clone(), &[(doc(Some(Mark::Internal)), true)]);
    assert!(
        internal
            .candidate(&Default::default(), false)
            .records
            .is_empty()
    );
    let published = stage(live.clone(), &[(doc(None), true)]);
    assert_eq!(
        published
            .candidate(&Default::default(), false)
            .records
            .len(),
        1
    );
    // One that was public stays release content.
    live.records.insert(id(APPLE_PAGE), doc(None));
    let hidden = stage(live, &[(doc(Some(Mark::Internal)), true)]);
    assert_eq!(
        hidden.candidate(&Default::default(), false).records.len(),
        1
    );
}

#[test]
fn a_review_compares_pages_block_by_block() {
    let before = paged(|_| {});
    let after = paged(|page| {
        let blocks = page.values.get_mut(&id(TEXT)).unwrap();
        blocks[1].as_object_mut().unwrap().remove("visibility");
        blocks[2]["children"] = json!([]);
        blocks[0]["props"]["text"]["en"][0]["text"] = json!("Never more than ");
    });
    let found = change(&before, &after, id(APPLE_PAGE)).unwrap();
    let rows: Vec<(&str, &str, &str)> = found
        .fields
        .iter()
        .map(|f| (f.label.as_str(), f.before.as_str(), f.after.as_str()))
        .collect();
    assert_eq!(
        rows,
        [
            ("Text, block 1", "At most 50", "Never more than 50"),
            (
                "Text, block 2",
                "Secret orchard (Staff only)",
                "Secret orchard"
            ),
            ("Text, removed", "Inside", ""),
        ]
    );
    assert_eq!(found.now_public, ["Text, some blocks"]);
    assert_eq!(before.used_by(id(APPLE)).len(), 2);
}

#[test]
fn a_view_has_only_what_players_see() {
    let fact = |label: &str, value: &str| (label.to_string(), value.to_string());
    let named = |mut release: Release| {
        release.types[1].fields[0].name = "display_name".into();
        release
    };
    let release = named(release());
    let apple = &release.records[&id(APPLE)];
    let view = release.view(apple, "pt-BR", false).unwrap();
    assert_eq!((view.name.as_str(), view.kind.as_str()), ("Maçã", "Fruit"));
    let family = fact("Family", "kind.fruit.tree");
    let (cap, taste) = (fact("Cap", "50"), fact("Taste", "Very sweet"));
    let luck = fact("Luck", "7");
    assert_eq!(
        view.sections[0].1,
        [family.clone(), cap.clone(), taste.clone(), luck]
    );
    // The game gets less.
    let view = release.view(apple, "en", true).unwrap();
    assert_eq!(view.name, "Apple");
    assert_eq!(view.sections[0].1, [family, cap.clone(), taste.clone()]);

    // A link to something hidden goes too, and nothing shows a hidden record.
    let mut release = named(with(|apple| {
        apple.marks.insert(id(SECRET), Mark::Internal);
    }));
    release.records.get_mut(&id(TREE_FRUIT)).unwrap().mark = Some(Mark::NotListed);
    let view = release.view(&release.records[&id(APPLE)], "en", false);
    assert_eq!(view.unwrap().sections[0].1, [cap, taste]);
    let hidden = &release.records[&id(TREE_FRUIT)];
    assert_eq!(release.view(hidden, "en", false), None);
}

#[test]
fn the_game_packs_have_the_pages_it_shows() {
    let mut release = nest();
    release.types[1].fields[0].name = "display_name".into();
    release.types[1].fields[2].unshown = true;
    // A tree has a nest, which has no name, so its eggs are facts of the tree.
    let tree: TypeDef = serde_json::from_value(json!(
        { "id": id(7), "name": "Tree", "class": "entity", "label": "Tree", "plural": "Trees", "key": "tree", "field": [
            { "id": id(80), "name": "display_name", "label": "Name", "kind": "text", "translated": true, "needed_by": ["client"] },
            { "id": id(81), "name": "nest", "label": "Nest", "kind": "ref", "to": ["Nest"], "needed_by": ["server", "client"] } ]}
    ))
    .unwrap();
    release.types.push(tree);
    let name = json!({ "text": { "en": "Old tree", "pt-BR": "Árvore velha" } });
    let tree = record(
        600,
        7,
        "tree.old",
        None,
        &[(80, name), (81, json!(id(500)))],
    );
    release.records.insert(tree.id, tree);
    let eggs = &mut release.records.get_mut(&id(500)).unwrap().values;
    eggs.get_mut(&id(51)).unwrap()[2]["mark"] = json!("not_listed");
    release.types[2].fields[0].needed_by.push(Need::Client);
    release.types[3].fields[0].needed_by.push(Need::Client);
    release.types[3].reads = "{fruit}, fresh".into();
    assert_eq!(errors(&release), Vec::<String>::new());

    let packs = all_packs(&release);
    let pages = &packs.pack(PackKind::Client)["pages"];
    assert_eq!(pages, &packs.pack(PackKind::Server)["pages"]);
    assert_eq!(
        pages["en"][id(600).to_string()],
        json!({ "type": "Trees", "text": [], "facts": [["Eggs", [{ "id": id(APPLE) }, ", fresh"]]] })
    );
    let apple = &pages["en"][id(APPLE).to_string()];
    assert_eq!(apple["facts"][1], json!(["Taste", ["Very sweet"]]));
    assert_eq!(packs.pack(PackKind::Public).get("pages"), None);

    // What a part doesn't say in its own words follows with its label.
    let nest = &release.records[&id(500)];
    let text = release.shown(&release.types[2].fields[0], &nest.values[&id(51)]);
    assert!(text.starts_with("Apple, fresh; Weight 70\n"), "{text}");
    release.types[3].reads = "{colour}".into();
    assert_eq!(
        errors(&release),
        [r#"Egg: it reads "{colour}", which it doesn't have"#]
    );
}

#[test]
fn formulas_calculate_as_written() {
    let curves = [Curve {
        first: 1.0,
        values: vec![10.0, 25.0, 60.0],
    }];
    let run = |text: &str, places: u32, level: f64, force: f64| {
        Formula::parse(text, &["level", "force"], &["growth"])
            .unwrap()
            .run(&[level, force], &curves, places)
    };
    for (text, places, level, force, wanted) in [
        ("force * 100 / (100 + level)", 0, 50.0, 150.0, Some(100)),
        ("force * (1 + level)", 1, 0.15, 42.0, Some(483)),
        ("round(0 - force / 2)", 0, 0.0, 5.0, Some(-3)),
        ("-force + 3", 0, 0.0, 5.0, Some(-2)),
        ("--force", 0, 0.0, 5.0, Some(5)),
        ("10 - 4 - 3", 0, 0.0, 0.0, Some(3)),
        ("2 ^ 10 - 24", 0, 0.0, 0.0, Some(1000)),
        ("clamp(level, 1, 100)", 0, 250.0, 0.0, Some(100)),
        ("growth(level)", 0, 2.9, 0.0, Some(25)),
        ("growth(level)", 0, -4.0, 0.0, Some(10)),
        ("growth(level)", 0, 99.0, 0.0, Some(60)),
        (
            "min(level, force) + max(level, force)",
            0,
            2.0,
            3.0,
            Some(5),
        ),
        ("floor(force) * 10 + ceil(force)", 0, 0.0, 1.5, Some(12)),
        // The branch that isn't taken can't spoil the result.
        (
            "choose(level == 0, force, force / level)",
            2,
            0.0,
            7.0,
            Some(700),
        ),
        ("force / level", 0, 0.0, 7.0, None),
        ("force ^ 16", 0, 0.0, 1e30, None),
    ] {
        assert_eq!(run(text, places, level, force), wanted, "{text}");
    }
    for (text, reason) in [
        ("force +", "ends where a value should be"),
        ("force ^ 0.5", "use a curve"),
        ("log(force)", "isn't one of its curves"),
        ("power", "isn't an input"),
        ("min(1)", "\",\" should be"),
        ("1 2", "where it should end"),
        ("1.2.3", "isn't a number"),
        ("force $ 2", "where it should end"),
        ("level = 2", "where it should end"),
        (&"(".repeat(50), "inside each other"),
        (&"-".repeat(50), "inside each other"),
    ] {
        let error = Formula::parse(text, &["level", "force"], &["growth"]).unwrap_err();
        assert!(error.contains(reason), "{text}: {error}");
    }
}

/// A curve and a formula that uses it, worked out by hand: 30 * 25 / 100 = 7.5.
fn calculations() -> Release {
    let of = |n: u128, shape: &str| json!({ "id": id(n), "name": shape.to_lowercase(), "label": shape, "kind": "struct" });
    let list = |n: u128, name: &str, shape: &str, needed: Value| {
        let mut out = of(n, shape);
        out["name"] = json!(name);
        out["shape"] = json!(shape);
        out["repeat"] = json!("list");
        out["needed_by"] = needed;
        out
    };
    let both = json!(["server", "client"]);
    let number = |n: u128, name: &str| json!({ "id": id(n), "name": name, "label": name, "kind": "decimal", "places": 6, "required": true });
    let name = |n: u128| json!({ "id": id(n), "name": "name", "label": "Name", "kind": "text", "required": true });
    let types = json!([
        { "id": id(900), "name": "Curve", "class": "curve", "label": "Curve", "plural": "Curves", "key": "curve", "field": [
            { "id": id(901), "name": "first_level", "label": "First level", "kind": "integer", "default": 1, "needed_by": both },
            { "id": id(902), "name": "direction", "label": "Direction", "kind": "enum", "option": [
                { "id": id(903), "name": "rises", "label": "Rises" }, { "id": id(904), "name": "falls", "label": "Falls" },
            ]},
            { "id": id(905), "name": "values", "label": "Numbers", "kind": "decimal", "places": 2, "repeat": "list", "needed_by": both },
        ]},
        { "id": id(910), "name": "Formula", "class": "formula", "label": "Formula", "plural": "Formulas", "key": "formula", "field": [
            { "id": id(911), "name": "expression", "label": "Calculation", "kind": "formula", "required": true, "needed_by": both },
            { "id": id(912), "name": "places", "label": "Decimal places", "kind": "integer", "min": 0, "max": 6, "default": 0, "needed_by": both },
            list(913, "inputs", "FormulaInput", both.clone()),
            list(914, "curves", "FormulaCurve", both.clone()),
            list(915, "cases", "FormulaCase", json!(["server"])),
        ]},
        { "id": id(920), "name": "FormulaInput", "class": "struct", "label": "Input", "field": [name(921)] },
        { "id": id(930), "name": "FormulaCurve", "class": "struct", "label": "Curve", "field": [
            name(931),
            { "id": id(932), "name": "curve", "label": "Curve", "kind": "ref", "to": ["Curve"], "required": true },
        ]},
        { "id": id(940), "name": "FormulaCase", "class": "struct", "label": "Case", "field": [
            { "id": id(941), "name": "values", "label": "Inputs", "kind": "struct", "shape": "FormulaValue", "repeat": "list" },
            number(942, "expected"),
        ]},
        { "id": id(950), "name": "FormulaValue", "class": "struct", "label": "Value", "field": [
            { "id": id(951), "name": "input", "label": "Input", "kind": "item", "items_of": "inputs", "required": true },
            number(952, "value"),
        ]},
    ]);
    let item = |n: u128, value: Value| json!({ "id": id(n), "value": value });
    let part = |values: &[(u128, Value)]| -> Value {
        let named = values.iter().map(|(f, v)| (id(*f).to_string(), v.clone()));
        Value::Object(named.collect())
    };
    let values = [1000, 2500, 6000].into_iter().zip(990..);
    let curve = record(
        960,
        900,
        "curve.growth",
        None,
        &[
            (902, json!(id(903))),
            (905, values.map(|(v, n)| item(n, json!(v))).collect()),
        ],
    );
    let given = |n: u128, input: u128, value: i64| {
        item(n, part(&[(951, json!(id(input))), (952, json!(value))]))
    };
    let formula = record(
        970,
        910,
        "formula.hit",
        None,
        &[
            (911, json!("force * growth(level) / 100")),
            (912, json!(1)),
            (
                913,
                json!([
                    item(971, part(&[(921, json!("level"))])),
                    item(972, part(&[(921, json!("force"))]))
                ]),
            ),
            (
                914,
                json!([item(
                    973,
                    part(&[(931, json!("growth")), (932, json!(id(960)))])
                )]),
            ),
            (
                915,
                json!([item(
                    974,
                    part(&[
                        (
                            941,
                            json!([given(975, 972, 30_000_000), given(976, 971, 2_000_000)])
                        ),
                        (942, json!(7_500_000)),
                    ])
                )]),
            ),
        ],
    );
    Release {
        types: serde_json::from_value(types).unwrap(),
        records: [curve, formula].into_iter().map(|r| (r.id, r)).collect(),
        ..Release::default()
    }
}

#[test]
fn a_formula_is_checked_against_its_cases() {
    let good = calculations();
    assert_eq!(errors(&good), Vec::<String>::new());
    let ready = good.formula(&good.records[&id(970)]).unwrap().unwrap();
    assert_eq!(ready.result(&[3.0, 10.0]).as_deref(), Some("6"));
    let broken = |change: &dyn Fn(&mut Release)| {
        let mut release = calculations();
        change(&mut release);
        errors(&release).join("\n")
    };
    let set = |release: &mut Release, record: u128, field: u128, value: Value| {
        let record = release.records.get_mut(&id(record)).unwrap();
        record.values.insert(id(field), value);
    };
    let text = |text: &'static str| broken(&move |r| set(r, 970, 911, json!(text)));
    assert_eq!(
        text("force"),
        "formula.hit: case 1 should give 7.5, and gives 30"
    );
    assert_eq!(
        text("force / (level - 2)"),
        "formula.hit: case 1 should give 7.5, and gives nothing"
    );
    assert_eq!(
        text("force * luck"),
        "formula.hit: the formula uses \"luck\", which isn't an input"
    );
    // A changed curve shows in the formulas that use it.
    let changed = broken(&|r| {
        r.records
            .get_mut(&id(960))
            .unwrap()
            .values
            .get_mut(&id(905))
            .unwrap()[1]["value"] = json!(900)
    });
    assert!(
        changed
            .contains("curve.growth: its numbers must rise with every level, and level 2 doesn't")
    );
    assert!(changed.contains("case 1 should give 7.5, and gives 2.7"));
    let hidden = broken(&|r| r.records.get_mut(&id(960)).unwrap().mark = Some(Mark::Internal));
    assert!(hidden.contains("which is internal"), "{hidden}");
}

#[test]
fn the_game_gets_the_steps_of_a_formula() {
    let release = calculations();
    let packs = all_packs(&release);
    let expression =
        |kind| packs.pack(kind)["types"]["Formula"][id(970).to_string()]["expression"].clone();
    let steps = json!([
        "input 1",
        "input 0",
        "curve 0",
        "multiply",
        "number 4059000000000000",
        "divide"
    ]);
    assert_eq!(expression(PackKind::Client), steps);
    assert_eq!(expression(PackKind::Server), steps);
    assert_eq!(
        expression(PackKind::Public),
        json!("force * growth(level) / 100")
    );
    assert!(
        cpp::generate(&release).unwrap()["GTFormulaContent.h"]
            .contains("FGTContentFormula Expression;")
    );

    // Both can be internal together, and then only the server has them.
    let mut internal = calculations();
    internal
        .records
        .values_mut()
        .for_each(|r| r.mark = Some(Mark::Internal));
    assert_eq!(errors(&internal), Vec::<String>::new());
    let packs = all_packs(&internal);
    assert_eq!(packs.pack(PackKind::Client)["types"]["Formula"], json!({}));
    assert_ne!(packs.pack(PackKind::Server)["types"]["Formula"], json!({}));

    // A new calculation is data, and new inputs of one that code runs need new code.
    let mut code = calculations();
    code.records.get_mut(&id(970)).unwrap().used_by_code = true;
    let mut next = code.clone();
    let record = next.records.get_mut(&id(970)).unwrap();
    record
        .values
        .insert(id(911), json!("growth(level) * force / 100"));
    let class = |next: &Release| classify(&code, next, false).unwrap().unwrap().class;
    assert_eq!(class(&next), ReleaseClass::Data);
    let record = next.records.get_mut(&id(970)).unwrap();
    record.values.get_mut(&id(913)).unwrap()[1]["value"][id(921).to_string()] = json!("strength");
    assert_eq!(class(&next), ReleaseClass::Game);
}
