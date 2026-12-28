// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `linux_compatibility::proc`.

use super::*;

#[test]
fn strips_whole_names() {
    assert_eq!(strip("/proc/self/maps", "/proc"), Some("/self/maps"));
    assert_eq!(strip("/proc", "/proc"), Some(""));
    assert_eq!(strip("/processes", "/proc"), None);
}

#[test]
fn short_names_as_the_kernel_cuts_them() {
    assert_eq!(comm("/usr/bin/a-very-long-program-name"), "a-very-long-pro");
    assert_eq!(comm("/bin/ls"), "ls");
}
