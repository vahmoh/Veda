// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The logic of the voice agent that lives in Veda.
//!
//! The agent's program (`main.rs`) does the I/O — audio, the network,
//! talking to applications — and uses this library for everything that can
//! be decided without it, so that it can be tested on the host:
//!
//! * [`deepgram`]: the Deepgram Voice Agent protocol (the `Settings`
//!   message, server messages, client messages), streaming speech-to-text
//!   for hearing the agent's name, and the REST catalogs.
//! * [`tools`]: the functions the language model may call, their JSON
//!   schemas and how much each can affect the user ([`tools::Risk`]), and
//!   what applications say they offer, made safe to use.
//! * [`files`]: where the agent's file actions may act (never in a private
//!   directory).
//! * [`prompt`]: the agent's character and instructions, and the
//!   catalogue of applications.
//! * [`notice`]: what the computer tells the agent in a conversation, with
//!   what came from elsewhere as data.
//! * [`memory`]: what the agent remembers about the user.
//! * [`config`]: the agent's settings.
//! * [`policy`]: which actions need the user's approval, and the actions
//!   the user always allows.
//! * [`background`]: where an application's action runs (in the
//!   background, or in front for the user to see), and when the agent is
//!   done with the applications it started in the background.
//! * [`wake`]: recognising the agent's name in what it hears, and the
//!   budget of recognition.
//! * [`gate`]: keeping the agent from hearing its own voice.
//! * [`presence`]: what in a conversation tells the window system that the
//!   user is there, so that the screen does not lock while they talk.
//! * [`activity`]: each function the language model calls, in plain words,
//!   and [`feed`]: the conversation as the interface is told it, what was
//!   said and what was done, which the shell's Agentic Mode shows.
//! * [`turn`]: when someone the agent hears with the listener on this
//!   computer has finished speaking, and [`sentences`]: its answer cut
//!   into sentences for the voice on this computer, as it is written.
//! * [`given`]: the turns the agent gives Deepgram as the user's (what was
//!   typed, the computer's notices), told apart from the user's voice as
//!   Deepgram reports them, and [`quiet`]: what of the agent is held back
//!   once the user stopped it or typed over it.

#![no_std]

extern crate alloc;

pub mod activity;
pub mod background;
pub mod config;
pub mod deepgram;
pub mod feed;
pub mod files;
pub mod gate;
pub mod given;
pub mod local;
pub mod memory;
pub mod notice;
pub mod policy;
pub mod presence;
pub mod prompt;
pub mod quiet;
pub mod said;
pub mod sentences;
pub mod think;
pub mod tools;
pub mod turn;
pub mod wake;

#[cfg(test)]
extern crate std;
