// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `agent::meant`.

use super::*;

const SAID: &str = "The dentist is at three on Friday, and your sister comes at";

#[test]
fn a_nod_does_not_stop_the_agent() {
    for heard in [
        "Mm-hmm.",
        "Uh-huh.",
        "Okay.",
        "Yeah, okay.",
        "Right. I see.",
        "Mhm.",
        "Hmm.",
        "All right.",
        "Uh...",
        "Um, okay.",
        "Huh.",
        "Ma'am.",
    ] {
        assert_eq!(meant(heard, SAID, true), Meant::Nod, "{heard}");
        assert!(!takes_the_word(heard, SAID, true), "{heard}");
        // Asked something, that is the answer.
        assert_eq!(meant(heard, "Shall I move the dentist? It is at three", true), Meant::Turn, "{heard}");
    }
    for heard in ["Okay, and tomorrow?", "Right, cancel it.", "Yes.", "No.", "I see a problem.", "Um, no.", "Huh?"] {
        assert_eq!(meant(heard, SAID, true), Meant::Turn, "{heard}");
    }
}

#[test]
fn wait_and_go_on_are_no_turns() {
    for heard in ["Wait.", "Wait, wait.", "Hold on.", "Hold on a second.", "Just a moment, please.", "Okay, wait."] {
        assert_eq!(meant(heard, SAID, true), Meant::Wait, "{heard}");
    }
    for heard in ["Go on.", "Okay, go on.", "Please continue.", "You can go ahead now."] {
        assert_eq!(meant(heard, SAID, true), Meant::GoOn, "{heard}");
    }
    for heard in
        ["Wait for the train.", "Go on Friday.", "Just.", "Please.", "Hold on to it.", "Continue with the list."]
    {
        assert_eq!(meant(heard, SAID, true), Meant::Turn, "{heard}");
    }
}

#[test]
fn its_own_words_are_nobodys_turn() {
    // As they come back: with a piece missing, or a letter wrong.
    for heard in ["", " ", "...", "sister", "and your sister", "riday and your sis", "Friday and your mister comes"] {
        assert_eq!(meant(heard, SAID, false), Meant::Nothing, "{heard:?}");
        assert!(!takes_the_word(heard, SAID, false), "{heard:?}");
    }
    // Not what it said a while ago, nor what stops it.
    for heard in ["The dentist", "Friday is no good", "your brother", "sis"] {
        assert_eq!(meant(heard, &alloc::format!("{SAID} seven in the evening"), false), Meant::Turn, "{heard}");
    }
    for heard in ["Stop.", "No.", "Cancel."] {
        assert_eq!(meant(heard, "I can stop it, or cancel, no matter", false), Meant::Turn, "{heard}");
    }
}

#[test]
fn someone_may_say_what_the_agent_said() {
    let said = "I could show you the dunes or the aurora";
    assert_eq!(meant("The aurora.", said, false), Meant::Nothing);
    assert_eq!(meant("The aurora.", said, true), Meant::Turn);
    assert_eq!(meant("The aurora, please.", said, false), Meant::Turn);
}

#[test]
fn someone_takes_the_word_with_words_of_their_own() {
    // A word by itself may be a nod, or the first of "wait a second".
    for heard in ["Actually", "Hold", "What"] {
        assert!(!takes_the_word(heard, SAID, true), "{heard}");
    }
    for heard in ["Actually, keep", "Hold it", "What about", "Okay but", "Wait what"] {
        assert!(takes_the_word(heard, SAID, false), "{heard}");
    }
    for heard in ["Hold on", "Wait a", "Okay okay"] {
        assert!(!takes_the_word(heard, SAID, false), "{heard}");
    }
    // The last word may be half said.
    for heard in ["Go o", "Hold o", "Okay, wai", "Okay, pl", "Wait a sec", "All ri", "Okay, go o"] {
        assert!(!takes_the_word(heard, SAID, true), "{heard}");
    }
    for heard in ["Go to", "Hold of", "Okay, wall", "Okay go of"] {
        assert!(takes_the_word(heard, SAID, true), "{heard}");
    }
}
