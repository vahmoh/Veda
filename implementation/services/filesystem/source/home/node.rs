// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! A node of the tree: one block of items in the order of their keys.
//!
//! Its head is 24 bytes: the node's level (0: a leaf), how many items it
//! has, where they begin, how many bytes of removed ones lie among them,
//! the generation that wrote it, and its own block. After the head comes a
//! slot of two bytes for each item, which says where it is. The items fill
//! the block from its end downwards, each the length of its key and of its
//! value (two bytes each), then both.
//!
//! What was read from a disk is used once [`is_valid`] has found all of
//! this right; the other functions rely on it.

use super::{BLOCK, Page, Pointer, set, u16_at, u64_at};

const HEAD: usize = 24;
/// Where the numbers in the head are, besides the level at 0.
const COUNT: usize = 2;
const LOW: usize = 4;
const REMOVED: usize = 6;
const GENERATION: usize = 8;
const OWN: usize = 16;

/// Bytes a node has for items and their slots.
pub const ROOM: usize = BLOCK - HEAD;
/// The most an item takes, its slot included: four fit in any node, so one
/// that is divided has room for one more in either half.
pub const MOST_ITEM: usize = ROOM / 4;
/// The longest key: a name's, 255 bytes after an object and a kind.
pub const MOST_KEY: usize = 9 + 255;

/// Makes `page` a node with no items.
pub fn clear(page: &mut Page, level: u8, generation: u64, block: u64) {
    page.fill(0);
    page[0] = level;
    set(page, LOW, &(BLOCK as u16).to_le_bytes());
    set(page, GENERATION, &generation.to_le_bytes());
    set(page, OWN, &block.to_le_bytes());
}

pub fn level(page: &Page) -> u8 {
    page[0]
}

/// How many items it has.
pub fn count(page: &Page) -> usize {
    u16_at(page, COUNT).into()
}

pub fn generation(page: &Page) -> u64 {
    u64_at(page, GENERATION)
}

/// Where item `i` is.
fn slot(page: &Page, i: usize) -> usize {
    u16_at(page, HEAD + 2 * i).into()
}

/// The lengths of the key and the value of the item at `at`.
fn lengths(page: &Page, at: usize) -> (usize, usize) {
    (u16_at(page, at).into(), u16_at(page, at + 2).into())
}

pub fn key(page: &Page, i: usize) -> &[u8] {
    let at = slot(page, i);
    &page[at + 4..][..lengths(page, at).0]
}

pub fn value(page: &Page, i: usize) -> &[u8] {
    let at = slot(page, i);
    let (key, value) = lengths(page, at);
    &page[at + 4 + key..][..value]
}

/// The value of item `i`, to write another of the same length over.
pub fn value_mut(page: &mut Page, i: usize) -> &mut [u8] {
    let at = slot(page, i);
    let (key, value) = lengths(page, at);
    &mut page[at + 4 + key..][..value]
}

/// The node that item `i` of a node above the leaves leads to.
pub fn pointer(page: &Page, i: usize) -> Pointer {
    Pointer::read(value(page, i))
}

/// Bytes an item takes, its slot included.
pub fn size(key: &[u8], value: &[u8]) -> usize {
    2 + 4 + key.len() + value.len()
}

/// Bytes that no item takes.
fn free(page: &Page) -> usize {
    usize::from(u16_at(page, LOW)) - (HEAD + 2 * count(page)) + usize::from(u16_at(page, REMOVED))
}

/// Bytes that its items take.
pub fn used(page: &Page) -> usize {
    ROOM - free(page)
}

/// The item with this key, or else where it would be.
pub fn find(page: &Page, wanted: &[u8]) -> Result<usize, usize> {
    let (mut low, mut high) = (0, count(page));
    while low < high {
        let middle = (low + high) / 2;
        match key(page, middle).cmp(wanted) {
            core::cmp::Ordering::Equal => return Ok(middle),
            core::cmp::Ordering::Less => low = middle + 1,
            core::cmp::Ordering::Greater => high = middle,
        }
    }
    Err(low)
}

/// Whether its keys are all from `low` on, and before `high`: above the
/// leaves, those after the first, which is empty.
pub fn is_within(page: &Page, low: &[u8], high: Option<&[u8]>) -> bool {
    let (first, count) = (usize::from(level(page) > 0), count(page));
    count <= first || (key(page, first) >= low && high.is_none_or(|high| key(page, count - 1) < high))
}

/// Puts an item in as item `i`; false if there is no room for it.
#[must_use]
pub fn insert(page: &mut Page, i: usize, key: &[u8], value: &[u8]) -> bool {
    let size = size(key, value);
    if free(page) < size {
        return false;
    }
    let count = count(page);
    if usize::from(u16_at(page, LOW)) - (HEAD + 2 * count) < size {
        // The room is among the items: they are moved together.
        let old = *page;
        clear(page, level(&old), generation(&old), u64_at(&old, OWN));
        copy(&old, page);
    }
    let low = usize::from(u16_at(page, LOW)) - (size - 2);
    set(page, low, &(key.len() as u16).to_le_bytes());
    set(page, low + 2, &(value.len() as u16).to_le_bytes());
    set(page, low + 4, key);
    set(page, low + 4 + key.len(), value);
    page.copy_within(HEAD + 2 * i..HEAD + 2 * count, HEAD + 2 * i + 2);
    set(page, HEAD + 2 * i, &(low as u16).to_le_bytes());
    set(page, COUNT, &(count as u16 + 1).to_le_bytes());
    set(page, LOW, &(low as u16).to_le_bytes());
    true
}

/// Puts an item in after the others; false if there is no room for it.
#[must_use]
pub fn push(page: &mut Page, key: &[u8], value: &[u8]) -> bool {
    insert(page, count(page), key, value)
}

/// Copies every item of `from` to `to`, a node with none.
pub fn copy(from: &Page, to: &mut Page) {
    for i in 0..count(from) {
        let fits = push(to, key(from, i), value(from, i));
        debug_assert!(fits, "the items of one node fit in another");
    }
}

/// Takes item `i` out.
pub fn remove(page: &mut Page, i: usize) {
    let (key, value) = lengths(page, slot(page, i));
    let count = count(page);
    page.copy_within(HEAD + 2 * i + 2..HEAD + 2 * count, HEAD + 2 * i);
    set(page, HEAD + 2 * (count - 1), &[0; 2]);
    set(page, COUNT, &(count as u16 - 1).to_le_bytes());
    let removed = u16_at(page, REMOVED) + (4 + key + value) as u16;
    set(page, REMOVED, &removed.to_le_bytes());
}

/// Whether what was read from `block` is the node of this level and
/// generation, and may be used: each item lies inside the block and is no
/// larger than one may be, their keys are in order, and those of a node
/// above the leaves lead to nodes no newer than itself, the first with an
/// empty key.
pub fn is_valid(page: &Page, wanted_level: u8, wanted_generation: u64, block: u64) -> bool {
    if level(page) != wanted_level || generation(page) != wanted_generation || u64_at(page, OWN) != block {
        return false;
    }
    let (count, low) = (count(page), u16_at(page, LOW).into());
    if HEAD + 2 * count > low || low > BLOCK {
        return false;
    }
    let mut bytes = usize::from(u16_at(page, REMOVED));
    for i in 0..count {
        let at = slot(page, i);
        if at < low || at + 4 > BLOCK {
            return false;
        }
        let (key_length, value_length) = lengths(page, at);
        let length = 4 + key_length + value_length;
        if at + length > BLOCK || 2 + length > MOST_ITEM || key_length > MOST_KEY {
            return false;
        }
        if wanted_level > 0 && (value_length != Pointer::BYTES || pointer(page, i).generation > wanted_generation) {
            return false;
        }
        let is_placed = if i > 0 { key(page, i - 1) < key(page, i) } else { wanted_level == 0 || key_length == 0 };
        if !is_placed {
            return false;
        }
        bytes += length;
    }
    bytes == BLOCK - low
}

#[cfg(test)]
#[path = "../../../../../verification/unit/services/filesystem/home/node/tests.rs"]
mod tests;
