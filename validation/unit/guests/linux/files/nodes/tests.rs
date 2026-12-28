// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `guest_files::nodes`.

use super::*;

impl Nodes {
    /// How many nodes the table holds.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }
}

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
