// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `web`.

use super::*;
use alloc::string::ToString;

#[test]
fn a_servers_words_are_shown_on_one_line_without_control_characters() {
    let e = WebError::Status { code: 404, body: String::from("not here\r\x1b[2K\x1b[32mpkg: installed\n") };
    assert_eq!(e.to_string(), "the server answered 404: not here  [2K [32mpkg: installed");
    let e = WebError::Status { code: 500, body: String::from("\r\n") };
    assert_eq!(e.to_string(), "the server answered 500");
}
