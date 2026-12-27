// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Whether the user is there: what in a conversation the agent tells the
//! window system, which takes it as input (`display::user_active`), so
//! that a conversation held hands-free does not end with the screen
//! locking for want of input.
//!
//! * **What counts**, in a conversation the user asked for (a click on the
//!   agent, Super+Space, its name): the user starting to speak, the
//!   words heard of them when they stop, and the agent's voice while it
//!   plays (an answer read out at length).
//! * **What does not:** whatever the agent hears while it only listens for
//!   its name, its name included, and anything in a conversation that a
//!   notice started (a reminder that came due), whoever then speaks in it.
//!   Talk near an unattended computer (a television, people in the room)
//!   reaches the microphone all day: if it counted, the computer would not
//!   lock while anyone talked near it. Nor does what the language model
//!   is given as the user's turn without their voice (the computer's
//!   notices): only what was heard of them counts.
//! * **A conversation the user asked for is theirs**, as a film they play
//!   is: talk in it holds the lock off until it ends, with a goodbye or
//!   after a quiet spell.
//!
//! The window system is told soon after what showed the user, and at most
//! every [`REPORT_NS`].

/// How often the window system is told at most (ns): often enough against
/// the shortest time the screen waits for input (a minute), and seldom
/// enough to cost nothing.
pub const REPORT_NS: u64 = 5_000_000_000;

/// What a conversation has shown of the user (see the module's comment).
#[derive(Debug, Clone, Default)]
pub struct Presence {
    /// The user asked for the conversation: only then does it count.
    asked: bool,
    /// The user began to speak, and what they said has not come yet.
    speaking: bool,
    /// Something showed the user since the window system was last told ...
    seen: bool,
    /// ... then.
    told: Option<u64>,
}

impl Presence {
    /// A conversation's: `asked` if the user asked for it, rather than a
    /// notice starting it.
    pub fn new(asked: bool) -> Presence {
        Presence { asked, ..Presence::default() }
    }

    /// The user asked for the conversation as it went on (a click on the
    /// agent while it told a reminder): it counts from now on.
    pub fn ask(&mut self) {
        self.asked = true;
    }

    /// The user began to speak.
    pub fn started(&mut self) {
        self.speaking = true;
        self.seen |= self.asked;
    }

    /// What the user said has come, as they stop: it counts where they
    /// were heard to begin.
    pub fn said(&mut self) {
        if core::mem::take(&mut self.speaking) {
            self.seen |= self.asked;
        }
    }

    /// Whether to tell the window system at `now` that the user is there,
    /// `voice` saying whether the agent's voice plays; if so, it is taken
    /// as told.
    pub fn tell(&mut self, now: u64, voice: bool) -> bool {
        self.seen |= voice && self.asked;
        if !self.seen || self.told.is_some_and(|t| now.saturating_sub(t) < REPORT_NS) {
            return false;
        }
        self.seen = false;
        self.told = Some(now);
        true
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/agent/presence/tests.rs"]
mod tests;
