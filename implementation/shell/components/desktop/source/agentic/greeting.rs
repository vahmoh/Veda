// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The words of a quiet workspace: how it greets whoever is signed in, and
//! a few things one might ask, for someone who does not know where to
//! start. They are the shell's own words, the same for everyone: what is
//! said after them is the agent's. So is how a timer counts down on the
//! shelf.

use alloc::format;
use alloc::string::String;

/// The greeting at `hour` (0 to 23, local time) for the account whose full
/// name is `name` (none signed in: no name).
pub fn greeting(hour: u32, name: Option<&str>) -> String {
    let part = match hour {
        5..=11 => "Good morning",
        12..=17 => "Good afternoon",
        18..=22 => "Good evening",
        _ => "Hello",
    };
    match name.map(first_name).filter(|n| !n.is_empty()) {
        Some(n) => format!("{part}, {n}."),
        None => format!("{part}."),
    }
}

/// The name people are called by: the first word of their full name.
pub fn first_name(full: &str) -> &str {
    full.split_whitespace().next().unwrap_or("")
}

/// Things one might ask, shown under the field of a quiet workspace: each
/// is said to the agent as it reads when it is chosen.
pub const SUGGESTIONS: [&str; 4] = ["What can you do?", "Play some music", "Show me my photos", "Write a note for me"];

/// The line under the greeting while the voice and the listener are not
/// on this computer: the agent answers what is written, and does not
/// listen. It says nothing of where the language model is, which may be
/// a service's.
pub const WRITTEN: &str = "Just start typing: it has no voice here, and answers in writing.";

/// Under the agent's ring on the desktop then: why it neither listens nor
/// speaks, and what there is to do about it. `offered` says whether the
/// voice and the listener can be fetched (`AgentStatus::voice_offered`).
pub fn voiceless(offered: bool) -> &'static str {
    if offered {
        "To talk with me, fetch my voice in Settings."
    } else {
        "This system was built without a voice for me."
    }
}

/// That line while the model is being loaded and reads the agent's
/// instructions ahead (`AgentStatus::preparing`): what is written now
/// waits for it, which on the processors can be minutes.
pub const PREPARING: &str = "Just start typing: the model on this computer is getting ready.";

/// The line under the greeting: how to begin. `name` is what the agent is
/// called, and `listens` whether it answers to it.
pub fn invitation(name: &str, listens: bool) -> String {
    if listens {
        format!("Say \u{201c}{name}\u{201d}, or just start typing.")
    } else {
        String::from("Just start typing.")
    }
}

/// How long until a timer is due, as a clock counts it down: "19:58",
/// "1:04:10".
pub fn countdown(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

#[cfg(test)]
#[path = "../../../../../../verification/unit/shell/components/desktop/agentic/greeting/tests.rs"]
mod tests;
