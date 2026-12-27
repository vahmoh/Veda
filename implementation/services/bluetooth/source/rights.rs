// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Who may do what, by the registry's identity of each connection
//! (`proto::bluetooth`'s module docs say it for the protocol).

use proto::init::ClientIdentity;

/// What a client may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rights {
    /// Switch Bluetooth, look for devices, pair, connect, disconnect and
    /// forget them: the desktop shell, the agent, Settings and the
    /// Terminal.
    pub change: bool,
    /// Answer pairing's prompts, make the computer visible and rename it:
    /// Settings and the Terminal, where the user is, and never the agent.
    pub answer: bool,
    /// See addresses and diagnostics: Settings and the Terminal.
    pub inspect: bool,
    /// A system service (it may take what is kept for them).
    pub service: bool,
}

impl Rights {
    pub fn of(who: &ClientIdentity) -> Rights {
        let system = who.service && matches!(who.name.as_str(), "shell" | "agent");
        let tools = who.app && matches!(who.name.as_str(), "settings" | "terminal");
        Rights { change: system || tools, answer: tools, inspect: tools, service: who.service }
    }
}

/// Whether one more of a shared resource (`used` of `max`) may go to a
/// client: system services may take the last `reserved`, others not.
pub fn room(service: bool, used: usize, max: usize, reserved: usize) -> bool {
    used < if service { max } else { max.saturating_sub(reserved) }
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/bluetooth/rights/tests.rs"]
mod tests;
