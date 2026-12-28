// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `agent::background`.

use super::*;
use proto::agent::Risk;

fn spec(presentation: Presentation) -> ActionSpec {
    ActionSpec {
        previews: false,
        name: "show_picture".into(),
        description: "Shows a picture".into(),
        params: alloc::vec![],
        risk: Risk::Routine,
        presentation,
    }
}

#[test]
fn an_action_runs_in_front_when_it_is_for_the_user_to_see() {
    use Presentation::{Background as B, Foreground as F};
    assert_eq!(presentation(Some(&spec(F)), false), F);
    assert_eq!(presentation(Some(&spec(B)), false), B);
    // The user wants to see it, whatever the action.
    assert_eq!(presentation(Some(&spec(B)), true), F);
    // Not described yet: in the background, until it is.
    assert_eq!(presentation(None, false), B);
    assert_eq!(presentation(None, true), F);
}

const S: u64 = 1_000_000_000;

#[test]
fn nothing_is_tidied_while_a_conversation_goes_on() {
    let mut b = Background::default();
    b.started(7, "terminal", 10 * S);
    let talking = Conversation { active: true, ended: 0 };
    assert_eq!(b.deadline(talking), None);
    assert!(b.steps(10 * S + 10 * KEEP_NS, talking).is_empty());
    // Once it ends, the application stays for a while after the end.
    let over = Conversation { active: false, ended: 100 * S };
    assert_eq!(b.deadline(over), Some(100 * S + KEEP_NS));
    assert!(b.steps(100 * S + KEEP_NS - 1, over).is_empty());
    assert_eq!(b.steps(100 * S + KEEP_NS, over), [Step::Close(7)]);
}

#[test]
fn using_an_application_keeps_it() {
    let mut b = Background::default();
    let over = Conversation { active: false, ended: 5 * S };
    b.started(7, "editor", 0);
    b.used(7, 60 * S);
    // Used after the conversation ended (a notice's conversation).
    assert_eq!(b.deadline(over), Some(60 * S + KEEP_NS));
    // An application not of the agent's is none of its business.
    b.used(8, 70 * S);
    assert!(!b.holds(8));
}

#[test]
fn what_would_not_close_goes_to_the_user() {
    let mut b = Background::default();
    let over = Conversation { active: false, ended: 0 };
    b.started(7, "editor", 0);
    b.started(9, "terminal", 0);
    assert_eq!(b.steps(KEEP_NS, over), [Step::Close(7), Step::Close(9)]);
    // Asked once: nothing until it has had its time.
    assert!(b.steps(KEEP_NS + 1, over).is_empty());
    assert_eq!(b.deadline(over), Some(KEEP_NS + CLOSE_NS));
    // The terminal closed meanwhile; the editor did not.
    b.forget(9);
    assert_eq!(b.steps(KEEP_NS + CLOSE_NS, over), [Step::HandOver(7)]);
    assert!(!b.holds(7) && b.deadline(over).is_none());
}

#[test]
fn tests_keep_them_for_less() {
    let mut b = Background::keeping(5 * S);
    b.started(7, "editor", 0);
    let over = Conversation { active: false, ended: 10 * S };
    assert_eq!(b.deadline(over), Some(15 * S));
    assert_eq!(b.steps(15 * S, over), [Step::Close(7)]);
}

#[test]
fn coming_to_the_front_ends_it() {
    let mut b = Background::default();
    b.started(7, "editor", 0);
    // Found again as the agent starts again: as it was.
    b.started(7, "other", 50);
    assert_eq!(b.instances().map(|(k, i)| (k, i.app.as_str(), i.used)).collect::<Vec<_>>(), [(7, "editor", 0)]);
    b.forget(7);
    assert!(b.steps(u64::MAX, Conversation::default()).is_empty());
}
