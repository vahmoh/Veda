// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `browser::bookmarks`.

use super::*;

#[test]
fn keeping_and_forgetting() {
    let mut b = Bookmarks::default();
    assert!(b.toggle("https://a/", "A\ttab"));
    assert!(b.toggle("https://b/", "B"));
    assert!(!b.toggle("https://a/", "A"));
    assert!(!b.contains("https://a/") && b.contains("https://b/"));
    b.toggle("https://a/", "A\ttab");
    let again = Bookmarks::parse(&b.serialize());
    assert_eq!(again, b);
    assert_eq!(again.list()[1].title, "A\ttab");
    assert_eq!(b.suggest("b/", 5).len(), 1);
    assert_eq!(b.suggest("tab", 5).len(), 1, "titles too");
    // Twice in a file, once kept.
    assert_eq!(Bookmarks::parse("https://a/\tA\nhttps://a/\tA2\n").list().len(), 1);
}
