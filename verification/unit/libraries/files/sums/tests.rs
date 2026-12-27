// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `files::sums`.

use super::*;
use alloc::format;

fn sum(contents: &[&[u8]]) -> [u8; 32] {
    let mut s = Sum::new();
    for piece in contents {
        s.update(piece);
    }
    s.finish()
}

#[test]
fn lines_are_sha256sums() {
    // What `printf 'hello\n' | sha256sum` and `sha256sum /dev/null` say.
    assert_eq!(
        line(&sum(&[b"hel", b"lo\n"]), "hello.txt"),
        "5891b5b522d5df086d0ff0b110fbd9d21bb4fc7163af34d08286a2e846f6be03  hello.txt\n"
    );
    assert_eq!(
        line(&sum(&[]), "build/empty file"),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855  build/empty file\n"
    );
}

#[test]
fn names_that_would_break_a_line_are_escaped() {
    let s = sum(&[]);
    let hex = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    assert_eq!(line(&s, "a\nb"), format!("\\{hex}  a\\nb\n"));
    assert_eq!(line(&s, "a\\b\rc"), format!("\\{hex}  a\\\\b\\rc\n"));
    // One line a file, whatever its name.
    assert_eq!(line(&s, "a\nb\n").matches('\n').count(), 1);
}
