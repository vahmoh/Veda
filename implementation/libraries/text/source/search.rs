// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! [`Search`]: what is looked for in a document, and where it is.

use alloc::string::String;
use alloc::vec::Vec;

use crate::buffer::Pos;
use crate::document::Document;

/// The most places kept.
const MOST: usize = 10_000;

/// What is looked for, and where it was found.
#[derive(Debug, Default)]
pub struct Search {
    pub query: String,
    pub case_sensitive: bool,
    places: Vec<(Pos, Pos)>,
    /// What the places are of: a document, its revision, and what was
    /// looked for in it.
    of: Option<(u64, u64, String, bool)>,
}

impl Search {
    /// Where the query is in `doc` as it is now, in order (at most
    /// [`MOST`] places): looked for again whenever it is another, or `doc`
    /// is, or has changed. Places in a text from before a change may be
    /// none in the text there is now, or lie within a character of it.
    pub fn places(&mut self, doc: &Document) -> &[(Pos, Pos)] {
        let (id, revision) = (doc.id(), doc.revision());
        let is_current = self.of.as_ref().is_some_and(|(of, at, query, case)| {
            (*of, *at, query, *case) == (id, revision, &self.query, self.case_sensitive)
        });
        if !is_current {
            self.places = doc.buffer().find_all(&self.query, self.case_sensitive, MOST);
            self.of = Some((id, revision, self.query.clone(), self.case_sensitive));
        }
        &self.places
    }
}

#[cfg(test)]
mod tests {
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
}
