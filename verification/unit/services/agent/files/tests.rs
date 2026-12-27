// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `agent::files`.

use super::*;

#[test]
fn a_file_is_text_if_its_start_is() {
    let text = "caf\u{e9}".as_bytes();
    assert_eq!(text_of(text, true), Some("caf\u{e9}"));
    assert_eq!(text_of(&text[..4], false), Some("caf"));
    // One that ends there has no more of its last character to come.
    assert_eq!(text_of(&text[..4], true), None);
    assert_eq!(text_of(b"\x89PNG", false), None);
    assert_eq!(text_of(b"", true), Some(""));
}

/// A move out of the home folder is a deletion at the next restart,
/// which nothing asks about: refused, in every form it is asked in.
#[test]
fn nothing_is_moved_out_of_the_home_folder() {
    let dir = |p: &str| p == "/tmp" || p == "/tmp/d" || p == "/home/user/Pictures";
    for (op, to) in [("move", "/tmp/d"), ("move", "/tmp/x"), ("rename", "/tmp/x"), ("rename", "~/../../tmp/x")] {
        let e = destination(op, "/home/user/Documents", to, &dir).unwrap_err();
        assert!(e.contains("copy it instead"), "{op} {to}: {e}");
    }
    assert_eq!(destination("copy", "/home/user/a.txt", "/tmp/d", &dir).unwrap(), "/tmp/d/a.txt");
    assert_eq!(destination("move", "/home/user/a.txt", "~/Pictures", &dir).unwrap(), "/home/user/Pictures/a.txt");
    assert_eq!(destination("move", "/tmp/a.txt", "/tmp/d", &dir).unwrap(), "/tmp/d/a.txt");
    assert_eq!(destination("move", "/tmp/a.txt", "~/Pictures", &dir).unwrap(), "/home/user/Pictures/a.txt");
    assert_eq!(destination("rename", "/home/user/a.txt", "b.txt", &dir).unwrap(), "/home/user/b.txt");
}

#[test]
fn private_directories_are_out_of_reach() {
    assert_eq!(resolve("~/Documents/a.txt").unwrap(), "/home/user/Documents/a.txt");
    assert_eq!(resolve("Documents").unwrap(), "/home/user/Documents");
    for p in [
        "/home/.private",
        "/home/.private/agent/permissions.json",
        "~/../.private/agent",
        "/home/user/../.private/agent/config.json",
        "../.private",
        "/system/.private/agent/anthropic-key",
        "/system/apps/../.private",
        "/tmp/.private/compute/driver/record",
    ] {
        assert!(resolve(p).is_err(), "{p}");
    }
    assert!(writable("/tmp/x").is_ok() && writable("~/x").is_ok());
    assert!(writable("/system/apps/x").is_err() && writable("/home").is_err() && writable("/").is_err());
}

#[test]
fn destinations_are_worked_out_as_they_are_done() {
    let dirs = |p: &str| p == "/home/user/Documents" || p == "/home" || p == "/home/.private";
    let d = |op, from, to| destination(op, from, to, &dirs);
    // A bare name renames in place; a folder receives the item.
    assert_eq!(d("rename", "/home/user/Pictures/a.png", "b.png").unwrap(), "/home/user/Pictures/b.png");
    assert_eq!(d("move", "/home/user/a.txt", "~/Documents").unwrap(), "/home/user/Documents/a.txt");
    assert_eq!(d("rename", "/home/user/a.txt", "Documents/b.txt").unwrap(), "/home/user/Documents/b.txt");
    assert_eq!(d("copy", "/home/user/a.txt", "/tmp/c.txt").unwrap(), "/tmp/c.txt");
    // Nothing reaches a private directory, however it is named.
    assert!(d("rename", "/home/agent", ".private").is_err());
    assert!(d("move", "/home/user/x.json", "/home/.private/agent/permissions.json").is_err());
    assert!(d("move", "/home/user/permissions.json", "~/../.private/agent").is_err());
    assert!(d("rename", "/home/user/a", "..").is_err());
    assert!(d("rename", "/home/user/a", "  ").is_err());
    // Out of the home folder only to /tmp.
    assert!(d("move", "/home/user/a", "/system/a").is_err());
}

#[test]
fn restores_only_into_the_home_folder() {
    assert_eq!(restore_target("/home/user/Documents/Notes.txt").unwrap(), "/home/user/Documents/Notes.txt");
    for origin in [
        "/home/.private/agent/permissions.json",
        "/home/user/../.private/agent/timers.json",
        "/home/.private/agent/config.json",
        "/tmp/x",
        "/system/x",
        "/home/user",
        "relative/path",
        "",
    ] {
        assert!(restore_target(origin).is_err(), "{origin}");
    }
}
