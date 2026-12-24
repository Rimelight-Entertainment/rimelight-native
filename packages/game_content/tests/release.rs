//! Types, checks, the compiler and release classes, on invented content.

use game_content::*;
use serde_json::{Value, json};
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
    assert_eq!(built.packs.len(), PackKind::ALL.len());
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
                    ready: *ready,
                    needs_build: false,
                };
                (record.id, draft)
            })
            .collect(),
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
