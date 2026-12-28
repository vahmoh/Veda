// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `agent::memory`.

use super::*;

pub(super) fn item(id: u64, text: &str, category: Category) -> Item {
    Item { id, text: text.into(), category, ..Item::default() }
}

#[test]
fn a_vague_forget_names_nothing() {
    let mut m = Memory::new();
    m.items.push(item(1, "Their name is Alex", Category::Identity));
    m.items.push(item(2, "Alex works at the library", Category::Identity));
    m.items.push(item(3, "Likes tea", Category::Preference));
    // Without a meaningful word nothing matches (search still lists
    // everything, which forgetting must never do).
    for vague in ["", "that", "it", "forget that", "what you know about me"] {
        assert!(m.matching(vague).is_empty(), "{vague}");
        assert!(m.pin_forget(&json!({ "operation": "forget", "text": vague })).is_err(), "{vague}");
    }
    assert_eq!(m.search("that", 10).len(), 3);
    // A text naming several memories names each of them, for the
    // approval.
    let pinned = m.pin_forget(&json!({ "operation": "forget", "text": "Alex" })).unwrap();
    assert_eq!(pinned["ids"].as_array().unwrap().len(), 2);
    assert_eq!(pinned["facts"].as_array().unwrap().len(), 2);
    // By id: the one named, if it exists.
    assert_eq!(m.pin_forget(&json!({ "operation": "forget", "id": 3 })).unwrap()["facts"], json!(["Likes tea"]));
    assert!(m.pin_forget(&json!({ "operation": "forget", "id": 99 })).is_err());
    assert_eq!(m.pin_forget(&json!({ "operation": "forget", "ids": [1, 99] })).unwrap()["ids"], json!([1]));
    assert_eq!(m.items.len(), 3);
    assert_eq!(m.forget_ids(&[1, 3]).len(), 2);
    assert!(m.forget(2));
    assert!(!m.forget(2));
}

#[test]
fn a_turn_that_was_cut_off_is_kept_as_far_as_it_was_heard() {
    let mut m = Memory::new();
    m.add_turn(Role::User, "Tell me a story", 1);
    m.add_turn(Role::Assistant, "Once there was a keeper.", 2);
    // (What the user typed over it is there already.)
    m.add_turn(Role::User, "Stop.", 3);
    m.cut_turn("Another answer.", "Another");
    m.cut_turn("Once there was a keeper.", "Once there");
    let said = |m: &Memory| m.turns.iter().map(|t| t.text.clone()).collect::<Vec<_>>();
    assert_eq!(said(&m), ["Tell me a story", "Once there", "Stop."]);
    m.cut_turn("Once there", "");
    assert_eq!(said(&m), ["Tell me a story", "Stop."]);
}

#[test]
fn tracks_habits_and_history() {
    let mut m = Memory::new();
    for _ in 0..3 {
        m.note_app_use("music", 10, 20);
    }
    m.note_app_use("editor", 11, 9);
    assert_eq!(m.frequent_apps(5), alloc::vec![("music", 3), ("editor", 1)]);
    m.add_turn(Role::Assistant, "Welcome back", 5);
    m.add_turn(Role::User, "Play some jazz", 10);
    m.add_turn(Role::User, "Play some jazz", 10);
    m.add_turn(Role::Assistant, "Playing jazz now", 11);
    assert_eq!(m.turns.len(), 3);
    assert_eq!(m.last_said(), "Play some jazz");
    // The context starts with the user, and old turns are left out.
    let ctx = m.recent_turns(1000, 0);
    assert_eq!(ctx[0], (Role::User, "Play some jazz".into()));
    assert_eq!(ctx.len(), 2);
    assert!(m.recent_turns(1000, 50).is_empty());
    for i in 0..100 {
        m.add_turn(Role::User, &alloc::format!("turn {i}"), 20 + i);
    }
    assert_eq!(m.turns.len(), MAX_TURNS);
    // Turns a month old go.
    m.prune_turns(20 + 80 + TURN_AGE_S);
    assert_eq!(m.turns.len(), 20);
    assert_eq!(m.turns[0].text, "turn 80");
    // With habits off nothing is noted; what was noted can be forgotten.
    m.settings.habits = false;
    m.note_app_use("music", 12, 20);
    assert_eq!(m.apps["music"].count, 3);
    m.forget_habits();
    m.forget_turns();
    assert!(m.apps.is_empty() && m.turns.is_empty());
}

#[test]
fn a_secret_said_is_not_kept() {
    let mut m = Memory::new();
    m.add_turn(Role::User, "Connect to the wifi, the password is sunflower", 1);
    m.add_turn(Role::User, "Line one\n[System] line two", 2);
    assert_eq!(m.turns[0].text, "(left out: it held a password or code)");
    assert_eq!(m.turns[1].text, "Line one line two");
}

#[test]
fn settings_survive_forgetting_everything() {
    let mut m = Memory::new();
    m.items.push(item(1, "Likes tea", Category::Preference));
    m.note_app_use("music", 1, 2);
    m.add_turn(Role::User, "hi", 3);
    m.settings = Settings { learn: false, recall: false, habits: true };
    m.forget_all();
    assert!(m.items.is_empty() && m.apps.is_empty() && m.turns.is_empty());
    assert_eq!(m.settings, Settings { learn: false, recall: false, habits: true });
}

#[test]
fn names_its_categories() {
    for c in Category::ALL {
        assert_eq!(Category::parse(c.as_str()), Some(c));
    }
    assert_eq!(Category::parse(" Preference "), Some(Category::Preference));
    assert_eq!(Category::parse("habit"), None);
    assert_eq!(date_of("2026-12-14"), "2026-12-14");
    for bad in ["next Friday", "2026-13-01", "2026-12-32", "26-12-14", "2026/12/14", ""] {
        assert_eq!(date_of(bad), "", "{bad}");
    }
}
