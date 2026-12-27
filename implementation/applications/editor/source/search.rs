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
#[path = "../../../../verification/unit/applications/editor/search/tests.rs"]
mod tests;
