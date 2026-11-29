// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What of the agent is held back once the user stopped it, or typed over
//! what it was saying.
//!
//! Deepgram has no message that stops an answer in silence. What stops one
//! is a turn of the user's: Deepgram then drops the answer where it was,
//! forgets what of it was not said yet, and cancels the calls it waited
//! for, as when the user talks over the agent. So a stop is told as a
//! notice ([`crate::notice::Notice::Stopped`]) that asks the language
//! model to say nothing, and since a model may answer even that ("Okay."),
//! what it answers is neither played nor shown. [`Quiet`] decides, of each
//! thing that comes from Deepgram, whether it is still wanted:
//!
//! * **Typed over** ([`Quiet::replaced`]): what is left of the answer on
//!   its way is not played, until Deepgram takes the turn typed.
//! * **Stopped** ([`Quiet::stopped`]): what is left of the answer is not
//!   played, and once the notice has come back ([`Quiet::given`]), what
//!   answers it is neither played nor shown, until all of it has come
//!   ([`Quiet::answer_done`]) or, if nothing answers, for [`REPLY_NS`].
//!
//! Either ends with the next turn, the user's own or one given for them:
//! what answers that is wanted again.

/// How long what is left of an answer typed over or stopped is not played
/// at most: Deepgram reports the turn that took its place at once.
pub const REPLACED_NS: u64 = 10_000_000_000;

/// How long the answer to a stop is awaited: a language model that says
/// something starts within this, and one that says nothing says nothing.
pub const REPLY_NS: u64 = 8_000_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum State {
    /// Everything is played and shown.
    #[default]
    Open,
    /// Typed over: until Deepgram takes the turn, or then.
    Replaced { until: u64 },
    /// Stopped, and the notice has not come back: until then at most.
    Stopped { until: u64 },
    /// The stop's notice came back: what answers it is held back, until
    /// then if nothing of it has come (`Some`), to its end otherwise.
    Answering { until: Option<u64> },
}

/// What is held back (see the module's documentation).
#[derive(Debug, Clone, Default)]
pub struct Quiet {
    state: State,
}

impl Quiet {
    /// The user typed over an answer still on its way.
    pub fn replaced(&mut self, now: u64) {
        if self.state == State::Open {
            self.state = State::Replaced { until: now + REPLACED_NS };
        }
    }

    /// The user stopped the agent, and Deepgram was given the notice.
    pub fn stopped(&mut self, now: u64) {
        self.state = State::Stopped { until: now + REPLACED_NS };
    }

    /// Deepgram reports that the user started speaking: `own` if that is a
    /// turn given ([`crate::given`]) rather than their voice.
    pub fn user_started(&mut self, own: bool) {
        match self.state {
            // Deepgram took the turn typed: what comes now answers it.
            State::Replaced { .. } => self.state = State::Open,
            // The user talks: what the agent says next is to them.
            State::Stopped { .. } | State::Answering { .. } if !own => self.state = State::Open,
            _ => {}
        }
    }

    /// A turn given came back at `now`: `stop` if it is the stop's notice.
    /// Any other is a new turn, whose answer is wanted.
    pub fn given(&mut self, stop: bool, now: u64) {
        self.state = match (stop, self.state) {
            (true, State::Stopped { .. }) => State::Answering { until: Some(now + REPLY_NS) },
            (true, state) => state,
            (false, _) => State::Open,
        };
    }

    /// The user's own words were heard: a new turn.
    pub fn user_said(&mut self) {
        self.state = State::Open;
    }

    /// The agent said a line: whether it is shown (and remembered).
    pub fn line(&mut self, now: u64) -> bool {
        self.expire(now);
        match &mut self.state {
            State::Answering { until } => {
                *until = None;
                false
            }
            // The answer typed over or stopped, as far as Deepgram had
            // come: it counts that as said.
            _ => true,
        }
    }

    /// The agent's voice came: whether it is played.
    pub fn voice(&mut self, now: u64) -> bool {
        self.expire(now);
        match &mut self.state {
            State::Open => true,
            State::Answering { until } => {
                *until = None;
                false
            }
            State::Replaced { .. } | State::Stopped { .. } => false,
        }
    }

    /// All of an answer has come (`AgentAudioDone`).
    pub fn answer_done(&mut self) {
        match self.state {
            // The answer that was on its way is over, or the one to the
            // stop is.
            State::Replaced { .. } | State::Answering { .. } => self.state = State::Open,
            // The answer stopped: the notice's is still to come.
            State::Stopped { .. } | State::Open => {}
        }
    }

    /// The conversation ended.
    pub fn clear(&mut self) {
        self.state = State::Open;
    }

    /// Whether the agent was stopped and nothing else has happened since:
    /// it waits for the user.
    pub fn waits(&mut self, now: u64) -> bool {
        self.expire(now);
        matches!(self.state, State::Stopped { .. } | State::Answering { .. })
    }

    fn expire(&mut self, now: u64) {
        let until = match self.state {
            State::Replaced { until } | State::Stopped { until } => Some(until),
            State::Answering { until } => until,
            State::Open => None,
        };
        if until.is_some_and(|until| now >= until) {
            self.state = State::Open;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A second (ns).
    const S: u64 = 1_000_000_000;

    #[test]
    fn nothing_is_held_back_unasked() {
        let mut q = Quiet::default();
        assert!(q.voice(0) && q.line(0) && !q.waits(0));
        q.user_started(false);
        q.user_said();
        q.answer_done();
        q.given(true, 0);
        assert!(q.voice(S) && q.line(S));
    }

    #[test]
    fn what_was_typed_over_is_not_played() {
        let mut q = Quiet::default();
        q.replaced(0);
        // What was on its way: shown as far as it came, not played.
        assert!(!q.voice(S / 10));
        assert!(q.line(S / 10));
        assert!(!q.waits(S / 10));
        // Deepgram takes the turn typed: its answer is played.
        q.user_started(true);
        assert!(q.voice(S));
        // Or the answer ended on its own before that ...
        q.replaced(2 * S);
        q.answer_done();
        assert!(q.voice(2 * S));
        // ... or Deepgram never said: not for ever.
        q.replaced(3 * S);
        assert!(!q.voice(4 * S));
        assert!(q.voice(3 * S + REPLACED_NS));
    }

    #[test]
    fn a_stop_holds_back_its_answer() {
        let mut q = Quiet::default();
        q.stopped(0);
        assert!(q.waits(0));
        // As Deepgram reports the notice: its start, the end of the answer
        // stopped (of which a last line may come), then its words.
        q.user_started(true);
        assert!(!q.voice(S / 10));
        assert!(q.line(S / 10));
        q.answer_done();
        assert!(!q.voice(S / 5));
        q.given(true, S / 5);
        // The language model answers all the same: neither played nor
        // shown, to its end, however long it is.
        assert!(!q.line(S));
        assert!(!q.voice(S));
        assert!(!q.voice(S + 2 * REPLY_NS));
        assert!(q.waits(S + 2 * REPLY_NS));
        q.answer_done();
        assert!(!q.waits(S + 2 * REPLY_NS));
        assert!(q.voice(S + 2 * REPLY_NS) && q.line(S + 2 * REPLY_NS));
    }

    #[test]
    fn a_stop_nothing_answers_ends_by_itself() {
        let mut q = Quiet::default();
        q.stopped(0);
        q.given(true, S);
        assert!(q.waits(S + REPLY_NS - 1));
        assert!(!q.waits(S + REPLY_NS));
        assert!(q.voice(S + REPLY_NS));
        // A notice that never came back does not hold the agent's voice.
        q.stopped(20 * S);
        assert!(!q.voice(21 * S));
        assert!(q.voice(20 * S + REPLACED_NS));
    }

    #[test]
    fn the_next_turn_is_answered_aloud() {
        // The user talks after stopping it.
        let mut q = Quiet::default();
        q.stopped(0);
        q.given(true, S);
        q.user_started(false);
        assert!(q.voice(2 * S) && q.line(2 * S));
        // They type: Deepgram reports the turn given, then answers it.
        q.stopped(10 * S);
        q.given(true, 10 * S);
        q.user_started(true);
        assert!(!q.voice(11 * S));
        q.given(false, 11 * S);
        assert!(q.voice(11 * S) && q.line(11 * S));
        // Their words alone do, should the start have been missed.
        q.stopped(20 * S);
        q.user_said();
        assert!(q.voice(20 * S));
        // A second stop while the first is answered starts over.
        q.stopped(30 * S);
        q.given(true, 30 * S);
        assert!(!q.line(31 * S));
        q.stopped(32 * S);
        q.answer_done();
        assert!(q.waits(33 * S));
        q.given(true, 33 * S);
        q.answer_done();
        assert!(!q.waits(33 * S));
        // The conversation's end ends it.
        q.stopped(40 * S);
        q.clear();
        assert!(q.voice(40 * S));
    }
}
