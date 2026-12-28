// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `agent::turn`.

use super::*;

/// A millisecond (ns).
const MS: u64 = 1_000_000;
/// What someone says who has finished, and in more than a few words.
const WHOLE: &str = "Switch my wallpaper to the dunes.";

fn said(text: &str) -> Do {
    Do::Said(text.into())
}

/// A turn whose speaker said words until a second had passed.
fn spoken() -> Turn {
    let mut turn = Turn::new(0);
    assert_eq!(turn.heard(true, false, 0), Do::Nothing);
    turn.words(900 * MS);
    turn
}

#[test]
fn a_turn_ends_at_a_pause_the_judge_takes_for_the_end() {
    let mut turn = Turn::new(0);
    for at in (0..2000).step_by(20) {
        assert_eq!(turn.heard(true, false, at * MS), Do::Nothing);
    }
    // The pause is asked about once.
    assert_eq!(turn.heard(false, false, 2000 * MS), Do::Ask);
    assert_eq!(turn.heard(false, true, 2020 * MS), Do::Nothing);
    assert_eq!(turn.judged(900, WHOLE.into(), 2100 * MS), said(WHOLE));
    assert!(turn.over());
    // And that was it.
    assert_eq!(turn.heard(false, true, 2120 * MS), Do::Nothing);
    assert_eq!(turn.heard(true, false, 2140 * MS), Do::Nothing);
    assert_eq!(turn.judged(900, WHOLE.into(), 2160 * MS), Do::Nothing);
}

#[test]
fn a_turn_asked_about_early_ends_as_soon_as_the_pause_is_certain() {
    // The answer is there before the gate is sure.
    let mut turn = spoken();
    assert_eq!(turn.heard(true, true, 1100 * MS), Do::Ask);
    assert_eq!(turn.heard(true, true, 1120 * MS), Do::Nothing);
    assert_eq!(turn.judged(FINISHED, WHOLE.into(), 1250 * MS), Do::Nothing);
    assert_eq!(turn.heard(true, true, 1280 * MS), Do::Nothing);
    assert_eq!(turn.heard(false, true, 1300 * MS), said(WHOLE));

    // Or it comes after.
    let mut turn = spoken();
    assert_eq!(turn.heard(true, true, 1100 * MS), Do::Ask);
    assert_eq!(turn.heard(false, true, 1300 * MS), Do::Nothing);
    assert_eq!(turn.judged(FINISHED, WHOLE.into(), 1350 * MS), said(WHOLE));
}

#[test]
fn what_was_said_before_anything_louder_is_asked_anew() {
    // The last "t" of "best": it is not in what was said until then.
    let mut turn = spoken();
    assert_eq!(turn.heard(true, true, 1100 * MS), Do::Ask);
    assert_eq!(turn.judged(990, "Which of them is bes".into(), 1180 * MS), Do::Nothing);
    assert_eq!(turn.heard(true, false, 1200 * MS), Do::Nothing);
    assert_eq!(turn.heard(true, true, 1300 * MS), Do::Ask);
    assert_eq!(turn.judged(990, "Which of them is best?".into(), 1380 * MS), Do::Nothing);
    assert_eq!(turn.heard(false, true, 1500 * MS), said("Which of them is best?"));

    // The answer about it is still owed: the next one is waited for, and
    // no more is asked meanwhile.
    let mut turn = spoken();
    assert_eq!(turn.heard(true, true, 1100 * MS), Do::Ask);
    assert_eq!(turn.heard(true, false, 1200 * MS), Do::Nothing);
    assert_eq!(turn.heard(true, true, 1300 * MS), Do::Nothing);
    assert_eq!(turn.heard(false, true, 1500 * MS), Do::Ask);
    assert_eq!(turn.judged(990, "Which of them is bes".into(), 1520 * MS), Do::Nothing);
    assert_eq!(turn.judged(990, "Which of them is best?".into(), 1600 * MS), said("Which of them is best?"));
}

#[test]
fn an_early_answer_that_ends_nothing_is_asked_again() {
    // Not finished, as far as is known: there before the pause is certain
    // or after it.
    for answered in [1250, 1350] {
        let mut turn = spoken();
        assert_eq!(turn.heard(true, true, 1100 * MS), Do::Ask);
        if answered < 1300 {
            assert_eq!(turn.judged(300, WHOLE.into(), answered * MS), Do::Nothing);
            assert_eq!(turn.heard(false, true, 1300 * MS), Do::Ask);
        } else {
            assert_eq!(turn.heard(false, true, 1300 * MS), Do::Nothing);
            assert_eq!(turn.judged(300, WHOLE.into(), answered * MS), Do::Ask);
        }
        assert_eq!(turn.judged(900, WHOLE.into(), 1500 * MS), said(WHOLE));
    }
    // No words: more of the silence may show some.
    let mut turn = Turn::new(0);
    assert_eq!(turn.heard(true, true, 300 * MS), Do::Ask);
    assert_eq!(turn.judged(900, String::new(), 400 * MS), Do::Nothing);
    assert_eq!(turn.heard(false, true, 500 * MS), Do::Ask);
    assert_eq!(turn.judged(900, "Stop.".into(), 600 * MS), said("Stop."));
}

#[test]
fn a_speaker_who_has_not_finished_is_waited_for() {
    let mut turn = spoken();
    assert_eq!(turn.heard(false, true, 1000 * MS), Do::Ask);
    assert_eq!(turn.judged(10, "I found the".into(), 1100 * MS), Do::Nothing);
    assert_eq!(turn.heard(false, true, 1500 * MS), Do::Nothing);
    // They go on: the turn does, and the next pause is asked about.
    assert_eq!(turn.heard(true, false, 1800 * MS), Do::Nothing);
    assert_eq!(turn.heard(true, false, 2500 * MS), Do::Nothing);
    assert_eq!(turn.heard(false, true, 3000 * MS), Do::Ask);
    assert_eq!(turn.judged(FINISHED, "I found the missing key.".into(), 3100 * MS), said("I found the missing key."));

    // They stay quiet: that is the end, whatever the judge took it for,
    // and sooner where it was not sure.
    for (likely, wait) in [(0, WAIT_NS), (UNFINISHED, UNSURE_NS)] {
        let mut turn = spoken();
        assert_eq!(turn.heard(false, true, 1000 * MS), Do::Ask);
        assert_eq!(turn.judged(likely, WHOLE.into(), 1100 * MS), Do::Nothing);
        assert_eq!(turn.heard(false, true, 1000 * MS + wait - MS), Do::Nothing);
        assert_eq!(turn.heard(false, true, 1000 * MS + wait), said(WHOLE));
    }
}

#[test]
fn how_long_someone_is_waited_for() {
    // The judge knows a sentence.
    assert_eq!(patience(FINISHED, WHOLE), 0);
    assert_eq!(patience(FINISHED - 1, WHOLE), UNSURE_NS);
    assert_eq!(patience(UNFINISHED - 1, WHOLE), WAIT_NS);
    // Of a few words it can tell little, whatever it says.
    for few in ["Yes.", "Next song", "Turn it off."] {
        assert_eq!(patience(UNFINISHED, few), 0, "{few}");
        assert_eq!(patience(0, few), UNSURE_NS, "{few}");
    }
    // Nobody ends with these.
    for open in ["Open the", "Um.", "So...", "Could you?", "Tell Anna, and", "Read me the names and the"] {
        assert_eq!(patience(1000, open), WAIT_NS, "{open}");
    }
    assert_eq!((patience(900, "I think so."), patience(900, "Very well."), patience(900, "How could you?")), (0, 0, 0));
    // And seldom with these.
    assert_eq!(patience(1000, "Set a timer for"), UNSURE_NS);
    assert_eq!(patience(0, "What is this one here for?"), WAIT_NS);
    // No words at all: a cough.
    assert_eq!((patience(0, ""), patience(0, " ...")), (0, 0));
}

#[test]
fn a_judge_that_does_not_answer_is_not_waited_for() {
    let mut turn = Turn::new(0);
    assert_eq!(turn.heard(false, true, 500 * MS), Do::Ask);
    assert_eq!(turn.heard(false, true, 500 * MS + JUDGE_NS - MS), Do::Nothing);
    assert_eq!(turn.heard(false, true, 500 * MS + JUDGE_NS), Do::End);
    // Asked early, it has as long from the certain pause on.
    let mut turn = Turn::new(0);
    assert_eq!(turn.heard(true, true, 300 * MS), Do::Ask);
    assert_eq!(turn.heard(false, true, 500 * MS), Do::Nothing);
    assert_eq!(turn.heard(false, true, 500 * MS + JUDGE_NS - MS), Do::Nothing);
    assert_eq!(turn.heard(false, true, 500 * MS + JUDGE_NS), Do::End);
}

#[test]
fn what_the_judge_says_of_an_earlier_pause_is_not_this_ones() {
    let mut turn = Turn::new(0);
    assert_eq!(turn.heard(false, true, 1000 * MS), Do::Ask);
    // They speak on before the judge answers, and pause again.
    assert_eq!(turn.heard(true, false, 1100 * MS), Do::Nothing);
    // The answer about the first pause comes while they speak ...
    assert_eq!(turn.judged(950, "Switch my".into(), 1200 * MS), Do::Nothing);
    assert_eq!(turn.heard(false, true, 2000 * MS), Do::Ask);
    assert_eq!(turn.judged(950, WHOLE.into(), 2100 * MS), said(WHOLE));

    // ... or after the second pause was asked about.
    let mut turn = spoken();
    assert_eq!(turn.heard(false, true, 1000 * MS), Do::Ask);
    assert_eq!(turn.heard(true, false, 1100 * MS), Do::Nothing);
    assert_eq!(turn.heard(false, true, 2000 * MS), Do::Ask);
    assert_eq!(turn.judged(950, "Switch my".into(), 2010 * MS), Do::Nothing);
    assert!(!turn.over());
    assert_eq!(turn.judged(10, WHOLE.into(), 2100 * MS), Do::Nothing);
    assert_eq!(turn.heard(false, true, 2000 * MS + WAIT_NS), said(WHOLE));
}

#[test]
fn a_sound_without_words_is_over_at_its_first_pause() {
    let mut turn = Turn::new(0);
    assert_eq!(turn.heard(true, false, 100 * MS), Do::Nothing);
    assert_eq!(turn.heard(false, true, 700 * MS), Do::Ask);
    assert_eq!(turn.judged(0, String::new(), 800 * MS), said(""));
    // Nobody hears it yet: there may be words in it.
    let mut turn = Turn::new(0);
    for (speaking, at) in [(true, 500), (false, 700)] {
        assert_eq!(turn.heard(speaking, true, at * MS), Do::Ask);
        turn.not_judged(at * MS);
    }
    assert_eq!(turn.heard(false, true, 700 * MS + WAIT_NS - MS), Do::Nothing);
    assert_eq!(turn.heard(false, true, 700 * MS + WAIT_NS), Do::End);
}

#[test]
fn who_says_no_more_words_has_paused_whatever_is_heard() {
    // Music goes on after the last word: the gate hears no pause.
    let mut turn = Turn::new(0);
    let last = 1_500 * MS;
    for at in (0..).step_by(20).map(|at| at * MS).take_while(|&at| at < last + WORDS_NS) {
        if at <= last && at % (300 * MS) == 0 {
            turn.words(at);
        }
        assert_eq!(turn.heard(true, false, at), Do::Nothing, "{} ms", at / MS);
    }
    assert_eq!(turn.heard(true, false, last + WORDS_NS), Do::Ask);
    assert_eq!(turn.heard(true, false, last + WORDS_NS + 20 * MS), Do::Nothing);
    assert_eq!(turn.judged(10, WHOLE.into(), last + WORDS_NS + 100 * MS), Do::Nothing);
    // They go on.
    turn.words(last + WORDS_NS + 500 * MS);
    assert_eq!(turn.heard(true, false, last + WORDS_NS + 520 * MS), Do::Nothing);
    assert_eq!(turn.heard(true, false, last + 2 * WORDS_NS + 499 * MS), Do::Nothing);
    assert_eq!(turn.heard(true, false, last + 2 * WORDS_NS + 500 * MS), Do::Ask);
    assert_eq!(turn.judged(900, WHOLE.into(), last + 2 * WORDS_NS + 600 * MS), said(WHOLE));

    // Who speaks on after a pause is given time for the next word.
    let mut turn = Turn::new(0);
    turn.words(500 * MS);
    assert_eq!(turn.heard(false, true, 1_000 * MS), Do::Ask);
    assert_eq!(turn.judged(10, WHOLE.into(), 1_100 * MS), Do::Nothing);
    assert_eq!(turn.heard(true, false, 2_500 * MS), Do::Nothing);
    assert_eq!(turn.heard(true, false, 2_500 * MS + WORDS_NS - MS), Do::Nothing);
    assert_eq!(turn.heard(true, false, 2_500 * MS + WORDS_NS), Do::Ask);

    // And a sound that has held no word yet may still hold one.
    let mut turn = Turn::new(0);
    assert_eq!(turn.heard(true, false, 10 * WORDS_NS), Do::Nothing);
}

#[test]
fn a_turn_that_goes_on_and_on_is_ended() {
    let mut turn = Turn::new(5);
    assert_eq!(turn.heard(true, false, LONGEST_NS), Do::Nothing);
    assert_eq!(turn.heard(true, true, LONGEST_NS + 5), Do::End);
    assert!(turn.over());
}
