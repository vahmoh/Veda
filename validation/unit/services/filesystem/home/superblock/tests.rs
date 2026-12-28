// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `filesystem::home::superblock`.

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
