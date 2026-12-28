// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `agent::presence`.

use super::*;

/// A second (ns).
const S: u64 = 1_000_000_000;

#[test]
fn the_users_turns_count_in_a_conversation_they_asked_for() {
    let mut p = Presence::new(true);
    // Nothing yet.
    assert!(!p.tell(S, false));
    // They start to speak: the window system hears of it at once ...
    p.started();
    assert!(p.tell(2 * S, false));
    assert!(!p.tell(3 * S, false));
    // ... and of their words when they stop, once it may be told again.
    p.said();
    assert!(!p.tell(4 * S, false));
    assert!(p.tell(7 * S, false));
    // Then nothing until they speak again.
    assert!(!p.tell(60 * S, false));
    p.started();
    assert!(p.tell(61 * S, false));
}

#[test]
fn the_agents_voice_counts_while_it_plays() {
    let mut p = Presence::new(true);
    assert!(p.tell(S, true));
    assert!(!p.tell(2 * S, true));
    assert!(p.tell(6 * S, true));
    assert!(p.tell(11 * S, true));
    // Over: nothing more.
    assert!(!p.tell(20 * S, false));
}

#[test]
fn words_nobody_was_heard_to_begin_are_not_the_users() {
    let mut p = Presence::new(true);
    // What was said with the agent's name comes as words, with
    // nothing heard before them in the conversation.
    p.said();
    assert!(!p.tell(10 * S, false));
    // Words heard count once.
    p.started();
    p.said();
    assert!(p.tell(11 * S, false));
    p.said();
    assert!(!p.tell(30 * S, false));
}

#[test]
fn nothing_counts_in_a_conversation_a_notice_started() {
    let mut p = Presence::new(false);
    // A reminder, told at an unattended computer with a television on.
    p.started();
    p.said();
    assert!(!p.tell(S, true));
    assert!(!p.tell(30 * S, false));
    // The user clicks the agent: from then on, it is theirs.
    p.ask();
    assert!(!p.tell(31 * S, false));
    p.started();
    assert!(p.tell(32 * S, false));
}
