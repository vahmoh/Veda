// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `terminal::permissions`.

use super::*;

/// What `text` makes of a file's `mode`.
fn file(text: &str, mode: u32) -> u32 {
    Change::parse(text).unwrap_or_else(|| panic!("{text}")).apply(mode, false)
}

fn folder(text: &str, mode: u32) -> u32 {
    Change::parse(text).unwrap_or_else(|| panic!("{text}")).apply(mode, true)
}

#[test]
fn numbers_are_octal() {
    assert_eq!(file("755", 0o600), 0o755);
    assert_eq!(file("0644", 0o777), 0o644);
    assert_eq!(file("4755", 0), 0o4755);
    assert_eq!(file("0", 0o777), 0);
    assert_eq!(folder("700", 0o2755), 0o700);
}

#[test]
fn letters_say_what_changes_and_for_whom() {
    for (text, before, after) in [
        ("u+x", 0o644, 0o744),
        ("go-w", 0o666, 0o644),
        ("a=r", 0o755, 0o444),
        ("ug=rw,o=", 0o755, 0o660),
        ("u=rwx,go=rx", 0, 0o755),
        ("u+r-w+x", 0o200, 0o500),
        ("ugo+rwx", 0, 0o777),
        ("o=", 0o777, 0o770),
        ("g+s", 0o755, 0o2755),
        ("u+s,o+t", 0o755, 0o5755),
        ("a-s", 0o6755, 0o755),
        ("+t", 0o777, 0o1777),
        // Only others' bits have the sticky one, and only the owner's
        // and the group's the other two.
        ("u+t", 0o755, 0o755),
        ("o+s", 0o755, 0o755),
        // Setting somebody's bits takes their special one too.
        ("u=rwx", 0o6755, 0o2755),
        // As somebody else has it.
        ("g=u", 0o640, 0o660),
        ("o+g", 0o750, 0o755),
        ("u-o", 0o775, 0o275),
        ("go=u,go-w", 0o700, 0o755),
    ] {
        assert_eq!(file(text, before), after, "{text} of {before:o}");
    }
}

#[test]
fn a_change_for_nobody_named_lets_nobody_else_write() {
    for (text, before, after) in [
        ("+x", 0o644, 0o755),
        ("-x", 0o755, 0o644),
        ("+w", 0o444, 0o644),
        ("-w", 0o666, 0o444),
        ("=rw", 0o777, 0o644),
        ("=", 0o777, 0),
        ("a+w", 0o444, 0o666),
    ] {
        assert_eq!(file(text, before), after, "{text} of {before:o}");
    }
}

#[test]
fn a_capital_x_is_for_folders_and_programs() {
    assert_eq!(file("a+X", 0o644), 0o644);
    assert_eq!(file("a+X", 0o744), 0o755);
    assert_eq!(folder("a+X", 0o644), 0o755);
    assert_eq!(folder("go=rX", 0o700), 0o755);
    assert_eq!(file("go=rX", 0o600), 0o644);
}

#[test]
fn anything_else_is_refused() {
    for text in [
        "",
        "x",
        "8",
        "799",
        "10000",
        "77777777777777777777",
        "0x1",
        "7 5 5",
        "755,+x",
        "u",
        "u+q",
        "q+x",
        "u+ug",
        "+ x",
        "+x,",
        ",+x",
        "u+x,,g+x",
        "é+x",
        "u+é",
    ] {
        assert_eq!(Change::parse(text), None, "{text:?}");
    }
}

#[test]
fn bits_read_as_ls_writes_them() {
    for (mode, text) in [
        (0o755, "rwxr-xr-x"),
        (0o644, "rw-r--r--"),
        (0o000, "---------"),
        (0o777, "rwxrwxrwx"),
        (0o4755, "rwsr-xr-x"),
        (0o2755, "rwxr-sr-x"),
        (0o1777, "rwxrwxrwt"),
        (0o7000, "--S--S--T"),
        // A type's bits above them make no difference.
        (0o100_640, "rw-r-----"),
    ] {
        assert_eq!(letters(mode), text);
    }
}
