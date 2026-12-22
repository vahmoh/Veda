// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! When a speaker has finished: the end of their turn.
//!
//! The agent hears with a listener on this computer (`proto::models`),
//! which writes a speaker's words as they are said and says nothing of
//! whether they are done. A pause is not the end: people stop to think in
//! the middle of a sentence, and an agent that answers every pause talks
//! over them, while one that waits out a long silence every time is slow.
//! So the end is decided here ([`Turn`]), from two things:
//!
//! * **The echo gate** ([`crate::gate`]) says when the speaker pauses. It
//!   takes music near them for speech, and cannot tell their pause in it:
//!   there they have paused once no more words of theirs came for a while
//!   ([`WORDS_NS`]).
//! * **A judge** then says how likely they have finished, from the sound
//!   of what they said: the listener's, asked at each pause
//!   (`proto::models::Hearing::pause`). Likely enough ([`FINISHED`]), and
//!   the turn ends there, a fraction of a second after the last word.
//!
//! A speaker judged not to have finished is waited for: the turn goes on
//! if they do, and ends if they stay quiet ([`WAIT_NS`] from the pause's
//! start), since the judge may be wrong and a silence that long is an end
//! by itself. Who has said no word by then is not: it was a cough, or a
//! door. A judge that does not answer in time ([`JUDGE_NS`]) is not
//! waited for either, and a turn that goes on and on is ended
//! ([`LONGEST_NS`]): the listener's work is for one speaker's turn, not
//! for a room's talk.

/// How likely a speaker has finished, in thousandths, for their turn to
/// end at a pause.
pub const FINISHED: u32 = 500;
/// How long a pause is at most, when the judge takes the speaker not to
/// have finished (ns).
pub const WAIT_NS: u64 = 1_600_000_000;
/// How long the judge is waited for (ns).
pub const JUDGE_NS: u64 = 1_000_000_000;
/// A speaker of whom no more words came for this long has paused, whatever
/// else is heard (ns): the listener writes a word a third of a second after
/// it was said, and few words take a second.
pub const WORDS_NS: u64 = 2_000_000_000;
/// The longest turn (ns).
pub const LONGEST_NS: u64 = 60_000_000_000;

/// What to do about a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Do {
    Nothing,
    /// Ask the judge whether the speaker has finished.
    Ask,
    /// The turn is over.
    End,
}

/// A speaker's turn while it is heard (see the module's documentation).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Turn {
    began: u64,
    /// Since when the speaker is quiet.
    paused: Option<u64>,
    /// When the judge was asked about this pause.
    asked: Option<u64>,
    /// How often the judge was asked, and how often it answered: what it
    /// says of an earlier pause is not taken for this one's.
    asks: u32,
    answers: u32,
    /// The judge took the speaker not to have finished at this pause.
    unfinished: bool,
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
            asked: None,
            asks: 0,
            answers: 0,
            unfinished: false,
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

    /// More words of the speaker's came at `now`.
    pub fn words(&mut self, now: u64) {
        self.worded = true;
        self.wordless = self.wordless.map(|_| now);
    }

    /// The gate's word at `now`: the speaker is `speaking`, or quiet.
    pub fn heard(&mut self, speaking: bool, now: u64) -> Do {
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
        if goes_on {
            self.paused = None;
            self.asked = None;
            self.unfinished = false;
            return Do::Nothing;
        }
        let since = *self.paused.get_or_insert(now);
        let Some(asked) = self.asked else {
            self.asked = Some(now);
            self.asks += 1;
            return Do::Ask;
        };
        let waited =
            if self.unfinished { now.saturating_sub(since) >= WAIT_NS } else { now.saturating_sub(asked) >= JUDGE_NS };
        if waited { self.end() } else { Do::Nothing }
    }

    /// The judge's answer: the speaker has finished, as `likely` as that
    /// in thousandths.
    pub fn judged(&mut self, likely: u32) -> Do {
        self.answers += 1;
        // An answer about a pause the speaker has spoken on from, or one
        // that an earlier pause is still owed.
        if self.over || self.asked.is_none() || self.answers != self.asks {
            return Do::Nothing;
        }
        if likely >= FINISHED || !self.worded {
            return self.end();
        }
        self.unfinished = true;
        Do::Nothing
    }

    /// The judge is not there yet, nor who writes the words: the pause is
    /// waited out.
    pub fn not_judged(&mut self) {
        self.answers += 1;
        self.unfinished = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A millisecond (ns).
    const MS: u64 = 1_000_000;

    #[test]
    fn a_turn_ends_at_a_pause_the_judge_takes_for_the_end() {
        let mut turn = Turn::new(0);
        for at in (0..2000).step_by(20) {
            assert_eq!(turn.heard(true, at * MS), Do::Nothing);
        }
        // The pause is asked about once.
        assert_eq!(turn.heard(false, 2000 * MS), Do::Ask);
        assert_eq!(turn.heard(false, 2020 * MS), Do::Nothing);
        assert_eq!(turn.judged(900), Do::End);
        assert!(turn.over());
        // And that was it.
        assert_eq!(turn.heard(false, 2040 * MS), Do::Nothing);
        assert_eq!(turn.heard(true, 2060 * MS), Do::Nothing);
        assert_eq!(turn.judged(900), Do::Nothing);
    }

    #[test]
    fn a_speaker_who_has_not_finished_is_waited_for() {
        let mut turn = Turn::new(0);
        assert_eq!(turn.heard(true, 0), Do::Nothing);
        turn.words(900 * MS);
        assert_eq!(turn.heard(false, 1000 * MS), Do::Ask);
        assert_eq!(turn.judged(100), Do::Nothing);
        assert_eq!(turn.heard(false, 1500 * MS), Do::Nothing);
        // They go on: the turn does, and the next pause is asked about.
        assert_eq!(turn.heard(true, 1800 * MS), Do::Nothing);
        assert_eq!(turn.heard(true, 2500 * MS), Do::Nothing);
        assert_eq!(turn.heard(false, 3000 * MS), Do::Ask);
        assert_eq!(turn.judged(FINISHED), Do::End);

        // They stay quiet: that is the end, whatever the judge took it for.
        let mut turn = Turn::new(0);
        turn.words(900 * MS);
        assert_eq!(turn.heard(false, 1000 * MS), Do::Ask);
        assert_eq!(turn.judged(FINISHED - 1), Do::Nothing);
        assert_eq!(turn.heard(false, 1000 * MS + WAIT_NS - MS), Do::Nothing);
        assert_eq!(turn.heard(false, 1000 * MS + WAIT_NS), Do::End);
    }

    #[test]
    fn a_judge_that_does_not_answer_is_not_waited_for() {
        let mut turn = Turn::new(0);
        assert_eq!(turn.heard(false, 500 * MS), Do::Ask);
        assert_eq!(turn.heard(false, 500 * MS + JUDGE_NS - MS), Do::Nothing);
        assert_eq!(turn.heard(false, 500 * MS + JUDGE_NS), Do::End);
    }

    #[test]
    fn what_the_judge_says_of_an_earlier_pause_is_not_this_ones() {
        let mut turn = Turn::new(0);
        assert_eq!(turn.heard(false, 1000 * MS), Do::Ask);
        // They speak on before the judge answers, and pause again.
        assert_eq!(turn.heard(true, 1100 * MS), Do::Nothing);
        // The answer about the first pause comes while they speak ...
        assert_eq!(turn.judged(950), Do::Nothing);
        assert_eq!(turn.heard(false, 2000 * MS), Do::Ask);
        assert_eq!(turn.judged(950), Do::End);

        // ... or after the second pause was asked about.
        let mut turn = Turn::new(0);
        turn.words(900 * MS);
        assert_eq!(turn.heard(false, 1000 * MS), Do::Ask);
        assert_eq!(turn.heard(true, 1100 * MS), Do::Nothing);
        assert_eq!(turn.heard(false, 2000 * MS), Do::Ask);
        assert_eq!(turn.judged(950), Do::Nothing);
        assert!(!turn.over());
        assert_eq!(turn.judged(10), Do::Nothing);
        assert_eq!(turn.heard(false, 2000 * MS + WAIT_NS), Do::End);
    }

    #[test]
    fn a_sound_without_words_is_over_at_its_first_pause() {
        let mut turn = Turn::new(0);
        assert_eq!(turn.heard(true, 100 * MS), Do::Nothing);
        assert_eq!(turn.heard(false, 700 * MS), Do::Ask);
        assert_eq!(turn.judged(0), Do::End);
        // The first word may be written after the pause was told.
        let mut turn = Turn::new(0);
        assert_eq!(turn.heard(false, 700 * MS), Do::Ask);
        turn.words(720 * MS);
        assert_eq!(turn.judged(0), Do::Nothing);
        // Nobody writes yet: there may be words in it.
        let mut turn = Turn::new(0);
        assert_eq!(turn.heard(false, 700 * MS), Do::Ask);
        turn.not_judged();
        assert_eq!(turn.heard(false, 700 * MS + WAIT_NS - MS), Do::Nothing);
        assert_eq!(turn.heard(false, 700 * MS + WAIT_NS), Do::End);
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
            assert_eq!(turn.heard(true, at), Do::Nothing, "{} ms", at / MS);
        }
        assert_eq!(turn.heard(true, last + WORDS_NS), Do::Ask);
        assert_eq!(turn.heard(true, last + WORDS_NS + 20 * MS), Do::Nothing);
        assert_eq!(turn.judged(100), Do::Nothing);
        // They go on.
        turn.words(last + WORDS_NS + 500 * MS);
        assert_eq!(turn.heard(true, last + WORDS_NS + 520 * MS), Do::Nothing);
        assert_eq!(turn.heard(true, last + 2 * WORDS_NS + 499 * MS), Do::Nothing);
        assert_eq!(turn.heard(true, last + 2 * WORDS_NS + 500 * MS), Do::Ask);
        assert_eq!(turn.judged(900), Do::End);

        // Who speaks on after a pause is given time for the next word.
        let mut turn = Turn::new(0);
        turn.words(500 * MS);
        assert_eq!(turn.heard(false, 1_000 * MS), Do::Ask);
        assert_eq!(turn.judged(100), Do::Nothing);
        assert_eq!(turn.heard(true, 2_500 * MS), Do::Nothing);
        assert_eq!(turn.heard(true, 2_500 * MS + WORDS_NS - MS), Do::Nothing);
        assert_eq!(turn.heard(true, 2_500 * MS + WORDS_NS), Do::Ask);

        // And a sound that has held no word yet may still hold one.
        let mut turn = Turn::new(0);
        assert_eq!(turn.heard(true, 10 * WORDS_NS), Do::Nothing);
    }

    #[test]
    fn a_turn_that_goes_on_and_on_is_ended() {
        let mut turn = Turn::new(5);
        assert_eq!(turn.heard(true, LONGEST_NS), Do::Nothing);
        assert_eq!(turn.heard(true, LONGEST_NS + 5), Do::End);
        assert!(turn.over());
    }
}
