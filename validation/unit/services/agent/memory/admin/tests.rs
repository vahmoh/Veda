// SPDX-FileCopyrightText: © 2026 Saeed Mohammadi Gahrooei
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `agent::memory::admin`.

use alloc::format;
use alloc::string::String;

use super::super::{MAX_ITEMS, Proposal, Role, Source};
use super::*;

fn at() -> Moment<'static> {
    Moment { now: 100, today: "2026-12-12", said: "" }
}

#[test]
fn settings_sees_everything_the_latest_first() {
    let mut m = Memory::new();
    let jazz = Proposal { text: "Likes jazz", category: Some(Category::Preference), ..Proposal::default() };
    m.remember(&jazz, &Moment { said: "I love jazz", ..at() }).unwrap();
    let ana = Proposal { text: "Sister is called Ana", category: Some(Category::Person), ..Proposal::default() };
    m.remember(&ana, &at()).unwrap();
    m.note_app_use("editor", 100, 9);
    m.note_app_use("editor", 200, 10);
    m.note_app_use("files", 300, 9);
    m.add_turn(Role::User, "hello", 100);
    m.settings.recall = false;
    let o = overview(&m, 0);
    assert_eq!(o.items.iter().map(|i| i.id).collect::<Vec<_>>(), [2, 1]);
    assert_eq!(o.total, 2);
    assert_eq!(overview(&m, 2).items.iter().map(|i| i.id).collect::<Vec<_>>(), [1]);
    let jazz = &o.items[1];
    assert_eq!(
        (jazz.text.as_str(), jazz.category.as_str(), jazz.source.as_str(), jazz.said.as_str()),
        ("Likes jazz", "preference", "told", "I love jazz")
    );
    assert_eq!((o.learn, o.recall, o.habits, o.turns), (true, false, true, 1));
    let apps: Vec<(&str, u32)> = o.apps.iter().map(|a| (a.app.as_str(), a.count)).collect();
    assert_eq!(apps, [("editor", 2), ("files", 1)]);
    assert_eq!((o.apps[0].hours.len(), o.apps[0].hours[9], o.apps[0].hours[10]), (24, 1, 1));
}

#[test]
fn a_full_memory_comes_in_pages_that_fit_a_message() {
    let mut m = Memory::new();
    let long = |c: char, n: usize| core::iter::repeat_n(c, n).collect::<String>();
    m.items = (1..=MAX_ITEMS as u64)
        .map(|id| Item {
            id,
            text: format!("{id} {}", long('t', super::super::MAX_TEXT - 4)),
            said: long('s', super::super::MAX_SAID),
            was: long('w', super::super::MAX_TEXT),
            subject: long('j', super::super::MAX_SUBJECT),
            ..Item::default()
        })
        .collect();
    for i in 0..40 {
        m.note_app_use(&format!("application-{i:02}-{}", long('a', 40)), 100, 9);
    }
    let mut seen = Vec::new();
    let mut before = 0;
    loop {
        let page = overview(&m, before);
        assert_eq!(page.total, MAX_ITEMS as u32);
        assert!(page.apps.len() <= MAX_HABITS_SHOWN);
        let mut e = ipc::Encoder::new();
        ipc::Encode::encode(Ok::<_, AgentError>(page.clone()), &mut e);
        assert!(e.bytes.len() <= abi::CHANNEL_MAX_BYTES, "{} bytes", e.bytes.len());
        let Some(last) = page.items.last() else { break };
        before = last.id;
        seen.extend(page.items.iter().map(|i| i.id));
    }
    // Each memory once, the latest first.
    assert_eq!(seen, (1..=MAX_ITEMS as u64).rev().collect::<Vec<_>>());
}

#[test]
fn the_users_edits_are_refused_as_the_protocol_says() {
    let mut m = Memory::new();
    let mut e = MemoryEdit {
        id: 0,
        text: "Prefers tea".into(),
        category: "preference".into(),
        expires: String::new(),
        pinned: true,
    };
    assert_eq!(edit(&mut m, &e, &at()), Ok(1));
    assert!(m.item(1).unwrap().pinned);
    // Learning paused does not stop the user's own edits.
    m.settings.learn = false;
    e.id = 1;
    e.text = "Prefers green tea".into();
    assert_eq!(edit(&mut m, &e, &at()), Ok(1));
    let tea = m.item(1).unwrap();
    assert_eq!((tea.text.as_str(), tea.was.as_str(), tea.source), ("Prefers green tea", "Prefers tea", Source::Added));
    e.text = "My PIN is 4821".into();
    assert_eq!(edit(&mut m, &e, &at()), Err(AgentError::Secret));
    e.text = "  ".into();
    assert_eq!(edit(&mut m, &e, &at()), Err(AgentError::BadConfig));
    e.text = "Prefers tea".into();
    e.category = "hobby".into();
    assert_eq!(edit(&mut m, &e, &at()), Err(AgentError::BadConfig));
    e.category = "plan".into();
    e.expires = "2026-01-01".into();
    assert_eq!(edit(&mut m, &e, &at()), Err(AgentError::BadConfig));
    e.expires = String::new();
    e.id = 9;
    assert_eq!(edit(&mut m, &e, &at()), Err(AgentError::NotFound));
    // Every memory pinned: nothing gives way to a new one.
    m.items = (1..=MAX_ITEMS as u64)
        .map(|id| Item { id, text: format!("Fact {id}"), pinned: true, ..Item::default() })
        .collect();
    e.id = 0;
    assert_eq!(edit(&mut m, &e, &at()), Err(AgentError::Full));
}
