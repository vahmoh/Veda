// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! A file system as simple as can be, in memory: what the tests compare a
//! home with.
//!
//! A move that would take something deeper than the longest path fails, as
//! in the versions up to 0.2.

use alloc::collections::BTreeMap;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

use proto::fs::{FsError, MAX_PATH, Stat};

use crate::is_program;
use crate::paths::length;

/// Names a file or directory of a tree, never again another while the
/// system runs (it is the inode number of `Stat`).
pub type NodeId = u64;
/// The root directory.
pub const ROOT: NodeId = 1;

/// The contents of a file, which copies of it share until one changes.
#[derive(Clone)]
pub struct Data(pub Rc<Vec<u8>>);

impl Data {
    pub fn empty() -> Data {
        Data::owned(Vec::new())
    }

    pub fn owned(bytes: Vec<u8>) -> Data {
        Data(Rc::new(bytes))
    }

    pub fn bytes(&self) -> &[u8] {
        &self.0
    }

    /// Makes the contents `len` bytes long, cut short or filled out with
    /// zeros, to change them.
    pub fn resize(&mut self, len: usize) -> &mut [u8] {
        let bytes = Rc::make_mut(&mut self.0);
        bytes.resize(len, 0);
        bytes
    }
}

/// A file and its contents, or a directory and its entries by name.
pub enum Kind {
    File(Data),
    Dir(BTreeMap<String, NodeId>),
}

impl Kind {
    /// An empty directory.
    pub fn dir() -> Kind {
        Kind::Dir(BTreeMap::new())
    }

    /// An empty file.
    pub fn file() -> Kind {
        Kind::File(Data::empty())
    }
}

/// A file, directory or socket.
pub struct Node {
    /// The directory it is in (the root's is itself). A node taken out of
    /// the tree keeps the one it was in.
    pub parent: NodeId,
    pub kind: Kind,
    /// Nanoseconds since the Unix epoch.
    pub modified: u64,
}

/// What a walk over a subtree found ([`Tree::measure`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Extent {
    /// Bytes of its files.
    pub bytes: usize,
    /// Its files and directories, its root included: what the home disk
    /// keeps a record of (sockets are not kept).
    pub nodes: usize,
    /// How much longer than its root's path the longest path in it is, in
    /// bytes (`/a/bc` is 5 bytes below its root's); 0 for a file.
    pub depth: usize,
}

/// A file system: its nodes by id, the root's first.
pub struct Tree {
    nodes: BTreeMap<NodeId, Node>,
    next: NodeId,
    pub read_only: bool,
    /// The `Stat::device` of its files.
    device: u64,
    /// The time now, in nanoseconds since the Unix epoch.
    clock: fn() -> u64,
}

impl Tree {
    /// An empty tree: its root directory alone.
    pub fn new(read_only: bool, device: u64, clock: fn() -> u64) -> Tree {
        let mut nodes = BTreeMap::new();
        nodes.insert(ROOT, Node { parent: ROOT, kind: Kind::dir(), modified: 0 });
        Tree { nodes, next: ROOT + 1, read_only, device, clock }
    }

    /// Node `id`, if it is (or, taken out, still is) in the tree.
    pub fn node(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(&id)
    }

    /// Node `id`, to change, if it is (or, taken out, still is) in the tree.
    pub fn node_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        self.nodes.get_mut(&id)
    }

    /// The entries of directory `id`.
    pub fn children(&self, id: NodeId) -> Result<&BTreeMap<String, NodeId>, FsError> {
        match self.nodes.get(&id).map(|n| &n.kind) {
            Some(Kind::Dir(children)) => Ok(children),
            Some(Kind::File(_)) => Err(FsError::NotDir),
            None => Err(FsError::NotFound),
        }
    }

    /// The node at the path made of `comps` ([`components`]).
    pub fn lookup(&self, comps: &[&str]) -> Result<NodeId, FsError> {
        let mut cur = ROOT;
        for c in comps {
            cur = *self.children(cur)?.get(*c).ok_or(FsError::NotFound)?;
        }
        Ok(cur)
    }

    /// Adds `name` to directory `parent`, leaving the directory's time
    /// alone (for populating a tree).
    fn insert(&mut self, parent: NodeId, name: &str, kind: Kind) -> Result<NodeId, FsError> {
        let id = self.next;
        let now = (self.clock)();
        let Some(Node { kind: Kind::Dir(children), .. }) = self.nodes.get_mut(&parent) else {
            return Err(FsError::NotDir);
        };
        if children.contains_key(name) {
            return Err(FsError::Exists);
        }
        children.insert(name.to_string(), id);
        self.next += 1;
        self.nodes.insert(id, Node { parent, kind, modified: now });
        Ok(id)
    }

    /// Creates a file or directory (`kind`) at `comps`, whose
    /// directory must exist.
    pub fn create(&mut self, comps: &[&str], kind: Kind) -> Result<NodeId, FsError> {
        // What is there already is reported as such, even where nothing
        // can be made (as POSIX file systems do: `mkdir -p` relies on it).
        if self.lookup(comps).is_ok() {
            return Err(FsError::Exists);
        }
        if self.read_only {
            return Err(FsError::ReadOnly);
        }
        let (name, dirs) = comps.split_last().ok_or(FsError::Exists)?;
        let parent = self.lookup(dirs)?;
        let id = self.insert(parent, name, kind)?;
        self.touch(parent);
        Ok(id)
    }

    /// What there is to know of node `id` (a directory's size is its number
    /// of entries).
    pub fn stat(&self, id: NodeId) -> Result<Stat, FsError> {
        let n = self.nodes.get(&id).ok_or(FsError::NotFound)?;
        let (size, is_dir, executable) = match &n.kind {
            Kind::File(d) => (d.bytes().len() as u64, false, is_program(d.bytes())),
            Kind::Dir(c) => (c.len() as u64, true, false),
        };
        Ok(Stat {
            size,
            is_dir,
            read_only: self.read_only,
            modified: n.modified,
            inode: id,
            device: self.device,
            executable,
            socket: false,
            mode: Stat::usual_mode(is_dir, executable, self.read_only),
            links: 1,
            changed: n.modified,
            created: n.modified,
            ..Stat::default()
        })
    }

    /// Walks the subtree of `id` (itself included).
    pub fn measure(&self, id: NodeId) -> Extent {
        let mut extent = Extent::default();
        // What is still to be looked at, with how far below `id` it is.
        let mut todo = vec![(id, 0usize)];
        while let Some((n, depth)) = todo.pop() {
            let Some(node) = self.nodes.get(&n) else { continue };
            extent.depth = extent.depth.max(depth);
            match &node.kind {
                Kind::File(d) => extent.bytes = extent.bytes.saturating_add(d.bytes().len()),
                Kind::Dir(children) => todo.extend(children.iter().map(|(name, &c)| (c, depth + 1 + name.len()))),
            }
            extent.nodes += 1;
        }
        extent
    }

    /// Takes `comps` out of its directory (a directory must be empty) and
    /// returns its node. The node stays readable until it is
    /// [forgotten](Self::forget): POSIX keeps an unlinked file alive while
    /// it is open.
    pub fn unlink(&mut self, comps: &[&str]) -> Result<NodeId, FsError> {
        if self.read_only {
            return Err(FsError::ReadOnly);
        }
        let (name, dirs) = comps.split_last().ok_or(FsError::Invalid)?;
        let parent = self.lookup(dirs)?;
        let id = self.lookup(comps)?;
        if self.children(id).is_ok_and(|c| !c.is_empty()) {
            return Err(FsError::NotEmpty);
        }
        if let Some(Node { kind: Kind::Dir(children), .. }) = self.nodes.get_mut(&parent) {
            children.remove(*name);
        }
        self.touch(parent);
        Ok(id)
    }

    /// Deletes a node [unlinked](Self::unlink) before.
    pub fn forget(&mut self, id: NodeId) {
        if id != ROOT {
            self.nodes.remove(&id);
        }
    }

    /// Moves `from` to `to`. If `to` exists, the move fails with `Exists`
    /// unless `replace` is set: then `to` (a file, when `from` is a file; an
    /// empty directory, when `from` is a directory) is unlinked first and
    /// returned, to be [forgotten](Self::forget) once no longer open. A move
    /// that would take a path in the subtree beyond `MAX_PATH` is
    /// `Invalid`. Either everything happens or nothing does.
    pub fn rename(&mut self, from: &[&str], to: &[&str], replace: bool) -> Result<Option<NodeId>, FsError> {
        if self.read_only {
            return Err(FsError::ReadOnly);
        }
        let id = self.lookup(from)?;
        let (from_name, from_dirs) = from.split_last().ok_or(FsError::Invalid)?;
        let (to_name, to_dirs) = to.split_last().ok_or(FsError::Invalid)?;
        let from_parent = self.lookup(from_dirs)?;
        let to_parent = self.lookup(to_dirs)?;
        // Refuse to move a directory into itself.
        if self.is_within(to_parent, id) {
            return Err(FsError::Invalid);
        }
        let replaced = match self.children(to_parent)?.get(*to_name).copied() {
            None => None,
            // A name for itself: nothing to do.
            Some(old) if old == id => return Ok(None),
            Some(_) if !replace => return Err(FsError::Exists),
            Some(old) => {
                let kind = |n: NodeId| self.nodes.get(&n).map(|n| matches!(n.kind, Kind::Dir(_)));
                match (kind(id), kind(old)) {
                    (Some(false), Some(true)) => return Err(FsError::IsDir),
                    (Some(true), Some(false)) => return Err(FsError::NotDir),
                    (Some(true), Some(true)) if self.children(old).is_ok_and(|c| !c.is_empty()) => {
                        return Err(FsError::NotEmpty);
                    }
                    _ => {}
                }
                Some(old)
            }
        };
        // Only a longer path can take the subtree's deepest one too far.
        if length(to) > length(from) && length(to) + self.measure(id).depth > MAX_PATH {
            return Err(FsError::Invalid);
        }
        if let Some(Node { kind: Kind::Dir(c), .. }) = self.nodes.get_mut(&from_parent) {
            c.remove(*from_name);
        }
        if let Some(Node { kind: Kind::Dir(c), .. }) = self.nodes.get_mut(&to_parent) {
            c.insert(to_name.to_string(), id);
        }
        if let Some(n) = self.nodes.get_mut(&id) {
            n.parent = to_parent;
        }
        let now = (self.clock)();
        self.set_modified(from_parent, now);
        self.set_modified(to_parent, now);
        Ok(replaced)
    }

    /// Whether node `id` is `ancestor` or lies below it.
    pub fn is_within(&self, id: NodeId, ancestor: NodeId) -> bool {
        let mut cur = id;
        // Parents lead to the root in fewer steps than there are nodes.
        for _ in 0..=self.nodes.len() {
            if cur == ancestor {
                return true;
            }
            match self.nodes.get(&cur) {
                Some(n) if cur != ROOT => cur = n.parent,
                _ => return false,
            }
        }
        false
    }

    /// Sets a node's modification time to now.
    pub fn touch(&mut self, id: NodeId) {
        let now = (self.clock)();
        self.set_modified(id, now);
    }

    /// Sets a node's modification time (nanoseconds since the Unix epoch).
    pub fn set_modified(&mut self, id: NodeId, modified: u64) {
        if let Some(n) = self.nodes.get_mut(&id) {
            n.modified = modified;
        }
    }
}
