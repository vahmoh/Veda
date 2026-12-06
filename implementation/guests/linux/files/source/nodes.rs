// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The node table: which file of the VFS each of the kernel's node ids
//! names.
//!
//! The kernel names files by node ids, which the mount gives out as it
//! answers lookups; the VFS names them by paths. A node is kept as its
//! name in its directory's node, so its path is read off the table when it
//! is needed, and a directory that moves takes everything below it along
//! without another node being touched.
//!
//! **Counts.** The kernel counts what it was given: each answer that names
//! a node counts one lookup, which FORGET gives back. A node stays in the
//! table while the kernel has lookups of it, while it is open, and while a
//! node of the table is in it (the kernel may forget a directory before
//! what it holds). The table holds a bounded number of nodes
//! ([`Refused::Full`] beyond): the kernel's cache of them is its own to
//! bound, but not this program's to trust.
//!
//! **Files that are no longer at their name.** A node is *detached* when
//! its name stops naming its file: it was removed, another file was moved
//! over it, or a lookup found another file there (a Veda program changed
//! the directory behind the guest's back; files are told apart by the
//! VFS's inode numbers, which it never gives twice). A detached node has
//! no path. It stays in the table while the kernel has it, so that what
//! has it open goes on with what the mount holds of it (see
//! [`crate::server`]), and a later lookup of its name makes a new node.
//!
//! Node ids are never given twice.

use std::collections::BTreeMap;

use proto::fs::Stat;

/// The root directory's node id (`FUSE_ROOT_ID`).
pub const ROOT: u64 = crate::wire::ROOT;

/// A node of the table.
#[derive(Debug)]
pub struct Node {
    /// The directory it is in, and its name there (what it last was, once
    /// detached).
    parent: u64,
    name: String,
    /// Its name still names it.
    attached: bool,
    /// The kernel's lookups of it.
    lookups: u64,
    /// The handles open on it.
    opens: u32,
    /// The attached nodes in it, by name.
    children: BTreeMap<String, u64>,
    /// What the VFS last said of it.
    stat: Stat,
}

impl Node {
    /// What the VFS last said of the file.
    pub fn stat(&self) -> &Stat {
        &self.stat
    }

    /// Whether a handle is open on it.
    pub fn is_open(&self) -> bool {
        self.opens > 0
    }

    /// Whether its name still names it.
    #[cfg(test)]
    pub fn is_attached(&self) -> bool {
        self.attached
    }

    /// The node of the directory it is in (was last in, once detached); the
    /// root's is itself.
    pub fn parent(&self) -> u64 {
        self.parent
    }
}

/// Why a lookup made no node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// The table holds as many nodes as it may.
    Full,
    /// The directory is no node of the table.
    NoParent,
}

/// What a lookup found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Found {
    /// The node of the name.
    pub id: u64,
    /// The node the name had until now, detached: another file was there.
    pub displaced: Option<u64>,
}

/// The table.
#[derive(Debug)]
pub struct Nodes {
    nodes: BTreeMap<u64, Node>,
    next: u64,
    limit: usize,
}

impl Nodes {
    /// A table of the root alone, which holds `limit` nodes at most.
    pub fn new(limit: usize) -> Nodes {
        let root = Node {
            parent: ROOT,
            name: String::new(),
            attached: true,
            lookups: 1,
            opens: 0,
            children: BTreeMap::new(),
            stat: Stat { is_dir: true, ..Stat::default() },
        };
        Nodes { nodes: BTreeMap::from([(ROOT, root)]), next: ROOT + 1, limit: limit.max(1) }
    }

    /// How many nodes the table holds.
    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Node `id`, if the table has it.
    pub fn get(&self, id: u64) -> Option<&Node> {
        self.nodes.get(&id)
    }

    /// Notes what the VFS says of node `id` now.
    pub fn set_stat(&mut self, id: u64, stat: Stat) {
        if let Some(node) = self.nodes.get_mut(&id) {
            node.stat = stat;
        }
    }

    /// Notes that the file of node `id` is `size` bytes long now.
    pub fn set_size(&mut self, id: u64, size: u64) {
        if let Some(node) = self.nodes.get_mut(&id) {
            node.stat.size = size;
        }
    }

    /// The node of `name` in directory `parent`, if the table has one.
    pub fn child(&self, parent: u64, name: &str) -> Option<u64> {
        self.nodes.get(&parent)?.children.get(name).copied()
    }

    /// The path of node `id` below the root (`/Documents/notes.txt`; empty
    /// for the root itself). `None` for a node that has none: it is not in
    /// the table, or it, or a directory above it, is detached.
    pub fn path(&self, id: u64) -> Option<String> {
        let mut names = Vec::new();
        let mut at = id;
        // Parents lead to the root in fewer steps than there are nodes.
        for _ in 0..=self.nodes.len() {
            if at == ROOT {
                let len = names.iter().map(|n: &&str| n.len() + 1).sum();
                let mut path = String::with_capacity(len);
                for name in names.iter().rev() {
                    path.push('/');
                    path.push_str(name);
                }
                return Some(path);
            }
            let node = self.nodes.get(&at).filter(|n| n.attached)?;
            names.push(node.name.as_str());
            at = node.parent;
        }
        None
    }

    /// The kernel looked up `name` in directory `parent`, and the VFS says
    /// `stat` of what is there: the node of that file, with one more
    /// lookup. The node the name had is that file's if the VFS's inode
    /// number and kind are the same; if not, it is detached
    /// ([`Found::displaced`]) and the name gets a new one.
    pub fn lookup(&mut self, parent: u64, name: &str, stat: Stat) -> Result<Found, Refused> {
        let existing = self.child(parent, name);
        if let Some(id) = existing
            && let Some(node) = self.nodes.get_mut(&id)
            && node.stat.inode == stat.inode
            && node.stat.is_dir == stat.is_dir
        {
            node.lookups = node.lookups.saturating_add(1);
            node.stat = stat;
            return Ok(Found { id, displaced: None });
        }
        if !self.nodes.contains_key(&parent) {
            return Err(Refused::NoParent);
        }
        if self.nodes.len() >= self.limit {
            return Err(Refused::Full);
        }
        // The old node leaves the name before the new one takes it, and is
        // dropped, if nothing has it, only once the directory holds the
        // new one (which keeps the directory in the table).
        if let Some(old) = existing {
            self.unname(old);
        }
        let id = self.next;
        self.next += 1;
        let node = Node {
            parent,
            name: name.to_string(),
            attached: true,
            lookups: 1,
            opens: 0,
            children: BTreeMap::new(),
            stat,
        };
        self.nodes.insert(id, node);
        if let Some(directory) = self.nodes.get_mut(&parent) {
            directory.children.insert(name.to_string(), id);
        }
        if let Some(old) = existing {
            self.drop_unused(old);
        }
        Ok(Found { id, displaced: existing })
    }

    /// The kernel let go of `count` lookups of node `id` (FORGET).
    pub fn forget(&mut self, id: u64, count: u64) {
        if id == ROOT {
            return;
        }
        if let Some(node) = self.nodes.get_mut(&id) {
            node.lookups = node.lookups.saturating_sub(count);
        }
        self.drop_unused(id);
    }

    /// A handle was opened on node `id`; whether the table has the node.
    pub fn opened(&mut self, id: u64) -> bool {
        match self.nodes.get_mut(&id) {
            Some(node) => {
                node.opens = node.opens.saturating_add(1);
                true
            }
            None => false,
        }
    }

    /// A handle on node `id` was closed; whether it was the last.
    pub fn closed(&mut self, id: u64) -> bool {
        let Some(node) = self.nodes.get_mut(&id) else { return false };
        node.opens = node.opens.saturating_sub(1);
        let last = node.opens == 0;
        self.drop_unused(id);
        last
    }

    /// Detaches node `id`: its name names it no more. The root stays.
    pub fn detach(&mut self, id: u64) {
        if id == ROOT {
            return;
        }
        let parent = self.unname(id);
        self.drop_unused(id);
        if let Some(parent) = parent {
            self.drop_unused(parent);
        }
    }

    /// `name` was removed from directory `parent`: its node, detached, if
    /// the table had one.
    pub fn unlink(&mut self, parent: u64, name: &str) -> Option<u64> {
        let id = self.child(parent, name)?;
        self.detach(id);
        Some(id)
    }

    /// `name` in directory `parent` became `new_name` in directory
    /// `new_parent`, taking the place of what was there: the node moves,
    /// with everything below it, and the node it displaced, if the table
    /// had one, is detached and returned.
    pub fn rename(&mut self, parent: u64, name: &str, new_parent: u64, new_name: &str) -> Option<u64> {
        let moved = self.child(parent, name);
        let displaced = self.child(new_parent, new_name).filter(|d| Some(*d) != moved);
        if let Some(displaced) = displaced {
            self.unname(displaced);
        }
        if let Some(id) = moved {
            self.unname(id);
            let arrived = match self.nodes.get_mut(&new_parent) {
                Some(directory) => {
                    directory.children.insert(new_name.to_string(), id);
                    true
                }
                None => false,
            };
            if let Some(node) = self.nodes.get_mut(&id) {
                node.parent = new_parent;
                node.name = new_name.to_string();
                node.attached = arrived;
            }
            self.drop_unused(id);
            self.drop_unused(parent);
        }
        if let Some(displaced) = displaced {
            self.drop_unused(displaced);
        }
        displaced
    }

    /// Takes node `id` out of its directory's names, leaving it in the
    /// table; returns the directory if it was in one.
    fn unname(&mut self, id: u64) -> Option<u64> {
        let node = self.nodes.get_mut(&id).filter(|n| n.attached)?;
        node.attached = false;
        let parent = node.parent;
        let name = core::mem::take(&mut node.name);
        if let Some(directory) = self.nodes.get_mut(&parent)
            && directory.children.get(&name) == Some(&id)
        {
            directory.children.remove(&name);
        }
        if let Some(node) = self.nodes.get_mut(&id) {
            node.name = name;
        }
        Some(parent)
    }

    /// Drops node `id` if nothing needs it: the kernel has no lookup of
    /// it, nothing has it open, and no node is in it. Its directory, which
    /// it kept in the table, is looked at next, and so on up.
    fn drop_unused(&mut self, id: u64) {
        let mut at = id;
        // As [`Nodes::path`]: fewer steps than nodes.
        for _ in 0..=self.nodes.len() {
            if at == ROOT {
                return;
            }
            let unused = self.nodes.get(&at).is_some_and(|n| n.lookups == 0 && n.opens == 0 && n.children.is_empty());
            if !unused {
                return;
            }
            let Some(parent) = self.unname(at) else {
                // Detached already: it kept no directory.
                self.nodes.remove(&at);
                return;
            };
            self.nodes.remove(&at);
            at = parent;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(inode: u64) -> Stat {
        Stat { inode, ..Stat::default() }
    }

    fn dir(inode: u64) -> Stat {
        Stat { inode, is_dir: true, ..Stat::default() }
    }

    fn looked(nodes: &mut Nodes, parent: u64, name: &str, stat: Stat) -> u64 {
        let found = nodes.lookup(parent, name, stat).unwrap();
        assert_eq!(found.displaced, None);
        found.id
    }

    #[test]
    fn paths_are_read_off_the_table() {
        let mut nodes = Nodes::new(100);
        assert_eq!(nodes.path(ROOT).as_deref(), Some(""));
        let documents = looked(&mut nodes, ROOT, "Documents", dir(10));
        let notes = looked(&mut nodes, documents, "notes.txt", file(11));
        assert_eq!(nodes.path(documents).as_deref(), Some("/Documents"));
        assert_eq!(nodes.path(notes).as_deref(), Some("/Documents/notes.txt"));
        assert_eq!(nodes.child(documents, "notes.txt"), Some(notes));
        assert_eq!(nodes.child(documents, "other.txt"), None);
        assert_eq!(nodes.path(999), None);
        assert_eq!(nodes.get(notes).unwrap().stat().inode, 11);
    }

    #[test]
    fn a_name_looked_up_again_is_the_same_node() {
        let mut nodes = Nodes::new(100);
        let a = looked(&mut nodes, ROOT, "a", file(10));
        assert_eq!(looked(&mut nodes, ROOT, "a", Stat { size: 5, ..file(10) }), a);
        assert_eq!(nodes.get(a).unwrap().stat().size, 5);
        // Two lookups: the node goes with the second forgotten.
        nodes.forget(a, 1);
        assert!(nodes.get(a).is_some());
        nodes.forget(a, 1);
        assert!(nodes.get(a).is_none());
        assert_eq!(nodes.child(ROOT, "a"), None);
        // And its id is not given again.
        assert_ne!(looked(&mut nodes, ROOT, "a", file(10)), a);
    }

    #[test]
    fn forgetting_more_than_was_looked_up_forgets_all() {
        let mut nodes = Nodes::new(100);
        let a = looked(&mut nodes, ROOT, "a", file(10));
        nodes.forget(a, u64::MAX);
        assert!(nodes.get(a).is_none());
        // The root is never forgotten, nor a node the table has not.
        nodes.forget(ROOT, u64::MAX);
        nodes.forget(12345, 1);
        assert_eq!(nodes.path(ROOT).as_deref(), Some(""));
        assert_eq!(nodes.len(), 1);
    }

    #[test]
    fn a_directory_stays_while_a_node_is_in_it() {
        let mut nodes = Nodes::new(100);
        let d = looked(&mut nodes, ROOT, "d", dir(10));
        let e = looked(&mut nodes, d, "e", dir(11));
        let f = looked(&mut nodes, e, "f", file(12));
        // The kernel forgets the directories first.
        nodes.forget(d, 1);
        nodes.forget(e, 1);
        assert_eq!(nodes.path(f).as_deref(), Some("/d/e/f"));
        assert_eq!(nodes.len(), 4);
        // With the file, all of them go.
        nodes.forget(f, 1);
        assert_eq!(nodes.len(), 1);
    }

    #[test]
    fn an_open_node_stays_until_it_is_closed() {
        let mut nodes = Nodes::new(100);
        let a = looked(&mut nodes, ROOT, "a", file(10));
        assert!(nodes.opened(a) && nodes.opened(a));
        nodes.forget(a, 1);
        assert!(nodes.get(a).unwrap().is_open());
        assert!(!nodes.closed(a));
        assert!(nodes.closed(a));
        assert!(nodes.get(a).is_none());
        assert!(!nodes.opened(a) && !nodes.closed(a));
    }

    #[test]
    fn a_directory_that_moves_takes_what_is_below_it() {
        let mut nodes = Nodes::new(100);
        let src = looked(&mut nodes, ROOT, "src", dir(10));
        let lib = looked(&mut nodes, src, "lib", dir(11));
        let code = looked(&mut nodes, lib, "code.rs", file(12));
        let old = looked(&mut nodes, ROOT, "old", dir(13));
        assert_eq!(nodes.rename(ROOT, "src", old, "source"), None);
        assert_eq!(nodes.path(src).as_deref(), Some("/old/source"));
        assert_eq!(nodes.path(code).as_deref(), Some("/old/source/lib/code.rs"));
        assert_eq!(nodes.child(ROOT, "src"), None);
        assert_eq!(nodes.child(old, "source"), Some(src));
        // A file within one directory.
        assert_eq!(nodes.rename(lib, "code.rs", lib, "main.rs"), None);
        assert_eq!(nodes.path(code).as_deref(), Some("/old/source/lib/main.rs"));
    }

    #[test]
    fn a_move_over_a_file_detaches_it() {
        let mut nodes = Nodes::new(100);
        let new = looked(&mut nodes, ROOT, "new", file(10));
        let old = looked(&mut nodes, ROOT, "old", file(11));
        nodes.opened(old);
        assert_eq!(nodes.rename(ROOT, "new", ROOT, "old"), Some(old));
        assert_eq!(nodes.path(new).as_deref(), Some("/old"));
        // What was there has no path, and is there while it is open.
        assert_eq!(nodes.path(old), None);
        assert!(!nodes.get(old).unwrap().is_attached());
        nodes.forget(old, 1);
        assert!(nodes.get(old).is_some());
        nodes.closed(old);
        assert!(nodes.get(old).is_none());
        assert_eq!(nodes.child(ROOT, "old"), Some(new));
        // A name moved to itself stays as it is.
        assert_eq!(nodes.rename(ROOT, "old", ROOT, "old"), None);
        assert_eq!(nodes.path(new).as_deref(), Some("/old"));
    }

    #[test]
    fn a_move_of_what_the_table_has_not_still_displaces() {
        let mut nodes = Nodes::new(100);
        let old = looked(&mut nodes, ROOT, "old", file(11));
        assert_eq!(nodes.rename(ROOT, "unknown", ROOT, "old"), Some(old));
        assert_eq!(nodes.path(old), None);
        assert_eq!(nodes.child(ROOT, "old"), None);
    }

    #[test]
    fn a_removed_file_has_no_path_and_its_name_a_new_node() {
        let mut nodes = Nodes::new(100);
        let d = looked(&mut nodes, ROOT, "d", dir(10));
        let a = looked(&mut nodes, d, "a", file(11));
        nodes.opened(a);
        assert_eq!(nodes.unlink(d, "a"), Some(a));
        assert_eq!(nodes.unlink(d, "a"), None);
        assert_eq!(nodes.path(a), None);
        // A file made under the name is another node, with a path.
        let b = looked(&mut nodes, d, "a", file(12));
        assert_ne!(a, b);
        assert_eq!(nodes.path(b).as_deref(), Some("/d/a"));
        // The detached node keeps nothing of its directory.
        nodes.forget(b, 1);
        nodes.forget(d, 1);
        assert!(nodes.get(d).is_none());
        assert!(nodes.get(a).is_some());
        nodes.forget(a, 1);
        nodes.closed(a);
        assert_eq!(nodes.len(), 1);
    }

    #[test]
    fn another_file_at_a_name_displaces_its_node() {
        let mut nodes = Nodes::new(100);
        let a = looked(&mut nodes, ROOT, "a", file(10));
        // A Veda program replaced the file: the VFS's inode is another.
        let found = nodes.lookup(ROOT, "a", file(20)).unwrap();
        assert_eq!(found.displaced, Some(a));
        assert_ne!(found.id, a);
        assert_eq!(nodes.path(a), None);
        assert_eq!(nodes.path(found.id).as_deref(), Some("/a"));
        // A directory where the file was, with the same number, too.
        let again = nodes.lookup(ROOT, "a", dir(20)).unwrap();
        assert_eq!(again.displaced, Some(found.id));
    }

    #[test]
    fn what_is_below_a_detached_directory_has_no_path() {
        let mut nodes = Nodes::new(100);
        let d = looked(&mut nodes, ROOT, "d", dir(10));
        let a = looked(&mut nodes, d, "a", file(11));
        nodes.detach(d);
        assert_eq!(nodes.path(d), None);
        assert_eq!(nodes.path(a), None);
        // Forgotten from the bottom up, both go.
        nodes.forget(d, 1);
        assert!(nodes.get(d).is_some());
        nodes.forget(a, 1);
        assert_eq!(nodes.len(), 1);
        // The root cannot be detached.
        nodes.detach(ROOT);
        assert_eq!(nodes.path(ROOT).as_deref(), Some(""));
    }

    #[test]
    fn the_table_is_bounded() {
        let mut nodes = Nodes::new(3);
        let a = looked(&mut nodes, ROOT, "a", file(10));
        looked(&mut nodes, ROOT, "b", file(11));
        assert_eq!(nodes.lookup(ROOT, "c", file(12)), Err(Refused::Full));
        // A node it has is found all the same.
        assert_eq!(looked(&mut nodes, ROOT, "a", file(10)), a);
        nodes.forget(a, 2);
        looked(&mut nodes, ROOT, "c", file(12));
        assert_eq!(nodes.lookup(999, "x", file(13)), Err(Refused::NoParent));
    }
}
