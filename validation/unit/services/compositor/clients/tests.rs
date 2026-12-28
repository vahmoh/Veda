// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `compositor::clients`.

use super::*;

fn who(name: &str, service: bool, koid: u64) -> Identity {
    Identity { koid, name: name.into(), service }
}

#[test]
fn only_system_services_have_their_roles() {
    assert_eq!(who("shell", true, 5).role(), Role::Shell);
    assert_eq!(who("agent", true, 6).role(), Role::Agent);
    assert_eq!(who("lock", true, 9).role(), Role::Lock);
    assert_eq!(who("screensaver", true, 11).role(), Role::Saver);
    // An application of the same name is an application.
    assert_eq!(who("shell", false, 7).role(), Role::App);
    assert_eq!(who("lock", false, 10).role(), Role::App);
    assert_eq!(who("screensaver", false, 12).role(), Role::App);
    assert_eq!(who("files", false, 8).role(), Role::App);
}

#[test]
fn unknown_processes_are_nobody_else() {
    assert!(who("a", false, 5).same_process(&who("a", false, 5)));
    assert!(!who("a", false, 5).same_process(&who("a", false, 6)));
    assert!(!who("a", false, 0).same_process(&who("a", false, 0)));
}
