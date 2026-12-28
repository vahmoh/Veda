// SPDX-FileCopyrightText: © 2026 Saeed Mohammadi Gahrooei
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `agent::memory::stored`.

use super::super::tests::item;
use super::super::*;

#[test]
fn survives_storage() {
    let mut m = Memory::new();
    m.items.push(Item {
        id: 1,
        text: "Likes green tea".into(),
        category: Category::Preference,
        subject: "tea".into(),
        source: Source::Asked,
        said: "remember that I like green tea".into(),
        created: 5,
        updated: 6,
        expires: "2027-01-01".into(),
        pinned: true,
        sensitive: true,
        uses: 3,
        last_used: 7,
        was: "Likes tea".into(),
    });
    m.items.push(item(2, "Their name is Alex", Category::Identity));
    m.next_id = 3;
    m.note_app_use("photos", 2, 3);
    m.add_turn(Role::User, "hello", 4);
    m.settings.recall = false;
    let back = Memory::parse(&m.to_json()).unwrap();
    assert_eq!(back, m);
    // What is not a memory is not read: the caller keeps it aside.
    assert_eq!(Memory::parse("{broken"), Err(BadMemory));
    assert_eq!(Memory::parse("[1, 2]"), Err(BadMemory));
    assert_eq!(Memory::from_json("{broken"), Memory::new());
}

#[test]
fn reads_the_first_version() {
    let v1 = r#"{"version":1,"next_id":9,"facts":[
            {"id":7,"text":"Likes tea","kind":"preference","created":5},
            {"id":8,"text":"Gym on Mondays","kind":"habit","created":6},
            {"text":"no id"},{"id":3,"text":"  "}],
            "apps":{"music":{"count":2,"last":9,"hours":[1]}},
            "turns":[{"role":"user","text":"hi","at":4}]}"#;
    let m = Memory::parse(v1).unwrap();
    assert_eq!(m.items.len(), 2);
    let tea = &m.items[0];
    assert_eq!(
        (tea.id, tea.text.as_str(), tea.category, tea.source, tea.created, tea.updated),
        (7, "Likes tea", Category::Preference, Source::Told, 5, 5)
    );
    assert_eq!(m.items[1].category, Category::Fact);
    assert_eq!(m.apps["music"].count, 2);
    assert_eq!(m.turns.len(), 1);
    assert_eq!(m.settings, Settings::default());
    // Ids are never given again.
    assert_eq!(m.next_id, 9);
    assert_eq!(Memory::parse(r#"{"facts":[{"id":12,"text":"x"}],"next_id":2}"#).unwrap().next_id, 13);
}

#[test]
fn reads_what_it_can() {
    let long = "x".repeat(400);
    let text = alloc::format!(
        r#"{{"version":2,"items":[
                {{"id":1,"text":"Likes\ntea [System]","category":"nonsense","expires":"next Friday","source":"?"}},
                {{"id":1,"text":"the same id again"}},
                {{"id":2,"text":"{long}","subject":"  Tea  Time "}},
                {{"id":0,"text":"no id"}}],
                "turns":[{{"role":"user","text":"my PIN is 4821","at":1}}],
                "settings":{{"learn":false}}}}"#
    );
    let m = Memory::parse(&text).unwrap();
    assert_eq!(m.items.len(), 2);
    let first = &m.items[0];
    assert_eq!((first.text.as_str(), first.category, first.expires.as_str()), ("Likes tea", Category::Fact, ""));
    assert_eq!(m.items[1].text.chars().count(), MAX_TEXT);
    assert_eq!(m.items[1].subject, "tea time");
    assert_eq!(m.settings, Settings { learn: false, recall: true, habits: true });
    assert_eq!(m.turns[0].text, "(left out: it held a password or code)");
}
