// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The logic of the voice agent that lives in Veda.
//!
//! The agent's program (`main.rs`) does the I/O — audio, the network,
//! talking to applications — and uses this library for everything that can
//! be decided without it, so that it can be tested on the host:
//!
//! * [`local`]: a conversation with a language model on this computer, as
//!   the agent keeps it, and [`think`]: the same conversation as a
//!   service's model is given it.
//! * [`sight`]: a picture as a model that sees is shown it.
//! * [`tools`]: the functions the language model may call, their JSON
//!   schemas and how much each can affect the user ([`tools::Risk`]), and
//!   what applications say they offer, made safe to use.
//! * [`files`]: where the agent's file actions may act (never in a private
//!   directory), and [`tasks`]: which program a call to end one means.
//! * [`prompt`]: the agent's character and instructions, and the
//!   catalogue of applications.
//! * [`notice`]: what the computer tells the agent in a conversation, with
//!   what came from elsewhere as data.
//! * [`memory`]: what the agent remembers about the user.
//! * [`config`]: the agent's settings, and [`keys`]: the keys for the
//!   language model services, those that came with the system too.
//! * [`policy`]: which actions need the user's approval, and the actions
//!   the user always allows.
//! * [`background`]: where an application's action runs (in the
//!   background, or in front for the user to see), and when the agent is
//!   done with the applications it started in the background.
//! * [`wake`]: recognising the agent's name in what it hears, and the
//!   budget of recognition.
//! * [`gate`]: telling someone who speaks from the computer's own sound,
//!   the agent's voice first of all, and [`meant`]: what they mean who speak
//!   while the agent does.
//! * [`presence`]: what in a conversation tells the window system that the
//!   user is there, so that the screen does not lock while they talk.
//! * [`activity`]: each function the language model calls, in plain words,
//!   and [`feed`]: the conversation as the interface is told it, what was
//!   said and what was done, which the shell's Agentic Mode shows.
//! * [`turn`]: when someone the agent hears with the listener on this
//!   computer has finished speaking, [`sentences`]: its answer cut into
//!   sentences for the voice on this computer, as it is written, and
//!   [`gap`]: where that voice goes on after it paused.
//! * [`given`]: who said a turn of the conversation, and whether one the
//!   model is given as the user's is theirs or a notice of the computer's.

#![no_std]

extern crate alloc;

pub mod activity;
pub mod background;
pub mod config;
pub mod feed;
pub mod files;
pub mod gap;
pub mod gate;
pub mod given;
pub mod keys;
pub mod local;
pub mod meant;
pub mod memory;
pub mod notice;
pub mod policy;
pub mod presence;
pub mod prompt;
pub mod said;
pub mod sentences;
pub mod sight;
pub mod tasks;
pub mod think;
pub mod tools;
pub mod turn;
pub mod wake;

#[cfg(test)]
extern crate std;
