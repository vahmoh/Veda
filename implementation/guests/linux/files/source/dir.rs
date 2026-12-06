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
mod tests {
    use super::*;

    fn entry(name: &str) -> DirEntry {
        DirEntry { name: name.into(), is_dir: false, size: 0, modified: 0, inode: 1, executable: false, socket: false }
    }

    /// A directory of `names` (sorted), listed `per_page` entries a page.
    struct Directory {
        names: Vec<String>,
        per_page: usize,
        fetches: usize,
    }

    impl Directory {
        fn new(count: usize, per_page: usize) -> Directory {
            let mut names: Vec<String> = (0..count).map(|i| format!("file {i:03}")).collect();
            names.sort();
            Directory { names, per_page, fetches: 0 }
        }

        fn page(&mut self, after: &str) -> DirPage {
            self.fetches += 1;
            let rest: Vec<&String> = self.names.iter().filter(|n| n.as_str() > after).collect();
            DirPage {
                entries: rest.iter().take(self.per_page).map(|n| entry(n)).collect(),
                more: rest.len() > self.per_page,
            }
        }

        /// The name of entry `index`, as a stream over the directory gives
        /// it.
        fn read(&mut self, stream: &mut Stream, index: u64) -> Option<String> {
            loop {
                let after = match stream.entry(index) {
                    Step::Entry(e) => return Some(e.name.clone()),
                    Step::End => return None,
                    Step::Fetch(after) => after,
                };
                let page = self.page(&after);
                stream.load(&after, page);
            }
        }
    }

    #[test]
    fn a_listing_is_read_through_page_by_page() {
        for per_page in [1, 7, 10, 25, 1000] {
            let mut dir = Directory::new(25, per_page);
            let mut stream = Stream::new();
            for index in 0..25 {
                assert_eq!(dir.read(&mut stream, index), Some(dir.names[index as usize].clone()), "{per_page}");
            }
            assert_eq!(dir.read(&mut stream, 25), None);
            assert_eq!(dir.read(&mut stream, 26), None);
            // One fetch a page, and one more to find the end where the
            // last page was full.
            let pages = 25usize.div_ceil(per_page);
            assert!(dir.fetches == pages || dir.fetches == pages + 1, "{per_page}: {}", dir.fetches);
        }
    }

    #[test]
    fn an_empty_directory_ends_at_once() {
        let mut dir = Directory::new(0, 10);
        let mut stream = Stream::new();
        assert_eq!(dir.read(&mut stream, 0), None);
        assert_eq!(dir.read(&mut stream, 5), None);
    }

    #[test]
    fn reading_back_starts_again() {
        let mut dir = Directory::new(30, 10);
        let mut stream = Stream::new();
        assert_eq!(dir.read(&mut stream, 25).as_deref(), Some("file 025"));
        assert_eq!(dir.fetches, 3);
        // Within the page held: no fetch.
        assert_eq!(dir.read(&mut stream, 21).as_deref(), Some("file 021"));
        assert_eq!(dir.fetches, 3);
        // Before it: from the first page again.
        assert_eq!(dir.read(&mut stream, 12).as_deref(), Some("file 012"));
        assert_eq!(dir.fetches, 5);
        // Rewound, the listing is fetched anew, and shows what was added.
        dir.names.insert(0, "a new file".into());
        stream.rewind();
        assert_eq!(dir.read(&mut stream, 0).as_deref(), Some("a new file"));
        assert_eq!(dir.read(&mut stream, 1).as_deref(), Some("file 000"));
    }

    #[test]
    fn a_listing_that_does_not_move_on_ends() {
        // Pages that say more follows, without entries or with the same
        // ones again.
        let mut stream = Stream::new();
        assert_eq!(stream.entry(0), Step::Fetch(String::new()));
        stream.load("", DirPage { entries: vec![], more: true });
        assert_eq!(stream.entry(0), Step::End);

        let mut stream = Stream::new();
        stream.load("", DirPage { entries: vec![entry("a")], more: true });
        assert_eq!(stream.entry(0), Step::Entry(&entry("a")));
        assert_eq!(stream.entry(1), Step::Fetch("a".into()));
        stream.load("a", DirPage { entries: vec![entry("a")], more: true });
        assert_eq!(stream.entry(1), Step::End);
    }
}
