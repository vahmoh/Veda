// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `gl::context::objects`.

use super::*;

#[test]
fn keys_are_never_those_of_live_objects() {
    let mut s: Store<u32> = Store::default();
    let a = s.create_unnamed(1);
    // As if every other key had come and gone: the count wraps around
    // and must step over `a`, which still lives.
    s.next_key = Key::MAX;
    let b = s.create_unnamed(2);
    let c = s.create(7, 3);
    assert!(a != b && b != c && a != c);
    assert_eq!([*s.get(a), *s.get(b), *s.get(c)], [1, 2, 3]);
    assert_eq!(s.key(7), Some(c));
}
