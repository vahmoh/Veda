// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `terminal::edit`.

use super::*;
use alloc::string::ToString;

fn at(text: &str, cursor: usize) -> LineEditor {
    LineEditor { text: text.to_string(), cursor }
}

#[test]
fn moving() {
    let mut e = at("cd /home/user/Documents", 23);
    e.apply(Edit::WordLeft);
    assert_eq!(e.cursor(), 14);
    e.apply(Edit::WordLeft);
    assert_eq!(e.cursor(), 9);
    e.apply(Edit::WordRight);
    assert_eq!(e.cursor(), 14);
    e.apply(Edit::Home);
    e.apply(Edit::WordRight);
    assert_eq!(e.cursor(), 2);
    let mut e = at("héllo", 0);
    e.apply(Edit::Right);
    e.apply(Edit::Right);
    assert_eq!((e.cursor(), e.cursor_chars()), (3, 2));
    e.apply(Edit::End);
    e.apply(Edit::Left);
    assert_eq!(e.cursor(), 5);
    e.set_cursor_chars(2);
    assert_eq!(e.cursor(), 3);
    e.set_cursor_chars(99);
    assert_eq!(e.cursor(), 6);
}

#[test]
fn deleting() {
    let mut e = at("ls /tmp/dir", 11);
    assert!(e.apply(Edit::BackspaceWord));
    assert_eq!(e.text(), "ls /tmp/");
    let mut e = at("ls /tmp/dir", 3);
    assert!(e.apply(Edit::DeleteWord));
    assert_eq!(e.text(), "ls dir");
    let mut e = at("abc", 1);
    assert!(e.apply(Edit::KillToEnd));
    assert_eq!((e.text(), e.cursor()), ("a", 1));
    let mut e = at("abc", 2);
    assert!(e.apply(Edit::KillToStart));
    assert_eq!((e.text(), e.cursor()), ("c", 0));
    assert!(!e.apply(Edit::Backspace));
    assert!(e.apply(Edit::Delete));
    assert!(e.is_empty());
}

#[test]
fn typing() {
    let mut e = LineEditor::new();
    e.apply(Edit::Insert("ls\t-l\x1b\n"));
    assert_eq!(e.text(), "ls-l");
    assert!(e.replace_before_cursor(2, " -a"));
    assert_eq!((e.text(), e.cursor()), ("ls -a", 5));
    e.set("cat\tnotes.txt\x1b");
    assert_eq!((e.text(), e.cursor()), ("catnotes.txt", 12));
    // A line cannot grow without bound, however it is set.
    let mut e = LineEditor::new();
    e.apply(Edit::Insert(&"é".repeat(MAX_TEXT)));
    assert_eq!(e.text().len(), MAX_TEXT);
    assert!(!e.apply(Edit::Insert("x")));
    assert!(!e.replace_before_cursor(MAX_TEXT, "x"));
    assert!(e.replace_before_cursor(MAX_TEXT - 2, "e"));
    assert_eq!(e.text().len(), MAX_TEXT - 1);
    assert_eq!(e.take().len(), MAX_TEXT - 1);
    assert_eq!((e.text(), e.cursor()), ("", 0));
    e.set(&"x".repeat(MAX_TEXT + 10));
    assert_eq!((e.text().len(), e.cursor()), (MAX_TEXT, MAX_TEXT));
}
