// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The tree of items: finding them by their keys, and changing them.
//!
//! A node above the leaves has a key for each node below it: the least
//! that may be under it. An item is under the last whose key is not after
//! its own. The first key is empty: what it stands for is in the node above
//! that leads to this one. So there is always a place for an item, also
//! once all that was first under a node is gone.
//!
//! What a commit wrote is never changed. The first change to a node in a
//! generation makes a copy of it in a free block, and so of every node
//! above it, up to the root.

use alloc::rc::Rc;
use alloc::vec::Vec;

use proto::fs::FsError;

use super::{Attempt, Home, Page, Pointer, Waiting, Wanted, array, node, zeros};

/// What an item is, the ninth byte of its key. (5 is kept for a file's
/// attributes.)
pub const DETAILS: u8 = 1;
pub const NAME: u8 = 2;
pub const SMALL: u8 = 3;
pub const RUN: u8 = 4;
pub const CLEAR: u8 = 6;
pub const SHARED: u8 = 7;
/// The object that the items of no file are under.
pub const HOME: u64 = 0;

/// The most levels of nodes. A tree of so many holds more than any disk.
pub const LEVELS: u8 = 16;
/// Bytes used in a node that is small enough to be joined with another,
/// and the most in one that two were joined in.
const FEW: usize = node::ROOM / 3;
const JOINED: usize = node::ROOM * 4 / 5;

/// An item's key and its value.
pub type Item = (Vec<u8>, Vec<u8>);
/// The second half of a node that was divided, and the least key that may
/// be in it.
type Half = (Vec<u8>, Pointer);

/// The key of an item: the object it is of, its kind, and what tells it
/// from others of that kind.
pub fn key(object: u64, kind: u8, rest: &[u8]) -> Vec<u8> {
    let mut key = Vec::with_capacity(9 + rest.len());
    key.extend(object.to_be_bytes());
    key.push(kind);
    key.extend(rest);
    key
}

/// The object, the kind and the rest of a key.
pub fn split(key: &[u8]) -> Option<(u64, u8, &[u8])> {
    (key.len() >= 9).then(|| (u64::from_be_bytes(array(key, 0)), key[8], &key[9..]))
}

/// A leaf, as a search came to it.
pub struct Leaf {
    pub page: Rc<Page>,
    /// The blocks on the way to it from the root, its own the last.
    way: [u64; LEVELS as usize],
    levels: usize,
    /// The least key that may be in it, and the least that is in the next;
    /// `None` in the first leaf, and in the last.
    low: Option<Edge>,
    high: Option<Edge>,
}

impl Leaf {
    pub fn way(&self) -> &[u64] {
        &self.way[..self.levels]
    }
}

/// A key in a node.
struct Edge(Rc<Page>, usize);

impl Edge {
    fn key(&self) -> &[u8] {
        node::key(&self.0, self.1)
    }
}

/// Which node below this one has `key`, or would.
fn below(page: &Page, key: &[u8]) -> usize {
    node::find(page, key).unwrap_or_else(|i| i.saturating_sub(1))
}

fn item(page: &Page, i: usize) -> Item {
    (node::key(page, i).to_vec(), node::value(page, i).to_vec())
}

impl Home {
    /// The leaf that has `key`, or would; if `before`, the one that has
    /// what comes right before it.
    pub(super) fn leaf(&mut self, waiting: &mut Waiting, key: &[u8], before: bool) -> Attempt<Leaf> {
        let (mut pointer, mut way, mut levels) = (self.root, [0; LEVELS as usize], 0);
        let (mut low, mut high) = (None::<Edge>, None::<Edge>);
        for level in (0..=self.level).rev() {
            let page = self.block(waiting, Wanted::node(pointer, level))?;
            // Only an empty tree has a node with nothing in it. With this
            // no node is come to twice, whatever a disk holds, so that
            // every walk through the tree ends.
            let is_empty = node::count(&page) == 0 && self.level > 0;
            if is_empty || !node::is_within(&page, low.as_ref().map_or(&[], Edge::key), high.as_ref().map(Edge::key)) {
                return Err(FsError::Io.into());
            }
            way[levels] = pointer.block;
            levels += 1;
            if level == 0 {
                return Ok(Leaf { page, way, levels, low, high });
            }
            let i = match node::find(&page, key) {
                Ok(i) if !before => i,
                Ok(i) | Err(i) => i.saturating_sub(1),
            };
            pointer = node::pointer(&page, i);
            if i + 1 < node::count(&page) {
                high = Some(Edge(page.clone(), i + 1));
            }
            if i > 0 {
                low = Some(Edge(page, i));
            }
        }
        Err(FsError::Io.into())
    }

    /// The value of the item with this key.
    pub(super) fn get(&mut self, waiting: &mut Waiting, key: &[u8]) -> Attempt<Option<Vec<u8>>> {
        let leaf = self.leaf(waiting, key, false)?;
        Ok(node::find(&leaf.page, key).ok().map(|i| node::value(&leaf.page, i).to_vec()))
    }

    /// The first item after `key`, or with it if `inclusive`.
    pub(super) fn next(&mut self, waiting: &mut Waiting, key: &[u8], inclusive: bool) -> Attempt<Option<Item>> {
        let leaf = self.leaf(waiting, key, false)?;
        let i = match node::find(&leaf.page, key) {
            Ok(i) => i + usize::from(!inclusive),
            Err(i) => i,
        };
        if i < node::count(&leaf.page) {
            return Ok(Some(item(&leaf.page, i)));
        }
        let Some(high) = leaf.high else { return Ok(None) };
        let leaf = self.leaf(waiting, high.key(), false)?;
        Ok(Some(item(&leaf.page, 0)))
    }

    /// The last item before `key`, or with it if `inclusive`.
    pub(super) fn last(&mut self, waiting: &mut Waiting, key: &[u8], inclusive: bool) -> Attempt<Option<Item>> {
        let leaf = self.leaf(waiting, key, false)?;
        let i = match node::find(&leaf.page, key) {
            Ok(i) => i + usize::from(inclusive),
            Err(i) => i,
        };
        if i > 0 {
            return Ok(Some(item(&leaf.page, i - 1)));
        }
        let Some(low) = leaf.low else { return Ok(None) };
        let leaf = self.leaf(waiting, low.key(), true)?;
        Ok(Some(item(&leaf.page, node::count(&leaf.page) - 1)))
    }

    // Changes. The nodes on an item's way are in memory, and there is room
    // for new ones (`Operation::nodes`): an error is a broken rule.

    /// Puts an item in, or gives it another value.
    pub(super) fn put(&mut self, key: &[u8], value: &[u8]) -> Result<(), FsError> {
        let (root, half) = self.put_below(self.root, self.level, key, value)?;
        self.root = root;
        if let Some((edge, second)) = half {
            let top = self.make_node(self.level + 1)?;
            let page = self.made_mut(top)?;
            if !node::push(page, &[], &root.bytes()) || !node::push(page, &edge, &second.bytes()) {
                return Err(FsError::Io);
            }
            self.root = top;
            self.level += 1;
        }
        Ok(())
    }

    /// Puts an item in below a node: the node as it is then, and its second
    /// half if it was divided.
    fn put_below(
        &mut self,
        pointer: Pointer,
        level: u8,
        key: &[u8],
        value: &[u8],
    ) -> Result<(Pointer, Option<Half>), FsError> {
        let pointer = self.own(pointer, level)?;
        let page = self.made_mut(pointer)?;
        if level == 0 {
            let i = match node::find(page, key) {
                Ok(i) if node::value(page, i).len() == value.len() => {
                    node::value_mut(page, i).copy_from_slice(value);
                    return Ok((pointer, None));
                }
                Ok(i) => {
                    node::remove(page, i);
                    i
                }
                Err(i) => i,
            };
            return Ok((pointer, self.insert(pointer, i, key, value)?));
        }
        let i = below(page, key);
        let child = node::pointer(page, i);
        let (child, half) = self.put_below(child, level - 1, key, value)?;
        node::value_mut(self.made_mut(pointer)?, i).copy_from_slice(&child.bytes());
        let half = match half {
            Some((edge, second)) => self.insert(pointer, i + 1, &edge, &second.bytes())?,
            None => None,
        };
        Ok((pointer, half))
    }

    /// Puts an item in as item `i` of a node, which is divided if it has no
    /// room: then its second half.
    fn insert(&mut self, pointer: Pointer, i: usize, key: &[u8], value: &[u8]) -> Result<Option<Half>, FsError> {
        if node::insert(self.made_mut(pointer)?, i, key, value) {
            return Ok(None);
        }
        let old = self.made(pointer)?;
        let level = node::level(&old);
        let mut items: Vec<_> = (0..node::count(&old)).map(|i| (node::key(&old, i), node::value(&old, i))).collect();
        items.insert(i, (key, value));
        let count = middle(&items, i);
        let (first, second) = items.split_at_mut(count);
        let (Some((last, _)), Some((next, _))) = (first.last(), second.first_mut()) else { return Err(FsError::Io) };
        // Above the leaves the key goes up, and an empty one stays.
        let edge = if level == 0 { shortest(last, next) } else { core::mem::take(next).to_vec() };
        let other = self.make_node(level)?;
        for (pointer, items) in [(pointer, first), (other, second)] {
            let page = self.made_mut(pointer)?;
            node::clear(page, level, pointer.generation, pointer.block);
            if !items.iter().all(|(key, value)| node::push(page, key, value)) {
                return Err(FsError::Io);
            }
        }
        Ok(Some((edge, other)))
    }

    /// Takes an item out, if there is one with this key.
    pub(super) fn remove(&mut self, key: &[u8]) -> Result<(), FsError> {
        match self.remove_below(self.root, self.level, key)? {
            Some(root) => self.root = root,
            None => (self.root, self.level) = (self.make_node(0)?, 0),
        }
        // A root with one node below it is not needed. (One that is not in
        // memory waits for another time.)
        while self.level > 0
            && let Some(page) = self.cache.get(&Wanted::node(self.root, self.level))
            && node::count(&page) == 1
        {
            self.let_go(self.root.block, 1)?;
            (self.root, self.level) = (node::pointer(&page, 0), self.level - 1);
        }
        Ok(())
    }

    /// Takes an item out from below a node: the node as it is then, or
    /// `None` if nothing is left in it.
    fn remove_below(&mut self, pointer: Pointer, level: u8, key: &[u8]) -> Result<Option<Pointer>, FsError> {
        let pointer = self.own(pointer, level)?;
        let page = self.made_mut(pointer)?;
        if level == 0 {
            if let Ok(i) = node::find(page, key) {
                node::remove(page, i);
            }
        } else {
            let i = below(page, key);
            let child = node::pointer(page, i);
            match self.remove_below(child, level - 1, key)? {
                Some(child) => {
                    node::value_mut(self.made_mut(pointer)?, i).copy_from_slice(&child.bytes());
                    self.join(pointer, i)?;
                }
                None => {
                    let page = self.made_mut(pointer)?;
                    if i == 0 && node::count(page) > 1 {
                        // The next is the first then, and its key empty.
                        let next = node::pointer(page, 1);
                        node::value_mut(page, 0).copy_from_slice(&next.bytes());
                        node::remove(page, 1);
                    } else {
                        node::remove(page, i);
                    }
                }
            }
        }
        if node::count(self.made_mut(pointer)?) > 0 {
            return Ok(Some(pointer));
        }
        self.let_go(pointer.block, 1)?;
        Ok(None)
    }

    /// Joins node `i` below another, which has just been changed, with one
    /// beside it, if it has become small and both fit in one. This only
    /// saves room, so it takes none, and does not wait for a node that is
    /// not in memory.
    fn join(&mut self, above: Pointer, i: usize) -> Result<(), FsError> {
        let page = self.made(above)?;
        let level = node::level(&page) - 1;
        let pointer = node::pointer(&page, i);
        let ours = self.made(pointer)?;
        if node::used(&ours) > FEW {
            return Ok(());
        }
        let count = node::count(&page);
        let beside = [i + 1, i.wrapping_sub(1)].into_iter().filter(|&j| j < count).find_map(|j| {
            let other = self.cache.get(&Wanted::node(node::pointer(&page, j), level))?;
            let high = (j + 1 < count).then(|| node::key(&page, j + 1));
            let is_placed = node::is_within(&other, node::key(&page, j), high);
            let fits = is_placed && node::used(&ours) + node::used(&other) <= JOINED;
            fits.then_some((j, other))
        });
        let Some((j, other)) = beside else { return Ok(()) };
        let (first, second) = if i < j { (&ours, &other) } else { (&other, &ours) };
        let joined = self.made_mut(pointer)?;
        node::clear(joined, level, pointer.generation, pointer.block);
        node::copy(first, joined);
        // Above the leaves, the first key of the second is no longer the
        // first: what it stands for takes its place.
        let edge = node::key(&page, i.max(j));
        for x in 0..node::count(second) {
            let key = if x == 0 && level > 0 { edge } else { node::key(second, x) };
            if !node::push(joined, key, node::value(second, x)) {
                return Err(FsError::Io);
            }
        }
        self.let_go(node::pointer(&page, j).block, 1)?;
        let page = self.made_mut(above)?;
        node::value_mut(page, i.min(j)).copy_from_slice(&pointer.bytes());
        node::remove(page, i.max(j));
        Ok(())
    }

    /// The node as this generation may change it: itself, if this
    /// generation made it, or else a copy, in place of it.
    fn own(&mut self, pointer: Pointer, level: u8) -> Result<Pointer, FsError> {
        if pointer.generation == self.generation {
            return Ok(pointer);
        }
        let old = self.cache.get(&Wanted::node(pointer, level)).ok_or(FsError::Io)?;
        let new = self.make_node(level)?;
        node::copy(&old, self.made_mut(new)?);
        self.let_go(pointer.block, 1)?;
        Ok(new)
    }

    /// A new node, with nothing in it.
    pub(super) fn make_node(&mut self, level: u8) -> Result<Pointer, FsError> {
        let (block, _) = self.space.take(self.node_at, 1).ok_or(FsError::NoSpace)?;
        self.node_at = block + 1;
        let mut page = zeros();
        node::clear(Rc::make_mut(&mut page), level, self.generation, block);
        self.cache.add_node(block, page);
        Ok(Pointer { block, generation: self.generation, sum: 0 })
    }

    /// A node that this generation made.
    pub(super) fn made(&self, pointer: Pointer) -> Result<Rc<Page>, FsError> {
        self.cache.page(pointer.block).cloned().ok_or(FsError::Io)
    }

    /// The same, to change.
    pub(super) fn made_mut(&mut self, pointer: Pointer) -> Result<&mut Page, FsError> {
        self.cache.made_mut(pointer.block).ok_or(FsError::Io)
    }

    /// Lets go of blocks that hold nothing any more.
    pub(super) fn let_go(&mut self, start: u64, count: u64) -> Result<(), FsError> {
        for block in start..start + count {
            self.cache.remove(block);
            self.unwritten.remove(&block);
        }
        if self.space.give(start, count, self.generation) { Ok(()) } else { Err(FsError::Io) }
    }
}

/// How many items stay in the first half of a node that is divided for
/// item `i`. One that grows at its end stays full, as what comes next goes
/// after it too.
fn middle(items: &[(&[u8], &[u8])], i: usize) -> usize {
    let size = |(key, value): &(&[u8], &[u8])| node::size(key, value);
    let all: usize = items.iter().map(size).sum();
    let most = if i + 1 == items.len() { all - size(&items[i]) } else { all / 2 };
    let mut sum = 0;
    items
        .iter()
        .take_while(|item| {
            sum += size(item);
            sum <= most
        })
        .count()
}

/// The shortest key after `last` that is not after `next`.
fn shortest(last: &[u8], next: &[u8]) -> Vec<u8> {
    let same = last.iter().zip(next).take_while(|(a, b)| a == b).count();
    next[..next.len().min(same + 1)].to_vec()
}
