// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The files of the system image (`/system`), which nobody changes: bytes of
//! the initrd, by their paths.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;
use core::ops::Bound;

use proto::fs::{DirEntry, FsError, Stat, device};

use crate::{is_program, listing, paths};

/// Names a file or directory of the image: its inode number.
pub type Id = u64;
/// The image's root.
pub const ROOT: Id = 1;

/// What is there: a file's bytes, or a directory's entries by their names.
enum Node {
    File(&'static [u8]),
    Directory(BTreeMap<String, Id>),
}

/// The files of the system image.
pub struct Image {
    /// By their numbers, from [`ROOT`] on.
    nodes: Vec<Node>,
    /// The bytes of its files.
    bytes: u64,
}

impl Image {
    /// These files, by their paths, in the directories that hold them. One
    /// whose path cannot be is left out.
    pub fn new(files: impl IntoIterator<Item = (&'static str, &'static [u8])>) -> Image {
        let mut image = Image { nodes: Vec::from([Node::Directory(BTreeMap::new())]), bytes: 0 };
        for (path, bytes) in files {
            let names = paths::components(path).unwrap_or_default();
            let Some((name, above)) = names.split_last() else { continue };
            let made = above
                .iter()
                .try_fold(ROOT, |directory, name| image.add(directory, name, || Node::Directory(BTreeMap::new())));
            made.and_then(|directory| image.add(directory, name, || Node::File(bytes)));
        }
        image.bytes =
            (ROOT..).zip(&image.nodes).filter_map(|(id, _)| image.contents(id).ok()).map(|b| b.len() as u64).sum();
        image
    }

    /// What has a name in a directory, made if nothing has it yet; `None`
    /// if a file is in the directory's place.
    fn add(&mut self, directory: Id, name: &str, make: impl FnOnce() -> Node) -> Option<Id> {
        let next = self.nodes.len() as Id + 1;
        let Some(Node::Directory(entries)) = self.nodes.get_mut(directory as usize - 1) else { return None };
        let id = *entries.entry(name.into()).or_insert(next);
        if id == next {
            self.nodes.push(make());
        }
        Some(id)
    }

    fn node(&self, id: Id) -> Result<&Node, FsError> {
        self.nodes.get((id as usize).wrapping_sub(1)).ok_or(FsError::NotFound)
    }

    /// What is at a path inside the image.
    pub fn find(&self, names: &[&str]) -> Result<Id, FsError> {
        names.iter().try_fold(ROOT, |directory, name| match self.node(directory)? {
            Node::Directory(entries) => entries.get(*name).copied().ok_or(FsError::NotFound),
            Node::File(_) => Err(FsError::NotDir),
        })
    }

    /// The bytes of a file.
    pub fn contents(&self, id: Id) -> Result<&'static [u8], FsError> {
        match self.node(id)? {
            Node::File(bytes) => Ok(bytes),
            Node::Directory(_) => Err(FsError::IsDir),
        }
    }

    /// The bytes of all its files.
    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    /// What is known of a file or directory. (When it was made is not.)
    pub fn stat(&self, id: Id) -> Result<Stat, FsError> {
        let (size, is_dir, executable) = match self.node(id)? {
            Node::File(bytes) => (bytes.len() as u64, false, is_program(bytes)),
            Node::Directory(entries) => (entries.len() as u64, true, false),
        };
        Ok(Stat {
            size,
            is_dir,
            read_only: true,
            inode: id,
            device: device::SYSTEM,
            executable,
            mode: Stat::usual_mode(is_dir, executable, true),
            links: 1,
            ..Stat::default()
        })
    }

    /// The entries of a directory after a name, in the order of their names'
    /// bytes.
    pub fn entries_after<'a>(&'a self, id: Id, after: &str) -> Result<impl Iterator<Item = DirEntry> + 'a, FsError> {
        let Node::Directory(entries) = self.node(id)? else { return Err(FsError::NotDir) };
        let after = entries.range::<str, _>((Bound::Excluded(after), Bound::Unbounded));
        Ok(after.filter_map(|(name, &id)| Some(listing::entry(name, &self.stat(id).ok()?))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_files_are_found_by_their_paths() {
        let image = Image::new([
            ("bin/init", &b"\x7fELF..."[..]),
            ("bin/sh", b"#!/bin/x"),
            ("licences/a/b", b"text"),
            // None of these can be.
            ("bin/sh", b"again"),
            ("bin/sh/x", b"in a file"),
            ("bin", b"a directory"),
            ("", b"the root"),
        ]);
        let find = |path| image.find(&paths::components(path).unwrap());
        let file = find("bin/init").unwrap();
        assert_eq!(image.contents(file), Ok(&b"\x7fELF..."[..]));
        assert_eq!(image.contents(find("bin/sh").unwrap()), Ok(&b"#!/bin/x"[..]));
        assert_eq!(find("/"), Ok(ROOT));
        assert_eq!((find("bin/none"), find("bin/sh/x")), (Err(FsError::NotFound), Err(FsError::NotDir)));
        assert_eq!(image.contents(ROOT), Err(FsError::IsDir));
        assert_eq!(image.bytes(), 7 + 8 + 4);
        let stat = image.stat(file).unwrap();
        assert_eq!((stat.size, stat.executable, stat.mode, stat.inode), (7, true, 0o555, file));
        let stat = image.stat(find("licences").unwrap()).unwrap();
        assert_eq!((stat.size, stat.is_dir, stat.mode, stat.read_only), (1, true, 0o555, true));
        assert!(!image.stat(find("licences/a/b").unwrap()).unwrap().executable);
    }

    #[test]
    fn its_directories_are_listed_in_order() {
        let image = Image::new([("b", &b"1"[..]), ("c/d", b"2"), ("a", b"3")]);
        let names =
            |after| -> Vec<String> { image.entries_after(ROOT, after).unwrap().map(|entry| entry.name).collect() };
        assert_eq!(
            (names(""), names("a"), names("bb"), names("c")),
            (
                Vec::from(["a".into(), "b".into(), "c".into()]),
                Vec::from(["b".into(), "c".into()]),
                Vec::from(["c".into()]),
                Vec::new(),
            )
        );
        let file = image.find(&["a"]).unwrap();
        assert_eq!(image.entries_after(file, "").err(), Some(FsError::NotDir));
    }
}
