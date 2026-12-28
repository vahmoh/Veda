// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `browser::session`.

use super::*;

#[test]
fn sessions_round_trip() {
    let s = Session {
        tabs: alloc::vec![
            SavedTab { url: "https://a/".into(), title: "A".into() },
            SavedTab { url: "https://b/".into(), title: "B\nline".into() },
        ],
        shown: 1,
    };
    assert_eq!(Session::parse(&s.serialize()), s);
    assert_eq!(Session::parse("7\nhttps://a/\tA\n").shown, 0, "no such tab");
    assert_eq!(Session::parse(""), Session::default());
}
