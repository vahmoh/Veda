// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Listings of directories, in the order of their names' bytes, a page at a
//! time.

use alloc::vec::Vec;

use proto::fs::{DIR_PAGE_BYTES, DirEntry, DirPage, Stat};

/// The entry of something of which this is known.
pub fn entry(name: &str, stat: &Stat) -> DirEntry {
    DirEntry {
        name: name.into(),
        is_dir: stat.is_dir,
        size: stat.size,
        modified: stat.modified,
        inode: stat.inode,
        executable: stat.executable,
        socket: stat.socket,
        symlink: stat.symlink,
        mode: stat.mode,
        links: stat.links,
        owner: stat.owner,
        group: stat.group,
        changed: stat.changed,
    }
}

/// The entries of two listings together.
pub fn merge(a: impl Iterator<Item = DirEntry>, b: impl Iterator<Item = DirEntry>) -> impl Iterator<Item = DirEntry> {
    let (mut a, mut b) = (a.peekable(), b.peekable());
    core::iter::from_fn(move || match (a.peek(), b.peek()) {
        (Some(x), Some(y)) if y.name < x.name => b.next(),
        (Some(_), _) => a.next(),
        (None, _) => b.next(),
    })
}

/// A page of the listing that these entries begin: at most `max` of them
/// (0: no limit), and no more than [`DIR_PAGE_BYTES`] (but at least one).
pub fn page(entries: impl Iterator<Item = DirEntry>, max: u32) -> DirPage {
    let max = if max == 0 { usize::MAX } else { max as usize };
    let mut entries = entries.peekable();
    let (mut out, mut bytes) = (Vec::new(), 0);
    while let Some(entry) = entries.peek() {
        let len = entry.encoded_len();
        if out.len() == max || (!out.is_empty() && bytes + len > DIR_PAGE_BYTES) {
            break;
        }
        bytes += len;
        out.extend(entries.next());
    }
    DirPage { more: entries.peek().is_some(), entries: out }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::String;
    use std::format;

    fn entries(names: &[&str]) -> Vec<DirEntry> {
        names.iter().map(|name| DirEntry { name: (*name).into(), inode: 2, ..DirEntry::default() }).collect()
    }

    #[test]
    fn listings_come_in_pages() {
        let names: Vec<String> = (0..2000).map(|i| format!("{i:04}")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let (mut all, mut pages) = (Vec::new(), 0);
        loop {
            let page = page(entries(&names[all.len()..]).into_iter(), 0);
            let bytes: usize = page.entries.iter().map(DirEntry::encoded_len).sum();
            assert!(bytes <= DIR_PAGE_BYTES && !page.entries.is_empty());
            all.extend(page.entries.into_iter().map(|entry| entry.name));
            pages += 1;
            if !page.more {
                break;
            }
        }
        assert!(pages > 1);
        assert_eq!(all, names);
        let few = |count, max| {
            let page = page(entries(&names[..count]).into_iter(), max);
            (page.entries.len(), page.more)
        };
        assert_eq!([few(5, 3), few(3, 3), few(2, 3), few(0, 3)], [(3, true), (3, false), (2, false), (0, false)]);
    }

    #[test]
    fn a_page_holds_at_least_one_entry() {
        let huge = "x".repeat(DIR_PAGE_BYTES);
        let page = page(entries(&[&huge, "y"]).into_iter(), 0);
        assert_eq!((page.entries.len(), page.more), (1, true));
    }

    #[test]
    fn listings_merge_in_name_order() {
        let merged = |a: &[&str], b: &[&str]| -> Vec<String> {
            merge(entries(a).into_iter(), entries(b).into_iter()).map(|entry| entry.name).collect()
        };
        assert_eq!(merged(&["a", "home", "tmp"], &["dev", "system", "z"]), ["a", "dev", "home", "system", "tmp", "z"]);
        assert_eq!((merged(&[], &["dev"]).len(), merged(&["a"], &[]).len()), (1, 1));
    }
}
