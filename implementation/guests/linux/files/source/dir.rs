// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! An open directory's listing: the kernel's offsets into it, served from
//! the VFS's pages.
//!
//! The kernel reads a directory by offset: each entry it is given says
//! where the listing goes on after it, and READDIR asks from there. The VFS
//! lists by name: a page of entries after a name. So an open directory
//! numbers the VFS's entries in the order the VFS gives them (the order of
//! their names' bytes), and keeps the page it last fetched and the number
//! of its first entry. Reading on is free, or one fetch at a page's end;
//! an offset before the page held (after `seekdir`, or `rewinddir`) starts
//! again from the first page and reads forward to it. No more than one
//! page is held, however large the directory.
//!
//! Offset 0 is the listing's start, `.` and `..` its first two entries
//! ([`FIRST`] is the offset of what follows them). An entry added or
//! removed while a directory is read may shift the numbers of those after
//! it: the entries there all along come once each as long as the directory
//! is read on from where it was, which is what `readdir` promises.

use proto::fs::{DirEntry, DirPage};

/// The offset of the VFS's first entry: after `.` and `..`.
pub const FIRST: u64 = 2;

/// What an open directory needs done to give an entry.
#[derive(Debug, PartialEq, Eq)]
pub enum Step<'a> {
    /// The entry asked for.
    Entry(&'a DirEntry),
    /// The VFS's page of the entries after this name is needed
    /// ([`Stream::load`]); an empty name asks for the first.
    Fetch(String),
    /// The listing has no such entry: it ended before.
    End,
}

/// An open directory's place in its listing.
#[derive(Debug, Default)]
pub struct Stream {
    /// The page held: its entries, the number of the first, and whether
    /// more follow the last.
    entries: Vec<DirEntry>,
    first: u64,
    more: bool,
    loaded: bool,
}

impl Stream {
    /// A directory just opened: nothing fetched yet.
    pub fn new() -> Stream {
        Stream::default()
    }

    /// Forgets the page held: the listing is fetched anew from its start
    /// (`rewinddir`).
    pub fn rewind(&mut self) {
        *self = Stream::default();
    }

    /// Entry number `index` of the VFS's listing (from 0), or what has to
    /// be done first.
    pub fn entry(&mut self, index: u64) -> Step<'_> {
        if !self.loaded || index < self.first {
            self.rewind();
            return Step::Fetch(String::new());
        }
        let within = usize::try_from(index - self.first).ok().and_then(|at| self.entries.get(at));
        match (within, self.entries.last()) {
            (Some(entry), _) => Step::Entry(entry),
            (None, Some(last)) if self.more => Step::Fetch(last.name.clone()),
            _ => Step::End,
        }
    }

    /// Takes `page`, the VFS's answer to the fetch [`Stream::entry`] asked
    /// for: the entries after `after`.
    pub fn load(&mut self, after: &str, page: DirPage) {
        self.first = if self.loaded { self.first.saturating_add(self.entries.len() as u64) } else { 0 };
        self.loaded = true;
        // A page that says more follows holds an entry after the name it
        // was asked for; one that does not ends the listing rather than
        // have it asked for again for ever.
        let moves_on = page.entries.last().is_some_and(|last| last.name.as_str() > after);
        self.more = page.more && moves_on;
        self.entries = if moves_on || !page.more { page.entries } else { Vec::new() };
    }
}

#[cfg(test)]
#[path = "../../../../../verification/unit/guests/linux/files/dir/tests.rs"]
mod tests;
