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
pub const WRITTEN: &str = "Just start typing: it answers in writing.";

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
mod tests {
    use super::*;

    #[test]
    fn a_timer_counts_down_like_a_clock() {
        assert_eq!(countdown(1198), "19:58");
        assert_eq!(countdown(59), "0:59");
        assert_eq!(countdown(0), "0:00");
        assert_eq!(countdown(3850), "1:04:10");
    }

    #[test]
    fn greets_by_the_time_of_day_and_the_first_name() {
        assert_eq!(greeting(7, Some("Ada Lovelace")), "Good morning, Ada.");
        assert_eq!(greeting(13, Some("  Ada  ")), "Good afternoon, Ada.");
        assert_eq!(greeting(20, None), "Good evening.");
        assert_eq!(greeting(2, Some("")), "Hello.");
        assert_eq!(greeting(23, Some("Ada")), "Hello, Ada.");
        assert_eq!(first_name("Grace Brewster Hopper"), "Grace");
    }

    #[test]
    fn says_how_to_begin() {
        assert_eq!(invitation("Veda", true), "Say \u{201c}Veda\u{201d}, or just start typing.");
        assert_eq!(invitation("Veda", false), "Just start typing.");
        // In writing, the model may be a service's: the line does not say
        // that it is on this computer.
        assert!(WRITTEN.starts_with("Just start typing") && !WRITTEN.contains("this computer"));
        assert!(SUGGESTIONS.iter().all(|s| !s.is_empty() && s.len() < 40));
    }
}
