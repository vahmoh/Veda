// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `agent::keys`.

use super::*;

const TYPED: &str = "sk-typed-in-settings-0123456789";
const CAME: &str = "sk-came-with-the-system-0123456789";

#[test]
fn the_users_key_counts_before_the_systems() {
    for service in Service::ALL {
        let key = |stored, came| counts(service, stored, came);
        assert_eq!(key(None, None), None);
        assert_eq!(key(Some(TYPED), None).as_deref(), Some(TYPED));
        // On its first start, and at every start of a live system.
        assert_eq!(key(None, Some(CAME)).as_deref(), Some(CAME));
        assert_eq!(key(Some(TYPED), Some(CAME)).as_deref(), Some(TYPED));
    }
}

/// Whoever removes the key in Settings has removed it, though the image
/// has it still: what is stored then is an empty file.
#[test]
fn a_key_that_was_removed_does_not_come_back() {
    for stored in ["", "\n", "too short"] {
        assert_eq!(counts(Service::Anthropic, Some(stored), Some(CAME)), None, "{stored:?}");
    }
}

#[test]
fn a_file_holds_a_key_as_editors_and_shells_write_it() {
    let service = Service::Anthropic;
    for text in [CAME.to_string(), alloc::format!("{CAME}\n"), alloc::format!("  {CAME}\r\n\n")] {
        assert_eq!(read(service, &text).as_deref(), Some(CAME), "{text:?}");
    }
    let assigned = alloc::format!("ANTHROPIC_API_KEY = {CAME}");
    let two = alloc::format!("{CAME}\n{TYPED}\n");
    for text in ["", "\n", "short", "sk-with a blank in it 0123456789", &assigned, &two, &"x".repeat(257)] {
        assert_eq!(read(service, text), None, "{text:?}");
    }
    assert_eq!(read(service, TESTS_KEY).as_deref(), Some(TESTS_KEY));
}

#[test]
fn each_service_has_a_file_of_its_own() {
    assert_eq!(Service::ALL.map(file), ["anthropic-key", "openai-key"]);
}

/// A test names a folder in the agent's own, and nothing outside it.
#[test]
fn the_systems_keys_are_in_the_agents_private_directory() {
    assert_eq!(folder(None).as_deref(), Some("/system/.private/agent"));
    assert_eq!(folder(Some(TESTS)).as_deref(), Some("/system/.private/agent/tests"));
    for named in ["", ".", "..", "../compute", "/home/user", "tests/", "a b"] {
        assert_eq!(folder(Some(named)), None, "{named:?}");
    }
}
