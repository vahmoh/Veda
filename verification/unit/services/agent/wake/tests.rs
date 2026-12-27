// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `agent::wake`.

use super::*;

#[test]
fn the_agent_greets_by_the_hour_and_not_twice() {
    assert_eq!(greeting(5, false), "Good morning.");
    assert_eq!(greeting(11, false), "Good morning.");
    assert_eq!(greeting(12, false), "Good afternoon.");
    assert_eq!(greeting(18, false), "Good evening.");
    assert_eq!(greeting(22, false), "Hello.");
    assert_eq!(greeting(3, false), "Hello.");
    assert_eq!(greeting(7, true), "Yes?");
}

#[test]
fn wakes_when_called() {
    assert_eq!(addressed("Veda, play some music.", "Veda").as_deref(), Some("play some music."));
    assert_eq!(addressed("Hey Veda!", "Veda").as_deref(), Some(""));
    assert_eq!(addressed("hey veda what's the weather like", "Veda").as_deref(), Some("what's the weather like"));
    assert_eq!(addressed("Okay so um Veda open my notes", "Veda"), None, "three openers is not calling");
    assert_eq!(addressed("OK Veda, open my notes", "Veda").as_deref(), Some("open my notes"));
    assert_eq!(addressed("What time is it, Veda?", "Veda").as_deref(), Some("what time is it"));
    assert_eq!(addressed("Hey Samantha, hi", "Samantha").as_deref(), Some("hi"));
    // The recogniser may be one letter off, or write one more.
    assert_eq!(addressed("Hey Samanta, lights", "Samantha").as_deref(), Some("lights"));
    assert_eq!(addressed("Hey Vida, stop the music.", "Veda").as_deref(), Some("stop the music."));
    assert_eq!(addressed("Vedai, stop the music.", "Veda").as_deref(), Some("stop the music."));
    // Somebody else may be called so.
    for other in ["Vera, open the door.", "What time is it, Vida?", "Ada, dinner is ready.", "Eda."] {
        assert_eq!(addressed(other, "Veda"), None, "{other}");
    }
}

#[test]
fn a_misheard_hey_calls_too() {
    assert_eq!(addressed("He Veda play some music", "Veda").as_deref(), Some("play some music"));
    assert_eq!(addressed("Te Veda.", "Veda").as_deref(), Some(""));
    assert_eq!(addressed("Oh, hay Veda, stop.", "Veda").as_deref(), Some("stop."));
    // Right before the name as it is written, and nowhere else.
    assert_eq!(addressed("He vena cava", "Veda"), None);
    assert_eq!(addressed("He told Veda to stop", "Veda"), None);
}

#[test]
fn a_call_is_plain_before_its_sentence_is_over() {
    for heard in ["Hey Veda", "Veda", "He Veda", "Hey, Veda what", "Okay. Hey Veda", "Oh well, Veda,"] {
        assert!(calling(heard, "Veda"), "{heard}");
    }
    // The last word may go on; once it is over it may be a letter off.
    assert!(!calling("Hey Ved", "Veda") && calling("Hey Vida what", "Veda") && calling("Hey Vida.", "Veda"));
    for heard in ["", "Hey", "Hey Vedanta", "What time is it Veda", "I told Veda", "Okay so um Veda", "Hey very good"] {
        assert!(!calling(heard, "Veda"), "{heard}");
    }
    assert!(calling("Hey Big Ben", "Big Ben") && !calling("Hey big news", "Big Ben") && !calling("Hey", ""));
    // What is plainly a call is one at the end as well.
    for heard in ["Hey Veda what's up", "He Veda", "Dancing. Veda, turn it down"] {
        assert!(calling(heard, "Veda") && call(heard, "Veda").is_some(), "{heard}");
    }
}

#[test]
fn the_recogniser_is_told_the_name() {
    assert_eq!(calls(" Veda ")[..3], ["Veda", "Hey Veda", "Hi Veda"]);
    assert!(calls(" ").is_empty());
    for called in calls("Veda") {
        assert!(calling(&called, "Veda") && addressed(&called, "Veda").as_deref() == Some(""), "{called}");
    }
}

#[test]
fn wakes_amid_other_words() {
    // A song or someone else before the call, in the same transcript.
    assert_eq!(addressed("Dancing in the moonlight. Veda, turn it down.", "Veda").as_deref(), Some("turn it down."));
    assert_eq!(addressed("and then we went home. Hey Veda.", "Veda").as_deref(), Some(""));
    assert_eq!(addressed("Play some music, hey Veda?", "Veda").as_deref(), Some("play some music"));
    assert_eq!(addressed("I mean it. What's the time Veda", "Veda").as_deref(), Some("what's the time"));
}

#[test]
fn the_call_without_what_came_before() {
    let call = |t| super::call(t, "Veda");
    assert_eq!(call("Dancing in the moonlight. Veda, turn it down.").as_deref(), Some("Veda, turn it down."));
    assert_eq!(call("Hey Veda, what time is it?").as_deref(), Some("Hey Veda, what time is it?"));
    assert_eq!(call("Oh well. What time is it, Veda?").as_deref(), Some("What time is it, Veda?"));
    assert_eq!(call("I mean it. What's the time Veda").as_deref(), Some("What's the time Veda"));
    assert_eq!(call("I was telling Anna about Veda yesterday"), None);
}

#[test]
fn ignores_mentions() {
    assert_eq!(addressed("I was telling Anna about Veda yesterday", "Veda"), None);
    assert_eq!(addressed("Veda's voice is nice, isn't it", "Veda").as_deref(), Some("voice is nice, isn't it"));
    assert_eq!(addressed("", "Veda"), None);
    assert_eq!(addressed("very nice", "Vera"), None, "a common word is not the name");
    assert_eq!(addressed("Very good. Very nice.", "Vera"), None);
    assert_eq!(addressed("Now play it", "Nova"), None);
    assert_eq!(addressed("Veda", ""), None);
}

#[test]
fn the_budget_lasts_its_period() {
    const MIN: u64 = 60_000_000_000;
    let mut b = Budget::new(10 * MIN, 60 * MIN, 0);
    assert!(b.allows(0));
    // Ten stretches of a minute, whoever listened: the period's budget.
    for i in 0..10 {
        assert!(b.allows(i * MIN));
        b.spend(MIN);
    }
    assert!(!b.allows(20 * MIN));
    assert!(b.report_exhausted() && !b.report_exhausted());
    assert!(!b.allows(59 * MIN));
    // A new period starts afresh.
    assert!(b.allows(61 * MIN));
    assert!(b.report_exhausted());
}

#[test]
fn notices_near_misses() {
    assert!(resembles("Hi Vita, how are you", "Veda"));
    assert!(!resembles("very nice indeed", "Vera"));
    assert!(!resembles("play some music", "Veda"));
}
