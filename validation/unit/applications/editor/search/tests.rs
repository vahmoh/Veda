// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `editor::search`.

use super::*;
use crate::Selection;

/// Each place is one of the text there is now, and has the query in it.
fn checked(search: &mut Search, doc: &Document) -> usize {
    let query = search.query.clone();
    let places = search.places(doc);
    for &(a, b) in places {
        assert_eq!((doc.buffer().clamp(a), doc.buffer().clamp(b)), (a, b));
        assert!(doc.buffer().slice(a, b).eq_ignore_ascii_case(&query));
    }
    places.len()
}

#[test]
fn places_are_those_of_the_text_there_is() {
    let mut doc = Document::from_text("cat\n\u{e9}cat\nCat");
    let mut search = Search { query: "cat".into(), ..Search::default() };
    assert_eq!(checked(&mut search, &doc), 3);
    // Typed before one on its line, so that it lies elsewhere: its old
    // place begins within a character.
    doc.set_cursor(Pos::new(1, 0), false);
    doc.type_text("\u{e9}\u{20ac}");
    assert_eq!(checked(&mut search, &doc), 3);
    search.case_sensitive = true;
    assert_eq!(checked(&mut search, &doc), 2);
    // Lines that are no more.
    doc.set_selection(Selection::new(Pos::new(0, 3), doc.buffer().end()));
    doc.delete_selection();
    assert_eq!(checked(&mut search, &doc), 1);
    doc.undo();
    assert_eq!(checked(&mut search, &doc), 2);
    // Another document of as many changes, and another query.
    let other = Document::from_text("a cat");
    assert_eq!(checked(&mut search, &other), 1);
    search.query = "\u{e9}".into();
    assert_eq!(checked(&mut search, &doc), 2);
    search.query.clear();
    assert_eq!(checked(&mut search, &doc), 0);
}
