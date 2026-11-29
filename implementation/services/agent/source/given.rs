// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The turns the agent gives Deepgram as the user's (`InjectUserMessage`):
//! what the user typed, what was said with the agent's name, the
//! computer's notices ([`crate::notice`]).
//!
//! Deepgram takes such a turn as it takes one it heard, and reports it the
//! same way: the user "started speaking" (`UserStartedSpeaking`), which
//! drops the answer it was giving and the calls it waited for, then the
//! turn's words (`ConversationText`). Neither shows that anyone is there:
//! a notice the computer gave while nobody was at it must not make the
//! conversation the user's ([`crate::tools::allowed_unattended`]), nor
//! hold the screen's lock off ([`crate::presence`]). [`Given`] remembers
//! what was given and has not come back, and says of each report whether
//! it is one of those or the user's own voice.

use alloc::collections::VecDeque;
use alloc::string::String;

/// How long a turn given is awaited: Deepgram reports it at once, so one
/// not reported by then never will be.
pub const WAIT_NS: u64 = 15_000_000_000;

/// How many are awaited at most (the oldest go first).
const MAX: usize = 16;

/// What a turn given is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// What the user typed, or said with the agent's name: theirs.
    Users,
    /// A notice of the computer's.
    Notice,
    /// The notice that the user stopped the agent ([`crate::quiet`]).
    Stop,
}

/// A turn given, awaited.
#[derive(Debug, Clone)]
struct Turn {
    text: String,
    kind: Kind,
    at: u64,
}

/// The turns given to Deepgram that it has not reported yet (see the
/// module's documentation).
#[derive(Debug, Clone, Default)]
pub struct Given {
    turns: VecDeque<Turn>,
    /// How many of them Deepgram has reported the start of.
    started: usize,
}

impl Given {
    /// `text` was given as the user's turn at `now`.
    pub fn gave(&mut self, text: &str, kind: Kind, now: u64) {
        self.expire(now);
        if self.turns.len() == MAX {
            self.turns.pop_front();
            self.started = self.started.saturating_sub(1);
        }
        self.turns.push_back(Turn { text: text.trim().into(), kind, at: now });
    }

    /// Deepgram reports that the user started speaking: whether that is a
    /// turn given, rather than the user's voice.
    pub fn started(&mut self, now: u64) -> bool {
        self.expire(now);
        if self.started < self.turns.len() {
            self.started += 1;
            return true;
        }
        false
    }

    /// Deepgram reports `text` as the user's turn: what it is if it was
    /// given, and none if Deepgram heard it. A turn given comes back once.
    pub fn said(&mut self, text: &str, now: u64) -> Option<Kind> {
        self.expire(now);
        let i = self.turns.iter().position(|t| t.text == text.trim())?;
        let turn = self.turns.remove(i)?;
        self.started = self.started.saturating_sub(1);
        Some(turn.kind)
    }

    /// Whether a turn given is still awaited.
    pub fn awaited(&self) -> bool {
        !self.turns.is_empty()
    }

    fn expire(&mut self, now: u64) {
        while self.turns.front().is_some_and(|t| now.saturating_sub(t.at) > WAIT_NS) {
            self.turns.pop_front();
            self.started = self.started.saturating_sub(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A second (ns).
    const S: u64 = 1_000_000_000;

    #[test]
    fn a_turn_given_is_not_the_users_voice() {
        let mut g = Given::default();
        // Nothing given: what Deepgram hears is the user.
        assert!(!g.started(0));
        assert_eq!(g.said("Hello there.", 0), None);
        // A notice: Deepgram reports its start and its words, once each.
        g.gave("[System] A timer is due now.", Kind::Notice, S);
        assert!(g.awaited());
        assert!(g.started(S));
        assert_eq!(g.said("[System] A timer is due now.", S), Some(Kind::Notice));
        assert!(!g.awaited());
        // Reported again (Deepgram's history): not given a second time.
        assert_eq!(g.said("[System] A timer is due now.", S), None);
        // The user then speaks.
        assert!(!g.started(2 * S));
        assert_eq!(g.said("Thanks.", 3 * S), None);
    }

    #[test]
    fn the_users_voice_beside_a_turn_given_is_heard() {
        let mut g = Given::default();
        g.gave("What is six times seven?", Kind::Users, 0);
        // Two starts for one turn given: one of them is the user's voice,
        // whichever came first.
        assert!(g.started(0));
        assert!(!g.started(0));
        assert_eq!(g.said("What is six times seven?", S), Some(Kind::Users));
        assert_eq!(g.said("And divided by two?", 2 * S), None);
        // Each of several is awaited, in any order, by what it said.
        g.gave("one", Kind::Users, 3 * S);
        g.gave("[System] stop", Kind::Stop, 3 * S);
        assert!(g.started(3 * S) && g.started(3 * S) && !g.started(3 * S));
        assert_eq!(g.said(" [System] stop ", 3 * S), Some(Kind::Stop));
        assert_eq!(g.said("one", 3 * S), Some(Kind::Users));
        assert!(!g.started(3 * S));
    }

    #[test]
    fn a_turn_never_reported_is_not_awaited_for_ever() {
        let mut g = Given::default();
        g.gave("[System] lost on the way", Kind::Notice, 0);
        // Long after, the user speaks: it is them.
        assert!(!g.started(WAIT_NS + S));
        assert!(!g.awaited());
        assert_eq!(g.said("[System] lost on the way", WAIT_NS + S), None);
        // Only so many are awaited.
        for i in 0..(MAX as u64 + 4) {
            g.gave(&alloc::format!("turn {i}"), Kind::Users, WAIT_NS + 2 * S);
        }
        assert_eq!(g.said("turn 0", WAIT_NS + 2 * S), None);
        assert_eq!(g.said("turn 19", WAIT_NS + 2 * S), Some(Kind::Users));
    }
}
