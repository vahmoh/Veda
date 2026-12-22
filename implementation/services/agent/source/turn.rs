// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! When a speaker has finished: the end of their turn.
//!
//! The agent hears with a listener on this computer (`proto::models`),
//! which writes a speaker's words as they are said and says nothing of
//! whether they are done. A pause is not the end: people stop to think in
//! the middle of a sentence, and an agent that answers every pause talks
//! over them, while one that waits out a long silence every time is slow.
//! So the end is decided here ([`Turn`]), from three things:
//!
//! * **The echo gate** ([`crate::gate`]) says when the speaker pauses. It
//!   takes music near them for speech, and cannot tell their pause in it:
//!   there they have paused once no more words of theirs came for a while
//!   ([`WORDS_NS`]).
//! * **A judge** then says how likely they have finished, from the sound
//!   of what they said: the listener's, asked at each pause
//!   (`proto::models::Hearing::pause`). It knows a sentence well, and next
//!   to nothing of a word or two.
//! * **Their words**, all of which come with the judge's answer: nobody
//!   ends with "the".
//!
//! Likely enough, and the turn ends there, a fraction of a second after the
//! last word. Otherwise the speaker is waited for ([`patience`]): the turn
//! goes on if they do, and ends if they stay quiet, since the judge may be
//! wrong and a silence that long is an end by itself. Who has said no word is
//! not waited for: it was a cough, or a door. A judge that does not answer in
//! time ([`JUDGE_NS`]) is not either, and a turn that goes on and on is ended
//! ([`LONGEST_NS`]): the listener's work is for one speaker's turn, not for a
//! room's talk.
//!
//! **Asked early.** The gate takes a third of a second to be sure of a pause,
//! and the answer takes half of that again. So the question is asked at the
//! first stillness, and its answer is there when the pause is certain. It
//! holds if nothing louder than the room was heard since: a last "t" is loud
//! enough to be asked about anew. What is said to be unfinished then is asked
//! again at the certain pause, and so is a sound without words: both are heard
//! better with more of the silence after them.

use alloc::string::String;

use crate::wake;

/// How likely a speaker has finished, in thousandths, for their turn to
/// end at a pause ...
pub const FINISHED: u32 = 500;
/// ... and under which they have not, by all that is to be heard.
pub const UNFINISHED: u32 = 50;
/// Of so few words the judge cannot tell whether that was all.
pub const FEW: usize = 3;
/// How long a pause is at most, when the speaker is taken not to have
/// finished, and when that is not clear (ns).
pub const WAIT_NS: u64 = 1_600_000_000;
pub const UNSURE_NS: u64 = 700_000_000;
/// How long the judge is waited for (ns).
pub const JUDGE_NS: u64 = 1_000_000_000;
/// A speaker of whom no more words came for this long has paused, whatever
/// else is heard (ns): the listener writes a word a third of a second after
/// it was said, and few words take a second.
pub const WORDS_NS: u64 = 2_000_000_000;
/// The longest turn (ns).
pub const LONGEST_NS: u64 = 60_000_000_000;

/// Words nobody ends with ...
const NEVER_LAST: &[&str] =
    &["a", "an", "and", "because", "but", "er", "erm", "if", "my", "or", "our", "the", "their", "uh", "um", "your"];
/// ... those a question may end with ("What is it for?"), though more follows
/// most of the time ("Set a timer for") ...
const SELDOM_LAST: &[&str] = &["about", "at", "for", "from", "into", "of", "some", "to", "with"];
/// ... and what begins something where it is all there is.
const NEVER_ALONE: &[&str] = &["can you", "could you", "hey", "i think", "so", "well", "would you"];

/// How long to wait at a pause for a speaker who has said `said` to go on
/// (ns), who has finished as `likely` as the judge has it in thousandths.
pub fn patience(likely: u32, said: &str) -> u64 {
    let words = wake::words(said);
    let Some(last) = words.last().map(String::as_str) else { return 0 };
    if NEVER_LAST.contains(&last) || NEVER_ALONE.contains(&words.join(" ").as_str()) {
        return WAIT_NS;
    }
    let few = words.len() <= FEW;
    if likely < if few { UNFINISHED } else { FINISHED } {
        return if few || likely >= UNFINISHED { UNSURE_NS } else { WAIT_NS };
    }
    if SELDOM_LAST.contains(&last) { UNSURE_NS } else { 0 }
}

/// What to do about a turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Do {
    Nothing,
    /// Ask whether the speaker has finished, and what they said if they
    /// have.
    Ask,
    /// The turn is over: ask for all that was said.
    End,
    /// The turn is over, and this is all that was said.
    Said(String),
}

/// What came of a question about a pause.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Answer {
    Owed,
    /// The speaker has said `said`, and is waited for so long (ns).
    Given {
        said: String,
        patience: u64,
    },
    /// Nobody is there yet to ask.
    Nobody,
}

/// A question about a pause.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Question {
    asked: u64,
    /// Asked before the gate was sure of the pause.
    early: bool,
    answer: Answer,
}

/// A speaker's turn while it is heard (see the module's documentation).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Turn {
    began: u64,
    /// Since when the gate is sure that the speaker is quiet.
    paused: Option<u64>,
    /// What was asked about this pause: what is said of an earlier one is
    /// not taken for it.
    question: Option<Question>,
    /// How often the listener was asked, and how often it answered.
    asks: u32,
    answers: u32,
    /// The speaker has said words; and since when they, or something else,
    /// have been heard without another.
    worded: bool,
    wordless: Option<u64>,
    over: bool,
}

impl Turn {
    /// A turn that begins at `now`, with the speaker speaking.
    pub fn new(now: u64) -> Turn {
        Turn {
            began: now,
            paused: None,
            question: None,
            asks: 0,
            answers: 0,
            worded: false,
            wordless: Some(now),
            over: false,
        }
    }

    /// The turn is over.
    pub fn over(&self) -> bool {
        self.over
    }

    fn end(&mut self) -> Do {
        self.over = true;
        Do::End
    }

    fn ask(&mut self, early: bool, now: u64) -> Do {
        self.question = Some(Question { asked: now, early, answer: Answer::Owed });
        self.asks += 1;
        Do::Ask
    }

    /// More words of the speaker's came at `now`.
    pub fn words(&mut self, now: u64) {
        self.worded = true;
        self.wordless = self.wordless.map(|_| now);
    }

    /// The gate's word at `now`: the speaker is `speaking`, or has paused; and
    /// it is `still`, for the moment.
    pub fn heard(&mut self, speaking: bool, still: bool, now: u64) -> Do {
        if self.over {
            return Do::Nothing;
        }
        if now.saturating_sub(self.began) >= LONGEST_NS {
            return self.end();
        }
        let goes_on = if speaking {
            let since = *self.wordless.get_or_insert(now);
            !self.worded || now.saturating_sub(since) < WORDS_NS
        } else {
            self.wordless = None;
            false
        };
        if !goes_on {
            self.paused.get_or_insert(now);
            return self.pauses(now);
        }
        self.paused = None;
        if !still {
            self.question = None;
        } else if self.question.is_none() && self.answers == self.asks {
            return self.ask(true, now);
        }
        Do::Nothing
    }

    /// What becomes of the turn at a pause the gate is sure of.
    fn pauses(&mut self, now: u64) -> Do {
        let since = self.paused.unwrap_or(now);
        let Some(question) = &self.question else { return self.ask(false, now) };
        let (wait, said) = match &question.answer {
            Answer::Owed => (since.max(question.asked) + JUDGE_NS, None),
            Answer::Given { said, patience } => (since + patience, Some(said)),
            Answer::Nobody => (since + WAIT_NS, None),
        };
        // An early answer counts if it ends the turn, and has words.
        let wordless = said.is_none_or(|said| wake::words(said).is_empty());
        if question.early && question.answer != Answer::Owed && (wait > since || wordless) {
            return self.ask(false, now);
        }
        if now < wait {
            return Do::Nothing;
        }
        self.over = true;
        said.map_or(Do::End, |said| Do::Said(said.clone()))
    }

    /// The listener's answer at `now`: the speaker has finished, as `likely`
    /// as that in thousandths, and has said `said`.
    pub fn judged(&mut self, likely: u32, said: String, now: u64) -> Do {
        self.answered(Answer::Given { patience: patience(likely, &said), said }, now)
    }

    /// The listener is not there yet to answer: the pause is waited out.
    pub fn not_judged(&mut self, now: u64) {
        let _ = self.answered(Answer::Nobody, now);
    }

    fn answered(&mut self, answer: Answer, now: u64) -> Do {
        self.answers += 1;
        // An answer about a pause the speaker has spoken on from, or one
        // that an earlier pause is still owed.
        let Some(question) = self.question.as_mut().filter(|_| !self.over && self.answers == self.asks) else {
            return Do::Nothing;
        };
        question.answer = answer;
        if self.paused.is_some() { self.pauses(now) } else { Do::Nothing }
    }
}

#[cfg(test)]
mod tests {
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
        assert_eq!(
            turn.judged(FINISHED, "I found the missing key.".into(), 3100 * MS),
            said("I found the missing key.")
        );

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
        assert_eq!(
            (patience(900, "I think so."), patience(900, "Very well."), patience(900, "How could you?")),
            (0, 0, 0)
        );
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
}
