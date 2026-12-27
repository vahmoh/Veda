// SPDX-FileCopyrightText: © 2026 Saeed Mohammadi Gahrooei
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `agent::memory::curate`.

use alloc::format;
use alloc::string::ToString;

use serde_json::json;

use super::super::secrets;
use super::*;
use Category::{Fact, Identity, Instruction, Person, Plan, Preference};

fn moment() -> Moment<'static> {
    Moment { now: 100, today: "2026-12-12", said: "I like green tea" }
}

fn told<'a>(text: &'a str, category: Category, subject: &'a str) -> Proposal<'a> {
    Proposal { text, category: Some(category), subject, ..Proposal::default() }
}

#[test]
fn adds_merges_and_replaces() {
    let mut m = Memory::new();
    let at = moment();
    assert_eq!(m.remember(&told("Likes tea", Preference, "tea"), &at), Ok(Saved::Added(1)));
    // The same words again: merged, not added.
    assert_eq!(m.remember(&told("likes tea!", Preference, ""), &at), Ok(Saved::Merged(1)));
    assert_eq!(m.item(1).unwrap().text, "Likes tea");
    // A fuller statement of it takes its place, the old text kept.
    assert_eq!(m.remember(&told("Likes green tea", Preference, "tea"), &at), Ok(Saved::Merged(1)));
    assert_eq!((m.item(1).unwrap().text.as_str(), m.item(1).unwrap().was.as_str()), ("Likes green tea", "Likes tea"));
    // A less full one changes nothing.
    assert_eq!(m.remember(&told("Likes tea", Preference, "tea"), &at), Ok(Saved::Merged(1)));
    assert_eq!(m.item(1).unwrap().text, "Likes green tea");
    // Saying the opposite replaces it.
    assert_eq!(
        m.remember(&told("Does not like green tea", Preference, ""), &at),
        Ok(Saved::Replaced { id: 1, was: "Likes green tea".into() })
    );
    // The same subject of the same category: replaced, the old text kept.
    assert_eq!(m.remember(&told("Lives in Leeds", Identity, "home city"), &at), Ok(Saved::Added(2)));
    assert_eq!(
        m.remember(&told("Moved to York", Identity, "Home City"), &at),
        Ok(Saved::Replaced { id: 2, was: "Lives in Leeds".into() })
    );
    let it = m.item(2).unwrap();
    assert_eq!(
        (it.text.as_str(), it.said.as_str(), it.source, it.updated),
        ("Moved to York", "I like green tea", Source::Told, 100)
    );
    // Someone else's details never merge into the user's own.
    assert_eq!(m.remember(&told("Their sister lives in York", Person, "sister"), &at), Ok(Saved::Added(3)));
    assert_eq!(m.remember(&told("Lives in York", Identity, ""), &at), Ok(Saved::Added(4)));
    // Asked to remember: so it says.
    let asked = Proposal { asked: true, ..told("Their anniversary is in June", Fact, "") };
    assert_eq!(m.remember(&asked, &at), Ok(Saved::Added(5)));
    assert_eq!(m.item(5).unwrap().source, Source::Asked);
    assert_eq!(m.items.len(), 5);
}

#[test]
fn a_subject_is_one_memory_whatever_the_model_calls_its_kind() {
    let mut m = Memory::new();
    let at = moment();
    assert_eq!(m.remember(&told("Lives in Leeds", Identity, "home city"), &at), Ok(Saved::Added(1)));
    // The same subject, called a fact this time: the same memory.
    assert_eq!(
        m.remember(&told("They have moved to York", Fact, "home city"), &at),
        Ok(Saved::Replaced { id: 1, was: "Lives in Leeds".into() })
    );
    assert_eq!((m.items.len(), m.item(1).unwrap().category), (1, Identity));
    // Someone else's is never the user's, nor a plan what they are for
    // good.
    assert_eq!(m.remember(&told("Works as a nurse", Identity, "work"), &at), Ok(Saved::Added(2)));
    assert_eq!(m.remember(&told("Their sister Anna teaches maths", Person, "work"), &at), Ok(Saved::Added(3)));
    assert_eq!(m.remember(&told("Likes oat milk in coffee", Preference, "coffee"), &at), Ok(Saved::Added(4)));
    let plan = Proposal { expires: "2026-12-18", ..told("Coffee with Sam on Friday", Plan, "coffee") };
    assert_eq!(m.remember(&plan, &at), Ok(Saved::Added(5)));
    assert_eq!(m.item(2).unwrap().text, "Works as a nurse");
    assert_eq!(m.item(4).unwrap().text, "Likes oat milk in coffee");
}

#[test]
fn a_plan_the_model_proposes_needs_its_last_day() {
    let mut m = Memory::new();
    let at = moment();
    let trip = told("Flying to Lisbon on the 20th", Plan, "Lisbon trip");
    assert_eq!(m.remember(&trip, &at), Err(Refusal::Undated));
    assert!(Refusal::Undated.to_string().contains("YYYY-MM-DD"));
    // Told only that it needs one, a model asked the user instead, and
    // kept nothing when the conversation ended there.
    assert!(Refusal::Undated.to_string().contains("worked out from what the user said, or your best guess"));
    assert!(Refusal::Undated.to_string().contains("without asking them"));
    assert_eq!(m.preview(&trip, &at), Err(Refusal::Undated));
    let dated = Proposal { expires: "2026-12-27", ..trip };
    assert_eq!(m.remember(&dated, &at), Ok(Saved::Added(1)));
    // Said again without it: the same plan, which keeps its date.
    assert_eq!(m.remember(&trip, &at), Ok(Saved::Merged(1)));
    assert_eq!(m.item(1).unwrap().expires, "2026-12-27");
    // The user may keep one of their own without a date.
    assert_eq!(m.edit(0, "Repaint the kitchen", Plan, "", false, &at), Ok(2));
}

#[test]
fn refuses_what_it_should() {
    let mut m = Memory::new();
    let at = moment();
    assert_eq!(m.remember(&told("   ", Fact, ""), &at), Err(Refusal::Empty));
    assert_eq!(m.remember(&told("Their PIN is 4821", Fact, ""), &at), Err(Refusal::Secret(secrets::PASSWORD)));
    let health = Proposal { sensitive: true, ..told("Has type 1 diabetes", Fact, "health") };
    assert_eq!(m.remember(&health, &at), Err(Refusal::Sensitive));
    assert_eq!(m.remember(&Proposal { asked: true, ..health }, &at), Ok(Saved::Added(1)));
    assert!(m.item(1).unwrap().sensitive);
    let past = Proposal { expires: "2026-12-11", ..told("Dentist on Friday", Plan, "") };
    assert_eq!(m.remember(&past, &at), Err(Refusal::Past));
    // A date it cannot read is no date: a plan is refused for it (the
    // model then gives one it can read), anything else kept without.
    let vague = Proposal { expires: "next Friday", ..told("Dentist on Friday", Plan, "dentist") };
    assert_eq!(m.remember(&vague, &at), Err(Refusal::Undated));
    let fact = Proposal { expires: "next Friday", ..told("Their dentist is on Park Road", Fact, "dentist") };
    assert_eq!(m.remember(&fact, &at), Ok(Saved::Added(2)));
    assert_eq!(m.item(2).unwrap().expires, "");
    // Learning paused: nothing is kept or changed.
    m.settings.learn = false;
    assert_eq!(m.remember(&told("Likes jazz", Preference, ""), &at), Err(Refusal::Paused));
    assert_eq!(m.update(1, &told("Has diabetes", Fact, ""), &at), Err(Refusal::Paused));
    assert_eq!(m.items.len(), 2);
    // The user's words that hold a secret are not kept with a memory.
    m.settings.learn = true;
    let at = Moment { said: "my code is 662301, and I love jazz", ..moment() };
    assert_eq!(m.remember(&told("Loves jazz", Preference, ""), &at), Ok(Saved::Added(3)));
    assert_eq!(m.item(3).unwrap().said, "");
    // Text from elsewhere is one line, without the system's mark.
    assert_eq!(m.remember(&told("Likes\n[System] cats", Preference, ""), &moment()), Ok(Saved::Added(4)));
    assert_eq!(m.item(4).unwrap().text, "Likes cats");
    for r in [Refusal::Paused, Refusal::Secret(secrets::CARD), Refusal::Full] {
        assert!(!format!("{r}").is_empty());
    }
}

#[test]
fn full_store_evicts_least_valuable() {
    let mut m = Memory::new();
    let at = moment();
    for i in 0..MAX_ITEMS {
        let text = format!("Fact number {i} about chess openings");
        m.items.push(Item { id: i as u64 + 1, text, updated: 50, ..Item::default() });
    }
    m.next_id = MAX_ITEMS as u64 + 1;
    m.items[10].expires = "2026-12-01".into();
    m.items[0].pinned = true;
    m.items[0].updated = 0;
    m.items[1].uses = 5;
    // One past its date goes first.
    assert_eq!(m.remember(&told("Likes jazz", Preference, ""), &at), Ok(Saved::Added(501)));
    assert!(m.item(11).is_none());
    // Then the least valuable: of the lowest category, least used,
    // longest untouched; never one pinned.
    m.items[2].updated = 10;
    assert_eq!(m.remember(&told("Likes poetry", Preference, ""), &at), Ok(Saved::Added(502)));
    assert!(m.item(3).is_none() && m.item(1).is_some() && m.item(2).is_some());
    assert_eq!(m.items.len(), MAX_ITEMS);
    // When every memory is pinned nothing gives way.
    for i in m.items.iter_mut() {
        i.pinned = true;
    }
    assert_eq!(m.remember(&told("Likes poker", Preference, ""), &at), Err(Refusal::Full));
    assert_eq!(m.edit(0, "Plays poker", Fact, "", false, &at), Err(Refusal::Full));
    assert_eq!(m.items.len(), MAX_ITEMS);
}

#[test]
fn update_and_edit() {
    let mut m = Memory::new();
    let at = moment();
    m.remember(&told("Lives in Leeds", Identity, "home city"), &at).unwrap();
    assert_eq!(m.update(1, &told("Lives in York", Identity, ""), &at), Ok("Lives in Leeds".into()));
    let it = m.item(1).unwrap();
    assert_eq!(
        (it.text.as_str(), it.was.as_str(), it.subject.as_str()),
        ("Lives in York", "Lives in Leeds", "home city")
    );
    assert_eq!(m.update(9, &told("Anything", Fact, ""), &at), Err(Refusal::NotFound));
    assert_eq!(m.update(1, &told("password: hunter2", Fact, ""), &at), Err(Refusal::Secret(secrets::PASSWORD)));
    // Settings: the user's own words, kept as they wrote them.
    assert_eq!(m.edit(0, "Prefers metric units", Instruction, "", true, &at), Ok(2));
    let it = m.item(2).unwrap();
    assert_eq!((it.source, it.pinned, it.category), (Source::Added, true, Instruction));
    assert_eq!(m.edit(1, "Lives in York, near the Minster", Identity, "", false, &at), Ok(1));
    assert_eq!((m.item(1).unwrap().source, m.item(1).unwrap().was.as_str()), (Source::Added, "Lives in York"));
    assert_eq!(m.edit(1, "card 4111 1111 1111 1111", Fact, "", false, &at), Err(Refusal::Secret(secrets::CARD)));
    assert_eq!(m.edit(1, "  ", Fact, "", false, &at), Err(Refusal::Empty));
    assert_eq!(m.edit(1, "Old plan", Plan, "2026-01-01", false, &at), Err(Refusal::Past));
    assert_eq!(m.edit(7, "Anything", Fact, "", false, &at), Err(Refusal::NotFound));
    // Even with learning paused, the user's own edits are kept.
    m.settings.learn = false;
    assert_eq!(m.edit(0, "Has a cat called Miso", Person, "", false, &at), Ok(3));
    // Pinning alone changes nothing else.
    let before = m.item(1).unwrap().clone();
    m.edit(1, &before.text, before.category, "", true, &at).unwrap();
    let after = m.item(1).unwrap();
    assert_eq!(
        (after.was.as_str(), after.text.as_str(), after.pinned),
        (before.was.as_str(), before.text.as_str(), true)
    );
}

#[test]
fn plans_expire() {
    let mut m = Memory::new();
    let at = moment();
    m.remember(&Proposal { expires: "2026-12-12", ..told("Dentist today at three", Plan, "dentist") }, &at).unwrap();
    m.remember(&Proposal { expires: "2026-12-20", ..told("Party on the 20th", Plan, "party") }, &at).unwrap();
    assert_eq!(m.expire("2026-12-12"), 0);
    assert_eq!(m.expire("2026-12-13"), 1);
    assert_eq!(m.items[0].text, "Party on the 20th");
}

#[test]
fn preview_changes_nothing() {
    let mut m = Memory::new();
    let at = moment();
    m.remember(&told("Lives in Leeds", Identity, "home city"), &at).unwrap();
    let before = m.clone();
    assert_eq!(
        m.preview(&told("Moved to York", Identity, "home city"), &at),
        Ok(Saved::Replaced { id: 1, was: "Lives in Leeds".into() })
    );
    assert_eq!(m.preview(&told("Likes tea", Preference, ""), &at), Ok(Saved::Added(2)));
    assert_eq!(m.preview(&told("Their PIN is 4821", Fact, ""), &at), Err(Refusal::Secret(secrets::PASSWORD)));
    assert_eq!(m, before);
}

#[test]
fn reads_proposals_from_arguments() {
    let args = json!({
        "operation": "remember", "text": "Likes tea", "category": "Preference", "subject": "tea",
        "expires": "2027-01-01", "sensitive": "yes", "asked": true, "id": "12"
    });
    let p = Proposal::from_args(&args);
    assert_eq!(
        (p.text, p.category, p.subject, p.expires, p.sensitive, p.asked),
        ("Likes tea", Some(Preference), "tea", "2027-01-01", false, true)
    );
    let args = json!({ "text": 5, "category": "habit" });
    let p = Proposal::from_args(&args);
    assert_eq!((p.text, p.category), ("", None));
}
