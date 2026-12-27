// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Who may do what, as the registry identifies the caller.

use proto::accounts::FIRST_UID;
use proto::init::ClientIdentity;

/// The applications that change the system for a person: the Terminal
/// (whose programs speak for it) and Settings.
const MANAGERS: [&str; 2] = ["terminal", "settings"];

/// Whether `who` may fetch the driver and remove it: the programs the
/// kernel command line asks for, and the Terminal and Settings in an
/// administrator's session, the driver being every account's. Agreeing to
/// NVIDIA's licence is that person's act.
pub fn manages(who: &ClientIdentity) -> bool {
    who.requested || (who.app && !who.service && who.admin && MANAGERS.contains(&who.name.as_str()))
}

/// Whether `who` may run programs on the cards: a program of an account
/// that is signed in, which has a home for the program to run in. The
/// system's own services have none, and ask for nothing here.
pub fn runs(who: &ClientIdentity) -> bool {
    !who.service && who.uid >= FIRST_UID && who.home.starts_with("/home/")
}

/// Whether `who` is the service whose engine runs on the cards for every
/// account: the models service, and no program that calls itself that.
pub fn engine(who: &ClientIdentity) -> bool {
    who.service && !who.app && who.name == proto::compute::ENGINE_SERVICE
}

/// Whether `who` may stop the GPU VM, ending every program on it: whoever
/// manages the driver, and an account whose programs are the only ones
/// running (`others`: some run that are not its own).
pub fn stops(who: &ClientIdentity, others: bool) -> bool {
    manages(who) || (runs(who) && !others)
}

/// Whether a program's name, arguments, environment and directory are
/// within what one message carries to the GPU VM, and name a program at
/// all.
pub fn fits(file: &str, arguments: &[String], environment: &[(String, String)], directory: &str) -> bool {
    use proto::compute::{MAX_ARGUMENT_BYTES, MAX_ARGUMENTS};
    let bytes = file.len()
        + directory.len()
        + arguments.iter().map(String::len).sum::<usize>()
        + environment.iter().map(|(name, value)| name.len() + value.len()).sum::<usize>();
    !file.is_empty()
        && arguments.len() <= MAX_ARGUMENTS
        && environment.len() <= MAX_ARGUMENTS
        && bytes <= MAX_ARGUMENT_BYTES
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/compute/policy/tests.rs"]
mod tests;
