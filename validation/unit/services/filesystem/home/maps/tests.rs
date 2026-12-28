// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `filesystem::home::maps`.

use super::*;
use crate::home::tests::SimulatedDisk;

/// Groups of 64 blocks, for whose bitmaps there are two tables.
const GROUPS: u64 = 700;

fn space() -> Space {
    Space::new(64 * GROUPS, 64)
}

fn write(maps: &mut Maps, space: &mut Space, disk: &mut SimulatedDisk) -> BTreeSet<u64> {
    let mut writes = BTreeMap::new();
    maps.write(space, &mut writes);
    space.seal();
    writes.iter().for_each(|(&block, page)| disk.lose(block, **page));
    writes.into_keys().collect()
}

fn read(disk: &SimulatedDisk, tables: &[Place]) -> Option<Space> {
    let mut space = space();
    Maps::new(2, GROUPS).read(disk, tables, &mut space).then_some(space)
}

#[test]
fn maps_read_back_and_take_turns() {
    let (mut maps, mut space, mut disk) = (Maps::new(2, GROUPS), space(), SimulatedDisk::default());
    let mut last = BTreeSet::new();
    for (block, groups, tables) in [(10, 2, 1), (74, 2, 1), (64 * 511 + 60, 2, 2), (64 * 699, 1, 1)] {
        // Of two groups, or of the last.
        space.mark(block, 64.min(64 * GROUPS - block));
        let wrote = write(&mut maps, &mut space, &mut disk);
        assert_eq!(wrote.len(), groups + tables);
        // Nothing is written over that the one before wrote.
        assert!(wrote.is_disjoint(&last) && wrote.iter().all(|block| (2..2 + maps.len()).contains(block)));
        last = wrote;
        let again = read(&disk, maps.tables()).unwrap();
        assert!((0..GROUPS as usize).all(|g| again.bitmap(g) == space.bitmap(g)));
        assert_eq!(again.free(), space.free());
    }
}

/// What is not as it was written is not used, however little is wrong.
#[test]
fn maps_that_are_wrong_are_not_used() {
    let (mut maps, mut space, mut disk) = (Maps::new(2, GROUPS), space(), SimulatedDisk::default());
    space.mark(5, 1);
    write(&mut maps, &mut space, &mut disk);
    // Another block is in use, and as many as before.
    let bitmap = maps.bitmaps[0].0.block(maps.bitmap_at(0));
    let mut damaged = disk.clone();
    let mut page = disk.page(bitmap);
    page[0] = 1 << 6;
    damaged.lose(bitmap, page);
    assert!(read(&disk, maps.tables()).is_some() && read(&damaged, maps.tables()).is_none());
    // A table whose checksum is right, and one of its numbers is not:
    // how many blocks are free, and which place the bitmap is in. (The
    // third is the first of the next group, with the same in it.)
    let table = maps.tables[0].block(maps.table_at(0));
    disk.lose(bitmap + 2, disk.page(bitmap));
    for (at, value) in [(4, 62), (6, 3)] {
        let mut page = disk.page(table);
        page[at] = value;
        let mut forged = disk.clone();
        forged.lose(table, page);
        let tables = [Place { sum: checksum(&page), place: 1 }, Place::default()];
        assert!(read(&forged, &tables).is_none(), "{value} at {at}");
    }
}
