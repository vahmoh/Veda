// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the desktop shell decides, apart from how it draws and whom it
//! talks to (the program, `main.rs`), so that it can be tested on the
//! host.
//!
//! The shell shows the computer in one of two modes (`proto::shell::Mode`):
//! the traditional desktop, which the program's modules draw as they
//! always did, and Agentic Mode, whose workspace is made of what
//! [`agentic`] decides:
//!
//! * [`agentic::thread`]: the conversation with the agent as the workspace
//!   shows it, from what the agent service tells: what was said, and each
//!   thing the agent did about it.
//! * [`agentic::layout`]: where everything goes on a screen of any size,
//!   from the calm centred screen of a quiet moment to the conversation
//!   beside a stage of applications at work.
//! * [`agentic::staging`]: what becomes of the user's windows as the mode
//!   comes and goes: which wait, which take the stage, and how they return
//!   to the desktop as they were.
//! * [`agentic::greeting`]: the words of a quiet workspace.
//! * [`agentic::prefs`]: the mode and the choices kept for each account.

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod agentic;
