// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The keys the agent asks language model services with
//! ([`crate::think::Service`]), as they are kept, and which one counts.
//!
//! **The user's** is typed in Settings and kept in the agent's private
//! directory (`store.rs`).
//!
//! **The system's** came in the system image, for development and testing:
//! whoever built it named a file with a key (`cargo automation iso
//! --anthropic-key FILE`), so that the agent has it from the first start,
//! on a live system too, which keeps nothing typed in Settings. It is in
//! the image's private directory of the agent's ([`WITH_SYSTEM`]), which
//! the file system lets the agent alone into; but the image itself is not
//! encrypted, so whoever has it has the key. The build puts it there with
//! this module, as the agent looks for it.

use alloc::string::{String, ToString};

use crate::think::Service;

/// The agent's private directory in the system image, where the keys are
/// that came with the system.
pub const WITH_SYSTEM: &str = "/system/.private/agent";

/// A folder in it with a key that nobody made, for the tests: the agent
/// takes it for the one that came with the system when it is told to
/// (`agent.keys-in=tests`).
pub const TESTS: &str = "tests";
/// That key.
pub const TESTS_KEY: &str = "made-up-for-the-tests-0123";

/// The name of the file that holds a key for `service`, in the agent's
/// private directory and in the image's.
pub fn file(service: Service) -> &'static str {
    match service {
        Service::Anthropic => "anthropic-key",
        Service::OpenAi => "openai-key",
    }
}

/// Where the keys are that came with the system: in [`WITH_SYSTEM`], or, as
/// `agent.keys-in=` says, in a folder of it. `None` for a name that is not
/// one of a folder right in it.
pub fn folder(named: Option<&str>) -> Option<String> {
    let Some(name) = named else { return Some(WITH_SYSTEM.to_string()) };
    let plain = !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    plain.then(|| alloc::format!("{WITH_SYSTEM}/{name}"))
}

/// The key that a file's `text` holds for `service`, if it may be one: the
/// blanks and the line's end around it are not the key's.
pub fn read(service: Service, text: &str) -> Option<String> {
    let key = text.trim();
    service.valid_key(key).then(|| key.to_string())
}

/// The key that counts for `service`, of the file that Settings `stored`
/// and the one that `came` with the system: the stored one, which is the
/// user's last word, and says that there is to be none where it is empty.
/// Where nothing was stored, the system's.
pub fn counts(service: Service, stored: Option<&str>, came: Option<&str>) -> Option<String> {
    read(service, stored.or(came)?)
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/agent/keys/tests.rs"]
mod tests;
