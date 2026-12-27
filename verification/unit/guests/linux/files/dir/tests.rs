// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `guest_files::dir`.

use super::*;

fn entry(name: &str) -> DirEntry {
    DirEntry { name: name.into(), inode: 1, ..DirEntry::default() }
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
