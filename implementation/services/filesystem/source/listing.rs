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
#[path = "../../../../verification/unit/services/filesystem/listing/tests.rs"]
mod tests;
