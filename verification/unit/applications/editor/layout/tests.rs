// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `editor::layout`.

use super::*;
use crate::document::Selection;

/// Checks that `l`, kept up to date, is what laying `doc` out anew gives.
fn assert_fresh(l: &Layout, doc: &Document, what: &str) {
    let fresh = Layout::new(doc.buffer(), l.wrap, l.tab);
    let rows = |l: &Layout| (0..l.row_count()).map(|i| l.row(i)).collect::<Vec<_>>();
    assert_eq!(rows(l), rows(&fresh), "{what}");
    assert_eq!(l.first_row, fresh.first_row, "{what}");
    assert_eq!(l.widths, fresh.widths, "{what}");
    assert_eq!(l.max_width(), fresh.max_width(), "{what}");
}

#[test]
fn layouts_kept_up_to_date_match_new_ones() {
    let text = "fn main() {\n    let words = \"the quick brown fox jumps over the lazy dog\";\n\n\tlong_line_without_spaces_to_break_anywhere_at_all\n}\n";
    for wrap in [None, Some(12), Some(30)] {
        let mut doc = Document::from_text(text);
        let mut l = Layout::for_document(&doc, wrap, 4);
        // Typing, line breaks, deleting across lines, pasting many lines,
        // replacing everywhere, undoing and redoing.
        let edits: &[fn(&mut Document)] = &[
            |d| d.set_cursor(Pos::new(1, 8), false),
            |d| d.type_text("x"),
            |d| d.type_text("yz "),
            |d| d.newline(),
            |d| d.paste("one\ntwo three four five six seven\nthree"),
            |d| d.set_selection(Selection::new(Pos::new(0, 3), Pos::new(4, 2))),
            |d| d.delete_selection(),
            |d| {
                d.replace_all("e", "EEEE", true);
            },
            |d| {
                d.undo();
            },
            |d| {
                d.undo();
                d.undo();
            },
            |d| {
                d.redo();
            },
            |d| d.select_all(),
            |d| d.paste(""),
            |d| d.type_text("a\nb\nc"),
        ];
        for (i, edit) in edits.iter().enumerate() {
            edit(&mut doc);
            l.update(&doc, wrap, 4);
            assert_fresh(&l, &doc, &alloc::format!("wrap {wrap:?} after edit {i}"));
        }
        // Another document, or other widths, are laid out anew.
        let other = Document::from_text("x\ny");
        l.update(&other, wrap, 4);
        assert_fresh(&l, &other, "another document");
        l.update(&other, Some(8), 2);
        assert_eq!((l.wrap, l.tab), (Some(8), 2));
        assert_fresh(&l, &other, "other widths");
    }
}

#[test]
fn many_edits_between_updates_are_recorded_together() {
    let mut doc = Document::from_text("a\nb\nc\nd\ne\nf\ng\nh");
    let mut l = Layout::for_document(&doc, Some(10), 4);
    // More edits than are recorded apart, far down and near the top.
    for i in 0..100 {
        doc.set_cursor(Pos::new(if i % 2 == 0 { 7 } else { 1 }, 0), false);
        doc.type_text("word ");
    }
    l.update(&doc, Some(10), 4);
    assert_fresh(&l, &doc, "after 100 edits");
    let copy = doc.clone();
    assert_ne!(copy.id(), doc.id());
}

#[test]
fn no_wrap_rows_are_lines() {
    let b = Buffer::from_text("a\tb\n\nlonger line");
    let l = Layout::new(&b, None, 4);
    assert_eq!(l.row_count(), 3);
    assert_eq!(l.max_width(), 11);
    assert_eq!(l.x_of(&b, Pos::new(0, 2)), 4);
    assert_eq!(l.pos_at(&b, 0, 3), Pos::new(0, 2));
    assert_eq!(l.pos_at(&b, 0, 1), Pos::new(0, 1));
    assert_eq!(l.pos_at(&b, 2, 99), Pos::new(2, 11));
    assert_eq!(l.vertical(&b, Pos::new(0, 2), 4, 2), Pos::new(2, 4));
    assert_eq!(l.vertical(&b, Pos::new(0, 2), 4, -1), Pos::new(0, 0));
    assert_eq!(l.vertical(&b, Pos::new(2, 2), 4, 1), Pos::new(2, 11));
}

#[test]
fn wraps_at_spaces() {
    let b = Buffer::from_text("the quick brown fox");
    let l = Layout::new(&b, Some(10), 4);
    let rows: Vec<&str> = (0..l.row_count()).map(|i| l.row(i)).map(|r| &b.line(0)[r.start..r.end]).collect();
    assert_eq!(rows, ["the quick ", "brown fox"]);
    // The wrap point belongs to the second row.
    assert_eq!(l.row_of(Pos::new(0, 10)), 1);
    assert_eq!(l.row_of(Pos::new(0, 9)), 0);
    assert_eq!(l.row_end(&b, Pos::new(0, 2)), Pos::new(0, 9));
    assert_eq!(l.row_start(Pos::new(0, 12)), Pos::new(0, 10));
    assert_eq!(l.vertical(&b, Pos::new(0, 2), 2, 1), Pos::new(0, 12));
    assert!(l.is_continuation(1));
}

#[test]
fn hard_breaks_long_words() {
    let b = Buffer::from_text("abcdefghij");
    let l = Layout::new(&b, Some(4), 4);
    let rows: Vec<(usize, usize)> = (0..l.row_count()).map(|i| (l.row(i).start, l.row(i).end)).collect();
    assert_eq!(rows, [(0, 4), (4, 8), (8, 10)]);
    assert_eq!(l.pos_at(&b, 2, 9), Pos::new(0, 10));
    // Spaces hang instead of starting a row.
    let b = Buffer::from_text("abcd    efgh");
    let l = Layout::new(&b, Some(4), 4);
    assert_eq!(l.row(1).start, 8);
}

#[test]
fn display_columns() {
    assert_eq!(display_col("\tx", 1, 4), 4);
    assert_eq!(display_col("ab\tx", 3, 4), 4);
    assert_eq!(display_col("é", 2, 4), 1);
    // A combining accent and a zero-width space take no cell, as the fonts draw them.
    let s = "e\u{301}x\u{200b}y";
    assert_eq!(display_col(s, s.find('x').unwrap(), 4), 1);
    assert_eq!(display_col(s, s.len(), 4), 3);
}

#[test]
fn clicks_land_between_characters_with_their_accents() {
    let b = Buffer::from_text("ce\u{301}x");
    let l = Layout::new(&b, None, 4);
    let x_of = |col| l.x_of(&b, Pos::new(0, col));
    // c, é (two code points, one cell), x.
    assert_eq!((x_of(0), x_of(1), x_of(4), x_of(5)), (0, 1, 2, 3));
    for x in 0..4 {
        let col = l.pos_at(&b, 0, x).col;
        assert!([0, 1, 4, 5].contains(&col), "column {x} gave byte {col}");
    }
}
