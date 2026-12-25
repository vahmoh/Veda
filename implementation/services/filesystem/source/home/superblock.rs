// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The superblocks, which say where everything is, and the guard.
//!
//! The first block and the last each hold a superblock, and commits write
//! them in turn. The newer counts, if what it leads to is whole.
//!
//! The second block is the *guard*: a header of the format before this one
//! ([`crate::slots`]), damaged on purpose. A version of Veda that knows only
//! that format takes it for a home it cannot read, and never writes the
//! disk.

use alloc::rc::Rc;
use alloc::vec::Vec;

use encryption::Lock;
use encryption::superblock::{ENCRYPTED, LOCK, MAGIC, TO_READ};

use super::items::LEVELS;
use super::maps::{Maps, Place};
use super::space::GROUP;
use super::{BLOCK, Page, Pointer, array, checksum, set, u16_at, u32_at, u64_at, zeros};

/// Where its numbers are, but for those that whoever looks for the lock has
/// to know too ([`encryption::superblock`]).
const SUM: usize = 8;
const TO_WRITE: usize = 14;
const GENERATION: usize = 16;
const BLOCKS: usize = 24;
const ID: usize = 32;
const TIME: usize = 48;
const NEXT_OBJECT: usize = 56;
const ROOT: usize = 64;
const LEVEL: usize = 84;
const MAPS: usize = 88;
const GROUP_SIZE: usize = 96;
const TABLES: usize = 1024;
/// Bytes of a table's entry: its CRC-32 (4), its place (2), zeros (2).
const TABLE: usize = 8;

/// The most tables that it has room for.
const MOST_TABLES: u64 = ((BLOCK - TABLES) / TABLE) as u64;
/// The fewest blocks of a home, 1 MiB: with fewer, what is kept free would
/// be all there is.
const FEWEST_BLOCKS: u64 = 256;
/// Numbers that only grow stay under this: none ever comes near it.
const MOST: u64 = 1 << 62;

/// What a superblock says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Superblock {
    pub generation: u64,
    /// Blocks of the home, which may be fewer than the disk has now.
    pub blocks: u64,
    pub id: [u8; 16],
    /// What the home's key is locked in, if it is encrypted.
    pub lock: Option<Lock>,
    /// When what it leads to was saved, in nanoseconds of UTC since 1970.
    pub time: i64,
    pub next_object: u64,
    pub root: Pointer,
    pub level: u8,
    /// The first block of the maps, the blocks each bitmap covers, and
    /// where the tables are.
    pub maps_at: u64,
    pub group: u32,
    pub tables: Vec<Place>,
}

/// What this version can do with a home, by the features its superblock
/// says have to be known. Encryption is the one that this version knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Known {
    All,
    /// Enough to read it.
    ToRead,
    None,
}

/// How many groups of `group` blocks a home of so many has; `None` if it
/// cannot be of this size.
pub fn groups(blocks: u64, group: u32) -> Option<u64> {
    let good = (FEWEST_BLOCKS..MOST).contains(&blocks) && (64..=GROUP).contains(&group) && group.is_multiple_of(64);
    let groups = good.then(|| blocks.div_ceil(group.into()))?;
    (Maps::tables_for(groups) <= MOST_TABLES).then_some(groups)
}

impl Superblock {
    pub fn page(&self) -> Rc<Page> {
        let mut page = zeros();
        let bytes = Rc::make_mut(&mut page);
        set(bytes, 0, &MAGIC);
        set(bytes, GENERATION, &self.generation.to_le_bytes());
        set(bytes, BLOCKS, &self.blocks.to_le_bytes());
        set(bytes, ID, &self.id);
        if let Some(lock) = &self.lock {
            set(bytes, TO_READ, &ENCRYPTED.to_le_bytes());
            set(bytes, LOCK, lock.bytes());
        }
        set(bytes, TIME, &self.time.to_le_bytes());
        set(bytes, NEXT_OBJECT, &self.next_object.to_le_bytes());
        set(bytes, ROOT, &self.root.bytes());
        bytes[LEVEL] = self.level;
        set(bytes, MAPS, &self.maps_at.to_le_bytes());
        set(bytes, GROUP_SIZE, &self.group.to_le_bytes());
        for (i, table) in self.tables.iter().enumerate() {
            set(bytes, TABLES + TABLE * i, &table.sum.to_le_bytes());
            set(bytes, TABLES + TABLE * i + 4, &table.place.to_le_bytes());
        }
        let sum = checksum(bytes);
        set(bytes, SUM, &sum.to_le_bytes());
        page
    }

    /// What the superblock in `page` says, and whether this version knows
    /// what it needs; `None` if there is none, if it is damaged, or if it
    /// is of a home that the `blocks` blocks of the disk do not hold.
    pub fn read(page: &Page, blocks: u64) -> Option<(Superblock, Known)> {
        if page[..8] != MAGIC {
            return None;
        }
        let mut summed = *page;
        summed[SUM..SUM + 4].fill(0);
        if checksum(&summed) != u32_at(page, SUM) {
            return None;
        }
        let known = match (u16_at(page, TO_READ) & !ENCRYPTED, u16_at(page, TO_WRITE)) {
            (0, 0) => Known::All,
            (0, _) => Known::ToRead,
            _ => Known::None,
        };
        let group = u32_at(page, GROUP_SIZE);
        let own = u64_at(page, BLOCKS);
        let groups = groups(own, group)?;
        let table = |i| {
            let at = TABLES + TABLE * i;
            Place { sum: u32_at(page, at), place: u16_at(page, at + 4) }
        };
        let superblock = Superblock {
            generation: u64_at(page, GENERATION),
            blocks: own,
            id: array(page, ID),
            lock: encryption::lock_in(page),
            time: u64_at(page, TIME) as i64,
            next_object: u64_at(page, NEXT_OBJECT),
            root: Pointer::read(&page[ROOT..]),
            level: page[LEVEL],
            maps_at: u64_at(page, MAPS),
            group,
            tables: (0..Maps::tables_for(groups) as usize).map(table).collect(),
        };
        let maps = superblock.maps_at..superblock.maps_at.checked_add(Maps::new(0, groups).len())?;
        let is_sound = own <= blocks
            && superblock.generation < MOST
            && (2..MOST).contains(&superblock.next_object)
            && superblock.root.generation <= superblock.generation
            && superblock.level < LEVELS
            && superblock.tables.iter().all(|table| table.place <= 2)
            && maps.start >= 2
            && maps.end < own
            && !maps.contains(&(own / 2));
        is_sound.then_some((superblock, known))
    }
}

/// The bytes of the guard that make it one: the old format's mark, and a
/// generation and a length that no save of it writes.
fn guard_head() -> [u8; 24] {
    let mut head = [0xFF; 24];
    set(&mut head, 0, &crate::slots::MAGIC);
    head
}

/// The guard of a home of so many blocks. It says how many, as that is
/// where the last superblock is, when the first is damaged.
pub fn guard(blocks: u64) -> Rc<Page> {
    let mut page = zeros();
    let bytes: &mut Page = Rc::make_mut(&mut page);
    set(bytes, 0, &guard_head());
    set(bytes, guard_head().len(), &blocks.to_le_bytes());
    page
}

/// The blocks of the home whose guard this is, if it is one.
pub fn read_guard(page: &Page) -> Option<u64> {
    page.starts_with(&guard_head()).then(|| u64_at(page, guard_head().len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::home::tests::Rng;

    const DISK: u64 = 3 * GROUP as u64;

    fn superblock() -> Superblock {
        Superblock {
            generation: 9,
            blocks: DISK - 100,
            id: [7; 16],
            lock: None,
            time: -5,
            next_object: 44,
            root: Pointer { block: 500, generation: 8, sum: 6 },
            level: 2,
            maps_at: 2,
            group: GROUP,
            tables: [Place { sum: 3, place: 2 }].into(),
        }
    }

    /// One of a home that is encrypted says so, and has its lock.
    #[test]
    fn a_lock_reads_back() {
        let locked = Superblock { lock: Some(Lock::from_bytes(&[0xAB; encryption::LOCK])), ..superblock() };
        let page = locked.page();
        assert_eq!(encryption::lock_in(&page[..]), locked.lock);
        assert_eq!(Superblock::read(&page, DISK), Some((locked, Known::All)));
    }

    /// `page` with other bytes at `at`, and a checksum that is right.
    fn forged(page: &Page, at: usize, bytes: &[u8]) -> Page {
        let mut page = *page;
        set(&mut page, at, bytes);
        set(&mut page, SUM, &[0; 4]);
        let sum = checksum(&page);
        set(&mut page, SUM, &sum.to_le_bytes());
        page
    }

    #[test]
    fn a_superblock_reads_back() {
        let page = superblock().page();
        assert_eq!(Superblock::read(&page, DISK), Some((superblock(), Known::All)));
        // On a disk that is smaller than its home, there is none.
        assert_eq!(Superblock::read(&page, DISK - 101), None);
        for at in [0, SUM, GENERATION, 100, BLOCK - 1] {
            let mut damaged = *page;
            damaged[at] ^= 1;
            assert_eq!(Superblock::read(&damaged, DISK), None, "byte {at}");
        }
    }

    /// What a newer version says has to be known is not passed over.
    #[test]
    fn unknown_features_are_told() {
        let page = superblock().page();
        for (at, known) in [(TO_READ, Known::None), (TO_WRITE, Known::ToRead)] {
            let told = Superblock::read(&forged(&page, at, &[0, 0x80]), DISK).map(|(_, known)| known);
            assert_eq!(told, Some(known));
        }
    }

    /// A checksum that is right is no proof: each number is looked at.
    #[test]
    fn numbers_that_cannot_be_are_refused() {
        let page = superblock().page();
        let middle = (DISK - 100) / 2;
        for (at, value) in [
            (GENERATION, u64::MAX),
            (BLOCKS, 0),
            (BLOCKS, u64::MAX),
            (NEXT_OBJECT, 1),
            (ROOT + 8, 10),
            // (With the start of the maps, which comes after it.)
            (LEVEL, 16 | 2 << 32),
            (MAPS, 1),
            (MAPS, middle),
            (MAPS, DISK - 107),
            (MAPS, u64::MAX),
            (GROUP_SIZE, 0),
            (GROUP_SIZE, 100),
            (GROUP_SIZE, 2 * u64::from(GROUP)),
            (TABLES, 3 << 32),
        ] {
            assert_eq!(Superblock::read(&forged(&page, at, &value.to_le_bytes()), DISK), None, "{value} at {at}");
        }
        let mut rng = Rng::new(3);
        for _ in 0..20_000 {
            let at = 8 * rng.below(TABLES as u64 / 8 + 1) as usize;
            let _ = Superblock::read(&forged(&page, at, &rng.next().to_le_bytes()), DISK);
        }
    }

    /// The largest home, and one block more than fits.
    #[test]
    fn a_home_is_of_a_size_that_its_superblock_has_room_for() {
        let most = 384 * 512 * u64::from(GROUP);
        assert_eq!(most * BLOCK as u64, 24 << 40);
        assert_eq!(groups(most, GROUP), Some(384 * 512));
        assert_eq!((groups(most + 1, GROUP), groups(255, GROUP), groups(256, GROUP)), (None, None, Some(1)));
    }

    /// Version 0.2.0 takes the guard for a snapshot it cannot read: it looks
    /// for one at the disk's eighth sector, and one that is longer than its
    /// slot is damaged.
    #[test]
    fn the_guard_is_a_damaged_home_of_the_old_format() {
        let page = guard(DISK);
        assert_eq!(read_guard(&page), Some(DISK));
        assert_eq!((read_guard(&[0; BLOCK]), read_guard(&superblock().page())), (None, None));
        assert_eq!(&page[..8], b"VHOMEFS1");
        assert_eq!((u64_at(&page[..], 8), u64_at(&page[..], 16)), (u64::MAX, u64::MAX));
    }
}
