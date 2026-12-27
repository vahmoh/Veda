// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Who may do what, as the registry identifies the caller.

use proto::accounts::FIRST_UID;
use proto::init::ClientIdentity;

/// The applications that change the system for a person: the Terminal
/// (whose programs speak for it) and Settings.
const MANAGERS: [&str; 2] = ["terminal", "settings"];

/// The service that talks with a model for whoever is signed in.
const AGENT: &str = "agent";

/// Whether `who` may fetch models and remove them: the programs the
/// kernel command line asks for, and the Terminal and Settings in an
/// administrator's session, the models being every account's and each of
/// them gigabytes of the computer's disk or memory.
pub fn manages(who: &ClientIdentity) -> bool {
    who.requested || (who.app && !who.service && who.admin && MANAGERS.contains(&who.name.as_str()))
}

/// Whether `who` may talk with a model, and have one loaded or the
/// engine stopped: the agent, which does for the person signed in; the
/// Terminal of an account that is signed in (the `model` command); and
/// whoever manages the models. An application does not: a model answers
/// one conversation at a time, and takes the computer's memory and its
/// processors or its card while it does, which is the agent's to spend
/// for the person and not any program's.
pub fn talks(who: &ClientIdentity) -> bool {
    let agent = who.service && who.name == AGENT;
    let terminal = who.app && !who.service && who.name == "terminal" && who.uid >= FIRST_UID;
    agent || terminal || manages(who)
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/models/policy/tests.rs"]
mod tests;
