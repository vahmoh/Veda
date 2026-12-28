// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `agent::said`.

use super::*;
use std::format;

#[test]
fn the_log_has_sizes_until_asked_for_words() {
    // One test, as the switch is the process's.
    assert_eq!(format!("user: {}", said("the password is hunter2")), "user: (23 characters)");
    assert_eq!(format!("{}", start("{\"password\":\"hunter2\"}", 5)), "(22 characters)");
    log_words();
    assert_eq!(format!("user: {}", said("the password is hunter2")), "user: the password is hunter2");
    assert_eq!(format!("{}", start("{\"password\":\"hunter2\"}", 5)), "{\"pas");
}
