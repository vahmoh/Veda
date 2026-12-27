// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `editor::document`.

use super::*;

fn doc(text: &str, cursor: Pos) -> Document {
    let mut d = Document::from_text(text);
    d.set_cursor(cursor, false);
    d
}

#[test]
fn typing_groups_by_word_and_undoes() {
    let mut d = Document::new();
    for c in "hello world".chars() {
        let mut buf = [0u8; 4];
        d.type_text(c.encode_utf8(&mut buf));
    }
    assert_eq!(d.text(), "hello world");
    assert!(d.is_modified());
    assert!(d.undo());
    assert_eq!(d.text(), "hello");
    assert!(d.undo());
    assert_eq!(d.text(), "");
    assert!(!d.is_modified());
    assert!(!d.undo());
    assert!(d.redo());
    assert!(d.redo());
    assert_eq!(d.text(), "hello world");
    assert_eq!(d.cursor(), Pos::new(0, 11));
}

#[test]
fn modified_tracks_saved_state() {
    let mut d = doc("abc", Pos::new(0, 3));
    d.type_text("d");
    d.mark_saved();
    assert!(!d.is_modified());
    d.type_text("e");
    assert!(d.is_modified());
    d.undo();
    assert!(!d.is_modified());
    assert_eq!(d.text(), "abcd");
}

#[test]
fn moving_the_cursor_breaks_undo_groups() {
    let mut d = doc("", Pos::new(0, 0));
    d.type_text("a");
    d.type_text("b");
    d.motion(Motion::Left, false);
    d.type_text("c");
    assert_eq!(d.text(), "acb");
    d.undo();
    assert_eq!(d.text(), "ab");
}

#[test]
fn backspace_and_delete() {
    let mut d = doc("one two", Pos::new(0, 7));
    d.backspace(true);
    assert_eq!(d.text(), "one ");
    d.backspace(false);
    d.backspace(false);
    assert_eq!(d.text(), "on");
    d.undo();
    assert_eq!(d.text(), "one ");
    let mut d = doc("        x", Pos::new(0, 8));
    d.backspace(false);
    assert_eq!(d.text(), "    x");
    let mut d = doc("a\nb", Pos::new(0, 1));
    d.delete_forward(false);
    assert_eq!(d.text(), "ab");
    d.set_selection(Selection::new(Pos::new(0, 0), Pos::new(0, 2)));
    assert_eq!(d.cut(), "ab");
    assert_eq!(d.text(), "");
}

#[test]
fn newline_keeps_indent() {
    let mut d = doc("    if x {", Pos::new(0, 10));
    d.newline();
    assert_eq!(d.text(), "    if x {\n        ");
    assert_eq!(d.cursor(), Pos::new(1, 8));
    let mut d = doc("  a", Pos::new(0, 3));
    d.newline();
    d.type_text("b");
    assert_eq!(d.text(), "  a\n  b");
}

#[test]
fn indent_outdent_and_comments() {
    let mut d = Document::from_text("a\n  b\n\nc");
    d.set_selection(Selection::new(Pos::new(0, 0), Pos::new(3, 1)));
    d.indent();
    assert_eq!(d.text(), "    a\n      b\n\n    c");
    assert_eq!(d.selection(), Selection::new(Pos::new(0, 0), Pos::new(3, 5)));
    d.outdent();
    d.outdent();
    assert_eq!(d.text(), "a\nb\n\nc");
    d.undo();
    assert_eq!(d.text(), "a\n  b\n\nc");
    d.select_all();
    d.toggle_comment("//");
    assert_eq!(d.text(), "// a\n//   b\n\n// c");
    d.toggle_comment("//");
    assert_eq!(d.text(), "a\n  b\n\nc");
    let mut d = doc("ab", Pos::new(0, 1));
    d.indent();
    assert_eq!(d.text(), "a   b");
}

#[test]
fn move_lines() {
    let mut d = doc("1\n2\n3", Pos::new(1, 1));
    d.move_lines(true);
    assert_eq!(d.text(), "2\n1\n3");
    assert_eq!(d.cursor(), Pos::new(0, 1));
    d.move_lines(true);
    assert_eq!(d.text(), "2\n1\n3");
    d.move_lines(false);
    d.move_lines(false);
    assert_eq!(d.text(), "1\n3\n2");
    d.undo();
    d.undo();
    d.undo();
    assert_eq!(d.text(), "1\n2\n3");
}

#[test]
fn whole_lines_move_to_the_end() {
    for (text, moved) in [("1\n2\n3", "1\n3\n2"), ("a\nb\n", "a\n\nb"), ("x\nab\n\u{e9}", "x\n\u{e9}\nab")] {
        let mut d = Document::from_text(text);
        d.select_line(1);
        let before = d.selection();
        for _ in 0..2 {
            d.move_lines(false);
            assert_eq!(d.text(), moved);
            // The line's last break went, and what is selected is there.
            assert_eq!(d.selection(), Selection::new(Pos::new(2, 0), d.buffer().end()));
            assert_eq!(d.selected_text(), text.lines().nth(1).unwrap());
            assert!(d.undo());
            assert_eq!((d.text().as_str(), d.selection()), (text, before));
            assert!(d.redo());
            assert_eq!((d.text().as_str(), d.selection().cursor), (moved, d.buffer().end()));
            assert!(d.undo());
        }
    }
}

/// A file that ends its lines in both ways, edited: a line keeps its
/// ending, no `\r` is left in one, and what is undone is as it was.
#[test]
fn each_line_keeps_its_ending() {
    const MIXED: &str = "one\r\ntwo\r\nthree\nfour\r\n";
    type Edit = fn(&mut Document);
    let edits: [(Pos, Edit, &str); 9] = [
        (Pos::new(0, 0), |d| d.motion(Motion::LineEnd, false), MIXED),
        (Pos::new(0, 3), |d| d.type_text("X"), "oneX\r\ntwo\r\nthree\nfour\r\n"),
        // A line broken in two ends both as it did.
        (Pos::new(1, 1), Document::newline, "one\r\nt\r\nwo\r\nthree\nfour\r\n"),
        (Pos::new(2, 5), Document::newline, "one\r\ntwo\r\nthree\n\nfour\r\n"),
        (Pos::new(1, 0), |d| d.backspace(false), "onetwo\r\nthree\nfour\r\n"),
        (Pos::new(2, 5), |d| d.delete_forward(false), "one\r\ntwo\r\nthreefour\r\n"),
        (Pos::new(2, 0), |d| d.move_lines(true), "one\r\nthree\r\ntwo\nfour\r\n"),
        // A line cut, and pasted elsewhere, ends as those there.
        (
            Pos::new(2, 0),
            |d| {
                d.select_line(2);
                let line = d.cut();
                assert_eq!(line, "three\n");
                d.set_cursor(Pos::new(0, 0), false);
                d.paste(&line);
            },
            "three\r\none\r\ntwo\r\nfour\r\n",
        ),
        // All of it, copied over itself.
        (
            Pos::new(0, 0),
            |d| {
                d.select_all();
                d.paste(&d.selected_text());
            },
            MIXED,
        ),
    ];
    for (at, edit, after) in edits {
        let mut d = doc(MIXED, at);
        edit(&mut d);
        assert_eq!(d.text(), after);
        assert!(d.buffer().lines().all(|line| !line.contains('\r')), "{after:?}");
        while d.undo() {}
        assert_eq!(d.text(), MIXED);
        while d.redo() {}
        assert_eq!(d.text(), after);
    }
}

/// Any text goes in, and undoing takes just that away again.
#[test]
fn a_carriage_return_is_pasted_and_undone() {
    for (text, at, pasted, then) in [
        ("\u{e9}", Pos::new(0, 0), "abc\r", "abc\r\u{e9}"),
        ("ab\ncd", Pos::new(0, 2), "x\r", "abx\r\ncd"),
        ("hello world", Pos::new(0, 2), "1\r", "he1\rllo world"),
        ("ab", Pos::new(0, 1), "1\r\n2\r\r\n\r", "a1\n2\r\n\rb"),
    ] {
        let mut d = doc(text, at);
        d.paste(pasted);
        assert_eq!(d.text(), then);
        // The caret is after what was pasted, which is before the rest.
        let (after, end) = (d.cursor(), d.buffer().end());
        assert_eq!(d.buffer().slice(after, end), Buffer::from_text(text).slice(at, Pos::new(9, 0)));
        d.motion(Motion::Left, false);
        d.motion(Motion::Right, false);
        assert_eq!(d.cursor(), after);
        assert!(d.undo());
        assert_eq!(d.text(), text);
        assert!(d.redo());
        assert_eq!(d.text(), then);
    }
}

#[test]
fn find_and_replace() {
    let mut d = doc("cat dog cat", Pos::new(0, 0));
    assert!(d.find_next("cat", true));
    assert_eq!(d.selection(), Selection::new(Pos::new(0, 0), Pos::new(0, 3)));
    assert!(d.replace_next("cat", "bird", true));
    assert_eq!(d.text(), "bird dog cat");
    assert_eq!(d.selected_text(), "cat");
    assert_eq!(d.replace_all("o", "0", true), 1);
    assert_eq!(d.replace_all("CAT", "lion", false), 1);
    assert_eq!(d.text(), "bird d0g lion");
    d.undo();
    assert_eq!(d.text(), "bird d0g cat");
    assert!(d.find_prev("bird", true));
    assert_eq!(d.selection().start(), Pos::new(0, 0));
}

#[test]
fn line_motions_and_selection() {
    let mut d = doc("    text", Pos::new(0, 6));
    d.motion(Motion::LineStart, false);
    assert_eq!(d.cursor(), Pos::new(0, 4));
    d.motion(Motion::LineStart, false);
    assert_eq!(d.cursor(), Pos::new(0, 0));
    d.motion(Motion::LineEnd, true);
    assert_eq!(d.selected_text(), "    text");
    d.motion(Motion::Left, false);
    assert_eq!(d.cursor(), Pos::new(0, 0));
    let mut d = Document::from_text("ab\ncd");
    d.select_line(0);
    assert_eq!(d.selected_text(), "ab\n");
    d.goto_line(2);
    assert_eq!(d.cursor(), Pos::new(1, 0));
}
