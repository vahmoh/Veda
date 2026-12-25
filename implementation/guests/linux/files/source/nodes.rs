// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The node table: which file of the VFS each of the kernel's node ids
//! names.
//!
//! The kernel names files by node ids, which the mount gives out as it
//! answers lookups; the VFS names them by paths. A node is kept by its
//! names, each in its directory's node, so a path is read off the table when
//! it is needed, and a directory that moves takes everything below it along
//! without another node being touched.
//!
//! **One node a file.** A file may have several names (hard links), and the
//! kernel keeps a file's pages, size and count of links by its node: what is
//! changed by one name is to show by the others. So a name looked up gets
//! the node its file has already, by whichever name that was found, files
//! being told apart by the VFS's numbers for them, which it never gives
//! twice. Of a file's names the table keeps the [`MAX_NAMES`] found last:
//! any one is enough to reach it by.
//!
//! **Counts.** The kernel counts what it was given: each answer that names
//! a node counts one lookup, which FORGET gives back. A node stays in the
//! table while the kernel has lookups of it, while it is open, and while a
//! node of the table is in it (the kernel may forget a directory before
//! what it holds). The table holds a bounded number of nodes
//! ([`Refused::Full`] beyond): the kernel's cache of them is its own to
//! bound, but not this program's to trust.
//!
//! **Files that are no longer at their name.** A name stops naming its file
//! when it is removed, when another file is moved over it, or when a lookup
//! finds another file there (a Veda program changed the directory behind the
//! guest's back). A node without a name is *detached*: it has no path. It
//! stays in the table while the kernel has it, so that what has it open goes
//! on with what the mount holds of it (see [`crate::server`]). A lookup that
//! finds its file by another name gives it that one; at its old name another
//! file is a new node.
//!
//! Node ids are never given twice.

use std::collections::BTreeMap;

use proto::fs::Stat;

/// The root directory's node id (`FUSE_ROOT_ID`).
pub const ROOT: u64 = crate::wire::ROOT;

/// The most names of one file the table keeps.
const MAX_NAMES: usize = 16;

/// A node of the table.
#[derive(Debug)]
pub struct Node {
    /// Its names: each the directory it is in, and the name there. The one
    /// found last is at the end. A directory has one; the root, and what is
    /// detached, none.
    names: Vec<(u64, String)>,
    /// The kernel's lookups of it.
    lookups: u64,
    /// The handles open on it.
    opens: u32,
    /// The nodes in it, by name.
    children: BTreeMap<String, u64>,
    /// What the VFS last said of it.
    stat: Stat,
}

impl Node {
    fn new(stat: Stat) -> Node {
        Node { names: Vec::new(), lookups: 0, opens: 0, children: BTreeMap::new(), stat }
    }

    /// What the VFS last said of the file, but for the names it lost since.
    pub fn stat(&self) -> &Stat {
        &self.stat
    }

    /// Whether a handle is open on it.
    pub fn is_open(&self) -> bool {
        self.opens > 0
    }

    /// The node of the directory it is in; the root's is itself.
    pub fn parent(&self) -> u64 {
        self.names.last().map_or(ROOT, |(parent, _)| *parent)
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
    /// The node that is detached by it: another file has its last name.
    pub displaced: Option<u64>,
}

/// The table.
#[derive(Debug)]
pub struct Nodes {
    nodes: BTreeMap<u64, Node>,
    /// The nodes of files, by their file systems and their numbers there.
    /// Directories, of one name each, are found by that alone.
    files: BTreeMap<(u64, u64), u64>,
    next: u64,
    limit: usize,
}

/// What a file is known by in [`Nodes::files`]; none for a directory.
fn key(stat: &Stat) -> Option<(u64, u64)> {
    (!stat.is_dir).then_some((stat.device, stat.inode))
}

/// Whether the VFS says `a` and `b` of one file. (Of a directory a listing
/// gives the number, but not the file system, if another begins there.)
pub fn same(a: &Stat, b: &Stat) -> bool {
    a.inode == b.inode && key(a) == key(b)
}

impl Nodes {
    /// A table of the root alone, which holds `limit` nodes at most.
    pub fn new(limit: usize) -> Nodes {
        let root = Node { lookups: 1, ..Node::new(Stat { is_dir: true, ..Stat::default() }) };
        Nodes { nodes: BTreeMap::from([(ROOT, root)]), files: BTreeMap::new(), next: ROOT + 1, limit: limit.max(1) }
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
        self.update(id, |known| *known = stat);
    }

    /// Notes with `change` what became of the file of node `id`.
    pub fn update(&mut self, id: u64, change: impl FnOnce(&mut Stat)) {
        if let Some(node) = self.nodes.get_mut(&id) {
            change(&mut node.stat);
        }
    }

    /// The node of `name` in directory `parent`, if the table has one.
    pub fn child(&self, parent: u64, name: &str) -> Option<u64> {
        self.nodes.get(&parent)?.children.get(name).copied()
    }

    /// The names that lead to directory `id`, its own first and the one in
    /// the root last (none for the root itself). `None` if it is not in the
    /// table, or it, or a directory above it, is detached.
    fn way(&self, id: u64) -> Option<Vec<&str>> {
        let mut names = Vec::new();
        let mut at = id;
        // Parents lead to the root in fewer steps than there are nodes.
        for _ in 0..=self.nodes.len() {
            if at == ROOT {
                return Some(names);
            }
            let (parent, name) = self.nodes.get(&at)?.names.last()?;
            names.push(name.as_str());
            at = *parent;
        }
        None
    }

    /// The path of node `id` below the root (`/Documents/notes.txt`; empty
    /// for the root itself): by the name found last, if it has several.
    /// `None` for a node that has none: it is not in the table, or it, or
    /// every directory it is in, is detached.
    pub fn path(&self, id: u64) -> Option<String> {
        if id == ROOT {
            return Some(String::new());
        }
        self.nodes.get(&id)?.names.iter().rev().find_map(|(parent, name)| {
            let mut path = String::new();
            for name in self.way(*parent)?.into_iter().rev().chain([name.as_str()]) {
                path.push('/');
                path.push_str(name);
            }
            Some(path)
        })
    }

    /// The kernel looked up `name` in directory `parent`, and the VFS says
    /// `stat` of what is there: the node of that file, with one more
    /// lookup. If the name was another file's until now, that one lost it.
    pub fn lookup(&mut self, parent: u64, name: &str, stat: Stat) -> Result<Found, Refused> {
        if !self.nodes.contains_key(&parent) {
            return Err(Refused::NoParent);
        }
        let existing = self.child(parent, name);
        let known = match key(&stat) {
            Some(file) => self.files.get(&file).copied(),
            None => existing.filter(|id| self.nodes.get(id).is_some_and(|node| same(&node.stat, &stat))),
        };
        let id = match known {
            Some(id) => id,
            None if self.nodes.len() >= self.limit => return Err(Refused::Full),
            None => {
                let id = self.next;
                self.next += 1;
                self.nodes.insert(id, Node::new(stat));
                if let Some(file) = key(&stat) {
                    self.files.insert(file, id);
                }
                id
            }
        };
        if let Some(node) = self.nodes.get_mut(&id) {
            node.lookups = node.lookups.saturating_add(1);
        }
        // What had the name loses it, and is dropped, if nothing has it,
        // only once the directory holds the node the name has now (which
        // keeps the directory in the table).
        let displaced = existing.filter(|old| *old != id);
        if displaced.is_some() {
            self.lost(parent, name);
        }
        self.give(id, parent, name);
        // A file of one name has no other: it moved.
        let others = if stat.links > 1 { 0 } else { self.nodes.get(&id).map_or(0, |node| node.names.len() - 1) };
        for _ in 0..others {
            self.take_first(id);
        }
        self.set_stat(id, stat);
        let displaced = displaced.filter(|old| self.dropped(*old));
        Ok(Found { id, displaced })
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

    /// The name that [`Nodes::path`] goes by for node `id` is its file's no
    /// more; whether the node is detached by that. The root stays.
    pub fn lose_name(&mut self, id: u64) -> bool {
        // The names after it are in directories without a path.
        while let Some((parent, name)) = self.nodes.get(&id).and_then(|node| node.names.last().cloned()) {
            let gone_by = self.way(parent).is_some();
            self.lost(parent, &name);
            self.drop_unused(parent);
            if gone_by {
                break;
            }
        }
        id != ROOT && self.dropped(id)
    }

    /// `name` was removed from directory `parent`: its node, if the table
    /// had one, and it is detached by that.
    pub fn unlink(&mut self, parent: u64, name: &str) -> Option<u64> {
        let id = self.lost(parent, name)?;
        self.drop_unused(parent);
        self.dropped(id).then_some(id)
    }

    /// `name` in directory `parent` became `new_name` in directory
    /// `new_parent`, taking the place of what was there: the node moves,
    /// with everything below it. Returns the node that is detached by that,
    /// if the table had one there.
    pub fn rename(&mut self, parent: u64, name: &str, new_parent: u64, new_name: &str) -> Option<u64> {
        let moved = self.child(parent, name);
        let displaced = self.child(new_parent, new_name);
        if moved.is_some() && moved == displaced {
            // The name itself, or two names of one file, which stay.
            return None;
        }
        if displaced.is_some() {
            self.lost(new_parent, new_name);
        }
        if let Some(id) = moved {
            self.take(parent, name);
            self.give(id, new_parent, new_name);
            self.drop_unused(id);
        }
        self.drop_unused(parent);
        self.drop_unused(new_parent);
        displaced.filter(|id| self.dropped(*id))
    }

    /// Gives node `id` the name `name` in directory `parent`, the one found
    /// last from now on. Of too many names the one found first goes.
    fn give(&mut self, id: u64, parent: u64, name: &str) {
        self.take(parent, name);
        let Some(directory) = self.nodes.get_mut(&parent) else { return };
        directory.children.insert(name.to_string(), id);
        let Some(node) = self.nodes.get_mut(&id) else { return };
        node.names.push((parent, name.to_string()));
        if node.names.len() > MAX_NAMES {
            self.take_first(id);
        }
    }

    /// Takes the name `name` in directory `parent` from the node that has
    /// it, which is returned.
    fn take(&mut self, parent: u64, name: &str) -> Option<u64> {
        let id = self.nodes.get_mut(&parent)?.children.remove(name)?;
        if let Some(node) = self.nodes.get_mut(&id) {
            node.names.retain(|(directory, named)| (*directory, named.as_str()) != (parent, name));
        }
        Some(id)
    }

    /// Takes from node `id` the name it was found by first.
    fn take_first(&mut self, id: u64) {
        let Some((parent, name)) = self.nodes.get(&id).and_then(|node| node.names.first().cloned()) else { return };
        self.take(parent, &name);
        self.drop_unused(parent);
    }

    /// As [`Nodes::take`], of a name that is the file's no more: it has one
    /// fewer.
    fn lost(&mut self, parent: u64, name: &str) -> Option<u64> {
        let id = self.take(parent, name)?;
        self.update(id, |stat| stat.links = stat.links.saturating_sub(1));
        Some(id)
    }

    /// Node `id` lost a name: whether it has none left. If nothing needs it
    /// either, it goes.
    fn dropped(&mut self, id: u64) -> bool {
        let detached = self.nodes.get(&id).is_some_and(|node| node.names.is_empty());
        self.drop_unused(id);
        detached
    }

    /// Drops node `id` if nothing needs it: the kernel has no lookup of
    /// it, nothing has it open, and no node is in it. Its directories, which
    /// it kept in the table, are looked at next, and so on up.
    fn drop_unused(&mut self, id: u64) {
        let mut rest = vec![id];
        while let Some(at) = rest.pop() {
            let unused = |node: &Node| node.lookups == 0 && node.opens == 0 && node.children.is_empty();
            if at == ROOT || !self.nodes.get(&at).is_some_and(unused) {
                continue;
            }
            let Some(node) = self.nodes.remove(&at) else { continue };
            if let Some(file) = key(&node.stat) {
                self.files.remove(&file);
            }
            for (parent, name) in node.names {
                if let Some(directory) = self.nodes.get_mut(&parent) {
                    directory.children.remove(&name);
                }
                rest.push(parent);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(inode: u64) -> Stat {
        named(inode, 1)
    }

    /// A file of `links` names.
    fn named(inode: u64, links: u32) -> Stat {
        Stat { inode, links, ..Stat::default() }
    }

    fn dir(inode: u64) -> Stat {
        Stat { is_dir: true, ..file(inode) }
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
        assert_eq!(nodes.get(old).unwrap().stat().links, 0);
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
        nodes.opened(a);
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
        assert!(nodes.lose_name(d));
        assert_eq!(nodes.path(d), None);
        assert_eq!(nodes.path(a), None);
        // Forgotten from the bottom up, both go.
        nodes.forget(d, 1);
        assert!(nodes.get(d).is_some());
        nodes.forget(a, 1);
        assert_eq!(nodes.len(), 1);
        // The root cannot be detached.
        assert!(!nodes.lose_name(ROOT));
        assert_eq!(nodes.path(ROOT).as_deref(), Some(""));
    }

    #[test]
    fn a_file_of_several_names_is_one_node() {
        let mut nodes = Nodes::new(100);
        let d = looked(&mut nodes, ROOT, "d", dir(10));
        let a = looked(&mut nodes, ROOT, "a", file(11));
        assert_eq!(looked(&mut nodes, d, "b", named(11, 2)), a);
        assert_eq!((nodes.child(ROOT, "a"), nodes.child(d, "b")), (Some(a), Some(a)));
        // By the name found last, while it is there.
        assert_eq!(nodes.path(a).as_deref(), Some("/d/b"));
        assert_eq!(looked(&mut nodes, ROOT, "a", named(11, 2)), a);
        assert_eq!(nodes.path(a).as_deref(), Some("/a"));
        assert_eq!(nodes.unlink(ROOT, "a"), None);
        assert_eq!(nodes.path(a).as_deref(), Some("/d/b"));
        assert_eq!(nodes.get(a).unwrap().stat().links, 1);
        assert_eq!(nodes.unlink(d, "b"), Some(a));
        assert_eq!((nodes.path(a), nodes.get(a).unwrap().stat().links), (None, 0));
        // A file of another file system may have the same number.
        let other = looked(&mut nodes, ROOT, "other", Stat { device: 5, ..file(11) });
        assert_ne!(other, a);
        // With every lookup forgotten nothing is left of it, nor of the
        // directory it kept.
        nodes.forget(a, 3);
        nodes.forget(other, 1);
        nodes.forget(d, 1);
        assert_eq!((nodes.len(), nodes.files.len()), (1, 0));
    }

    #[test]
    fn a_name_that_is_gone_leaves_the_others() {
        let mut nodes = Nodes::new(100);
        let d = looked(&mut nodes, ROOT, "d", dir(10));
        let a = looked(&mut nodes, ROOT, "a", named(11, 3));
        looked(&mut nodes, ROOT, "b", named(11, 3));
        looked(&mut nodes, d, "c", named(11, 3));
        // Its last name's directory is gone: the one before counts, and
        // both go when that is found gone too.
        assert!(nodes.lose_name(d));
        assert_eq!(nodes.path(a).as_deref(), Some("/b"));
        assert!(!nodes.lose_name(a));
        assert_eq!(nodes.path(a).as_deref(), Some("/a"));
        assert!(nodes.lose_name(a));
        assert_eq!(nodes.path(a), None);
        // Found by any name again, it is reached by that.
        assert_eq!(looked(&mut nodes, ROOT, "again", named(11, 1)), a);
        assert_eq!(nodes.path(a).as_deref(), Some("/again"));
    }

    #[test]
    fn a_file_moved_behind_the_guests_back_is_the_same_node() {
        let mut nodes = Nodes::new(100);
        let d = looked(&mut nodes, ROOT, "d", dir(10));
        let a = looked(&mut nodes, d, "a", file(11));
        nodes.forget(d, 1);
        // It has one name: the old one, which kept its directory, is not
        // its own any more.
        assert_eq!(looked(&mut nodes, ROOT, "b", file(11)), a);
        assert_eq!(nodes.path(a).as_deref(), Some("/b"));
        assert_eq!(nodes.get(a).unwrap().names.len(), 1);
        assert!(nodes.get(d).is_none());
    }

    #[test]
    fn names_of_one_file_moved_and_displaced() {
        let mut nodes = Nodes::new(100);
        let a = looked(&mut nodes, ROOT, "a", named(11, 2));
        looked(&mut nodes, ROOT, "b", named(11, 2));
        let c = looked(&mut nodes, ROOT, "c", file(12));
        // Two names of one file moved over each other both stay.
        assert_eq!(nodes.rename(ROOT, "a", ROOT, "b"), None);
        assert_eq!((nodes.child(ROOT, "a"), nodes.child(ROOT, "b")), (Some(a), Some(a)));
        // Moved over, a file loses that name alone.
        assert_eq!(nodes.rename(ROOT, "c", ROOT, "b"), None);
        assert_eq!((nodes.child(ROOT, "b"), nodes.child(ROOT, "c")), (Some(c), None));
        assert_eq!(nodes.path(a).as_deref(), Some("/a"));
        assert_eq!(nodes.get(a).unwrap().stat().links, 1);
        // And so does one whose name a lookup finds another file at.
        let found = nodes.lookup(ROOT, "a", file(13)).unwrap();
        assert_eq!(found.displaced, Some(a));
    }

    #[test]
    fn the_names_of_a_file_are_bounded() {
        let mut nodes = Nodes::new(100);
        let count = MAX_NAMES as u32 + 5;
        let a = looked(&mut nodes, ROOT, "name 0", named(11, count));
        for i in 1..count {
            assert_eq!(looked(&mut nodes, ROOT, &format!("name {i}"), named(11, count)), a);
        }
        assert_eq!(nodes.get(a).unwrap().names.len(), MAX_NAMES);
        assert_eq!(nodes.get(ROOT).unwrap().children.len(), MAX_NAMES);
        assert_eq!(nodes.path(a), Some(format!("/name {}", count - 1)));
        // One that went is found again, and one that has gone is no loss.
        assert_eq!(nodes.unlink(ROOT, "name 0"), None);
        assert_eq!(looked(&mut nodes, ROOT, "name 1", named(11, count - 1)), a);
        nodes.forget(a, u64::MAX);
        assert_eq!((nodes.len(), nodes.files.len()), (1, 0));
        assert!(nodes.get(ROOT).unwrap().children.is_empty());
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
