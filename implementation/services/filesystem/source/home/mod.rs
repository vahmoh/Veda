// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! A home kept on its disk (`documentation/FILESYSTEM.md`): a file is read
//! when it is asked for, and a save writes only what changed. Without a
//! disk it is the same in memory, and is never saved.
//!
//! The disk is blocks of 4 KiB. One tree of items in the order of their
//! keys holds everything but larger files' contents, and what points to a
//! block has its checksum. A save, a *commit*, never writes over what the
//! last one wrote, so a power cut leaves the one or the other, whole.
//!
//! What is stored, from the disk up:
//!
//! * [`superblock`]: the two blocks that say where the rest is, and the
//!   guard, which keeps older versions of Veda off the disk.
//! * [`node`]: a node of the tree, one block of items.
//! * [`space`]: which blocks are in use, and [`maps`]: that on the disk.
//!
//! What is done with it:
//!
//! * [`start`]: a new home, and one that is opened.
//! * [`cache`]: the blocks in memory.
//! * [`items`]: finding items in the tree, and changing them.
//! * [`operation`]: one request, whose changes are worked out first and
//!   then all made, so that it can wait for the disk without holding up
//!   others: a block that it lacks is asked for, and it runs again.
//! * [`files`]: directories, and what is known of each file.
//! * [`contents`]: files' contents, and the blocks that copies share.
//! * [`commit`]: a save.
//!
//! The disk is not trusted. A checksum finds accidents, not what someone
//! wrote to do harm, so every number is checked before it is used, and
//! what is wrong gives an error: a panic would end the file system, and
//! with it Veda.

use alloc::collections::BTreeSet;
use alloc::rc::Rc;
use alloc::vec::Vec;

use proto::fs::FsError;

use crate::slots::{Disk, SECTOR};

mod cache;
mod commit;
mod contents;
mod cover;
mod files;
mod items;
mod maps;
mod node;
mod operation;
mod space;
mod start;
mod superblock;

#[cfg(test)]
#[path = "../../../../../verification/unit/services/filesystem/home/tests/mod.rs"]
pub(crate) mod tests;

pub use cache::{Left, Wanted};
pub use commit::Step;
pub use cover::{Cover, Covered};
pub use files::{Details, Entry, Kind, ROOT};
pub use operation::{Operation, Waiting};
pub(crate) use space::GROUP;
pub use start::{Opened, Unopened};

use cache::Cache;
use encryption::Lock;
use maps::Maps;
use space::Space;

/// Bytes in a block.
pub const BLOCK: usize = 4096;
/// Sectors in a block.
const SECTORS: usize = BLOCK / SECTOR;
/// Items that a removal takes out of the tree at once, at the most. Each
/// may be a run of 32 blocks, and each of these have a record of its own of
/// how many files use it.
const FEW: usize = 8;
/// Blocks in a transfer.
const TRANSFER: usize = proto::block::MAX_BUFFERED as usize / BLOCK;

/// The bytes of a block.
pub type Page = [u8; BLOCK];

/// Why an operation was not done. It has then changed nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// Blocks that it needs are not in memory
    /// ([`Waiting::wanted`](operation::Waiting::wanted)): it is run again
    /// once they are.
    Wait,
    /// It cannot be done.
    Failed(FsError),
}

impl From<FsError> for Stop {
    fn from(error: FsError) -> Stop {
        Stop::Failed(error)
    }
}

/// What a step of an operation comes to.
pub type Attempt<T> = Result<T, Stop>;

/// A home on its disk.
pub struct Home {
    /// Blocks of the disk that it was made for.
    blocks: u64,
    /// The home's number, which tells it from others.
    id: [u8; 16],
    /// What its key is locked in, if it is encrypted.
    lock: Option<Lock>,
    /// The generation being made. The one before is on the disk, or on its
    /// way there.
    generation: u64,
    root: Pointer,
    /// The root's level: 0 if it is a leaf.
    level: u8,
    /// The next object's number.
    next_object: u64,
    space: Space,
    maps: Maps,
    cache: Cache,
    /// The blocks of contents that no one has been given to write, and
    /// those that someone has, and that may not be on the disk.
    unwritten: BTreeSet<u64>,
    early: BTreeSet<u64>,
    /// Where the next node goes, and the next file's contents, if there is
    /// room there.
    node_at: u64,
    contents_at: u64,
    /// The blocks that the commit under way writes, if one is.
    sealed: Option<Vec<u64>>,
    /// Whether the next superblock goes to the last block, not the first.
    last_is_next: bool,
    /// Something changed since the last commit.
    changed: bool,
    /// The guard is on the disk, or on its way there.
    guarded: bool,
    /// It can be read, and no more ([`is_read_only`](Self::is_read_only)).
    read_only: bool,
    /// Something may be on the list to clear that was not there before.
    has_to_clear: bool,
    /// The drive is told of runs of so many free blocks and more.
    trim: u64,
}

/// What leads to a node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Pointer {
    block: u64,
    /// The generation that wrote it.
    generation: u64,
    /// Its CRC-32 (0 until the commit that writes it).
    sum: u32,
}

impl Pointer {
    const BYTES: usize = 20;

    fn read(bytes: &[u8]) -> Pointer {
        Pointer { block: u64_at(bytes, 0), generation: u64_at(bytes, 8), sum: u32_at(bytes, 16) }
    }

    fn bytes(self) -> [u8; Pointer::BYTES] {
        let mut bytes = [0; Pointer::BYTES];
        set(&mut bytes, 0, &self.block.to_le_bytes());
        set(&mut bytes, 8, &self.generation.to_le_bytes());
        set(&mut bytes, 16, &self.sum.to_le_bytes());
        bytes
    }
}

impl Home {
    /// Whether it can be read, and no more: too much of it is damaged, or a
    /// newer version of Veda made it. Or something wrong was found as it was
    /// changed: then it has to be opened again to be as of the last commit.
    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    /// Has it read from now on, and no more.
    pub fn only_read(&mut self) {
        self.read_only = true;
    }

    /// What the home's key is locked in, if it is encrypted ([`Cover`]).
    pub fn lock(&self) -> Option<&Lock> {
        self.lock.as_ref()
    }

    /// Has the home's key locked in `lock` from the next commit on, which is
    /// to be the first, but for a home that is encrypted already. As each
    /// commit writes one of the two superblocks, both have it after the
    /// second.
    pub fn set_lock(&mut self, lock: Lock) {
        self.lock = Some(lock);
        self.changed = true;
    }

    /// How many blocks it has, the home's own among them.
    pub fn blocks(&self) -> u64 {
        self.blocks
    }

    /// Whether something was put on the list to clear since this was last
    /// asked, or, the first time, may be left on it.
    pub fn take_to_clear(&mut self) -> bool {
        core::mem::take(&mut self.has_to_clear)
    }

    /// Blocks that can be taken, besides the room kept for removals.
    pub fn free(&self) -> u64 {
        self.space.free().saturating_sub(self.reserve())
    }

    /// Blocks let go that the next two commits make free: an operation that
    /// found no room may find some after them.
    pub fn held(&self) -> u64 {
        self.space.held()
    }

    /// Room that only removals may use, so that a full disk can be emptied.
    fn reserve(&self) -> u64 {
        (self.blocks / 128).clamp(128, 1 << 16)
    }

    /// Whether removals have to go in the smallest steps, so that there is
    /// always room for one.
    fn is_nearly_full(&self) -> bool {
        self.space.free() < 4 * self.reserve()
    }

    /// How many items a removal takes out of the tree at once, of `most`.
    fn at_once(&self, most: usize) -> usize {
        if self.is_nearly_full() { 1 } else { most.min(FEW) }
    }

    /// Whether these blocks may hold nodes and contents: they are on the
    /// disk, and none is the home's own.
    fn is_usable(&self, start: u64, count: u64) -> bool {
        let Some(end) = start.checked_add(count) else { return false };
        let is_on_disk = count > 0 && end <= self.blocks;
        is_on_disk && self.fixed().into_iter().all(|(own, len)| end <= own || own + len <= start)
    }

    /// Whether block `block` of a home of `blocks` blocks is one that is
    /// never encrypted: the superblocks, the guard, and the block that stays
    /// zeros.
    fn is_plain(block: u64, blocks: u64) -> bool {
        block < 2 || block == blocks / 2 || block + 1 >= blocks
    }

    /// The runs of blocks that are the home's own, whatever is stored: the
    /// superblocks and the guard, the block that stays zeros, and the maps.
    fn fixed(&self) -> [(u64, u64); 4] {
        [(0, 2), (self.blocks / 2, 1), (self.blocks - 1, 1), (self.maps.at(), self.maps.len())]
    }

    /// Something no rule of the format allows was found as changes were
    /// made: what is in memory may be wrong, and is not written any more.
    /// The disk keeps what it has.
    fn spoil(&mut self) {
        self.read_only = true;
    }
}

/// A block's bytes in memory of their own; `None` if they are not a block's.
pub(crate) fn page(bytes: &[u8]) -> Option<Rc<Page>> {
    Rc::<[u8]>::from(bytes).try_into().ok()
}

/// A block of zeros.
fn zeros() -> Rc<Page> {
    Rc::new([0; BLOCK])
}

/// Reads one block; `None` if the disk does not give it. It is asked twice:
/// a drive that had to be started again fails what it was asked, and not
/// what it is asked then.
fn read_block(disk: &dyn Disk, block: u64) -> Option<Rc<Page>> {
    let read = || disk.read(block.checked_mul(SECTORS as u64)?, SECTORS).ok();
    page(&read().or_else(read)?)
}

/// Reads `count` blocks that follow one another, a transfer's worth at
/// most, and each alone if the disk does not give them together.
fn read_blocks(disk: &dyn Disk, block: u64, count: usize) -> Vec<Option<Rc<Page>>> {
    match disk.read(block * SECTORS as u64, count * SECTORS) {
        Ok(bytes) if bytes.len() == count * BLOCK => bytes.chunks(BLOCK).map(page).collect(),
        _ => (block..).take(count).map(|block| read_block(disk, block)).collect(),
    }
}

/// The checksum of a block, or of what it holds.
fn checksum(bytes: &[u8]) -> u32 {
    crc32fast::hash(bytes)
}

/// `N` bytes at `at`, which are there.
fn array<const N: usize>(bytes: &[u8], at: usize) -> [u8; N] {
    bytes[at..at + N].try_into().unwrap_or([0; N])
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes(array(bytes, at))
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(array(bytes, at))
}

fn u64_at(bytes: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(array(bytes, at))
}

/// Writes `value` over the bytes at `at`.
fn set(bytes: &mut [u8], at: usize, value: &[u8]) {
    bytes[at..at + value.len()].copy_from_slice(value);
}
