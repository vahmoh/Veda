// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `apps_common::licences`.

use super::*;

#[test]
fn the_list_gives_each_part() {
    let text = "# The licences.\n\n[Veda]\nversion = 0.1.0\nlicence = GPL-3.0-only\nwhat = The system\n\
                texts = /system/LICENSE.txt\n\n[Rust crates]\nlicence = each crate's: MIT, Zlib\n\
                what = The crates = many\nmaintainer = someone\ntexts = /system/licences/crates\n\n\
                [Nothing]\nlicence = MIT\n";
    let parts = parse(text);
    assert_eq!(parts.len(), 2, "{parts:?}");
    assert_eq!(parts[0].title(), "Veda 0.1.0");
    assert_eq!(parts[0].texts, "/system/LICENSE.txt");
    // A part of many has no version; a value may hold `=`.
    assert_eq!(parts[1].title(), "Rust crates");
    assert_eq!(parts[1].what, "The crates = many");
    assert_eq!(parts[1].licence, "each crate's: MIT, Zlib");
    assert!(parse("").is_empty());
    assert_eq!(fallback()[0].texts, "/system/LICENSE.txt");
}

#[test]
fn a_parts_list_comes_first() {
    let files = ["SOURCE", "b/LICENSE", "README", "COPYING"].map(String::from).to_vec();
    assert_eq!(ordered(files), ["README", "COPYING", "SOURCE", "b/LICENSE"]);
}
