// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The turns of a conversation with the language model: who said one
//! ([`Role`]), and what one the model is given as the user's is
//! ([`Kind`]).
//!
//! The model reads two things as the user's turn: what the user wrote or
//! said, and what the computer tells the agent ([`crate::notice`]). Only
//! the first shows that anyone is there: a notice the computer gave while
//! nobody was at it must not make the conversation the user's
//! ([`crate::tools::allowed_unattended`]), nor hold the screen's lock off
//! ([`crate::presence`]).

/// Who said something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    User,
    Assistant,
}

impl Role {
    /// The role as it is stored, and as language models name it.
    pub fn as_str(self) -> &'static str {
        match self {
            Role::User => "user",
            Role::Assistant => "assistant",
        }
    }

    /// The role a stored name names.
    pub fn parse(s: &str) -> Option<Role> {
        match s {
            "user" => Some(Role::User),
            "assistant" => Some(Role::Assistant),
            _ => None,
        }
    }
}

/// What a turn given to the model as the user's is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// What the user wrote or said: theirs.
    Users,
    /// A notice of the computer's.
    Notice,
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/agent/given/tests.rs"]
mod tests;
