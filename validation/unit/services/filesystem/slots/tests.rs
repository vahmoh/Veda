// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Old homes put on a disk as versions up to 0.2 did, and found there.

use alloc::rc::Rc;

use super::*;
use crate::home::tests::simulation::SimulatedDisk;
use crate::home::{BLOCK as PAGE, Step};
use crate::snapshot::tests::{Record, written};

/// Writes bytes at a sector, for good.
fn put(disk: &mut SimulatedDisk, sector: u64, bytes: &[u8]) {
    let mut at = sector as usize * SECTOR;
    let mut bytes = bytes;
    while !bytes.is_empty() {
        let (block, start) = ((at / PAGE) as u64, at % PAGE);
        let (now, rest) = bytes.split_at(bytes.len().min(PAGE - start));
        let mut page = disk.page(block);
        page[start..start + now.len()].copy_from_slice(now);
        disk.apply(&Step::Write(block, Rc::new(page))).unwrap();
        disk.apply(&Step::Flush).unwrap();
        (at, bytes) = (at + now.len(), rest);
    }
}

/// Saves a home in a slot of a disk of so many sectors.
pub fn save(disk: &mut SimulatedDisk, sectors: u64, slot: u64, generation: u64, records: &[Record]) {
    let (snapshot, start) = (written(records), if slot == 0 { SLOT0 } else { sectors / 2 });
    assert!(snapshot.len() as u64 <= (sectors / 2 - SLOT0 - 1) * SECTOR as u64, "too large");
    let crc = crc32fast::hash(&snapshot);
    let mut header = [&MAGIC[..], &generation.to_le_bytes(), &(snapshot.len() as u64).to_le_bytes()].concat();
    header.extend(crc.to_le_bytes());
    put(disk, start + 1, &snapshot);
    put(disk, start, &header);
}

/// Changes a byte of a sector.
pub fn damage(disk: &mut SimulatedDisk, sector: u64) {
    let block = sector / BLOCK;
    let mut page = disk.page(block);
    page[(sector % BLOCK) as usize * SECTOR + 40] ^= 1;
    disk.lose(block, page);
}

struct Nothing;

impl Records for Nothing {
    fn known_sample(&mut self, _: &str) -> Result<(), FsError> {
        Ok(())
    }

    fn directory(&mut self, _: &[&str], _: i64) -> Result<(), FsError> {
        Ok(())
    }

    fn file(&mut self, _: &[&str], _: i64, _: u64) -> Result<(), FsError> {
        Ok(())
    }

    fn contents(&mut self, _: &[u8]) -> Result<(), FsError> {
        Ok(())
    }

    fn sample_file(&mut self, _: &[&str], _: i64, _: &str) -> Result<(), FsError> {
        Ok(())
    }
}

fn note(text: &str) -> [Record; 2] {
    [Record::Directory("home".into(), 0), Record::File("home/note".into(), 0, text.repeat(200).into_bytes())]
}

/// The newest comes first, and is told from one that is damaged and one that
/// the disk does not give.
#[test]
fn homes_are_found_and_read() {
    const SECTORS: u64 = 1003;
    let mut disk = SimulatedDisk::default();
    assert_eq!(find(&disk, SECTORS), (Vec::new(), Vec::new()));
    save(&mut disk, SECTORS, 0, 4, &note("older"));
    save(&mut disk, SECTORS, 1, 5, &note("newer"));
    let (found, ignored) = find(&disk, SECTORS);
    assert_eq!((found[0].slot, found[1].slot, found.len(), ignored.len()), (1, 0, 2, 0));
    assert_eq!((found[0].blocks(), found[1].blocks()), (62..64, 1..2));
    assert!(found.iter().all(|old| old.read(&disk, &mut Nothing) == Ok(())));
    let mut damaged = disk.clone();
    damage(&mut damaged, SECTORS / 2 + 1);
    assert!(matches!(found[0].read(&damaged, &mut Nothing), Err(Ignored::Damaged | Ignored::Unrestored(_))));
    let mut failing = disk.clone();
    failing.failing.insert(62);
    assert_eq!(found[0].read(&failing, &mut Nothing), Err(Ignored::Unread));
    let (found, ignored) = find(&failing, SECTORS);
    assert_eq!((found.len(), ignored), (1, Vec::from([(1, Ignored::Unread)])));
    // A header that says what no save wrote: a snapshot larger than its
    // slot, or a generation with none after it.
    for at in [8, 16] {
        let mut wrong = disk.clone();
        put(&mut wrong, SLOT0, &[&disk.page(1)[..at], &u64::MAX.to_le_bytes(), &disk.page(1)[at + 8..SECTOR]].concat());
        let (found, ignored) = find(&wrong, SECTORS);
        assert_eq!((found.len(), ignored), (1, Vec::from([(0, Ignored::Damaged)])));
    }
}
