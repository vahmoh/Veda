// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The table against one that `sgdisk` (GPT fdisk 1.0.10) wrote, against
//! damage of every kind, and against the power going at every write.

use super::*;
use crate::kinds;
use crate::memory::Memory;
use std::format;
use std::string::ToString;

/// A disk of 8 MiB as `sgdisk` partitioned it:
///
/// ```text
/// sgdisk --disk-guid=11111111-2222-3333-4444-555555555555 \
///   -n 1:2048:4095 -t 1:ef00 -u 1:AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE -c 1:"EFI system partition" \
///   -n 2:6144:10239 -t 2:0700 -u 2:01234567-89AB-CDEF-0123-456789ABCDEF -c 2:"Basic data" -A 2:set:63
/// ```
const SECTORS: u64 = 16384;
const MBR_ENTRY: &str = "00000200ee05040101000000ff3f0000";
const PRIMARY: &str = "4546492050415254000001005c0000008a44dbd6000000000100000000000000ff3f0000000000002200000000000000de3f0000000000001111111122223333444455555555555502000000000000008000000080000000c22c7cd8";
const BACKUP: &str = "4546492050415254000001005c000000bf51ee6200000000ff3f00000000000001000000000000002200000000000000de3f00000000000011111111222233334444555555555555df3f0000000000008000000080000000c22c7cd8";
const ENTRIES: &str = "28732ac11ff8d211ba4b00a0c93ec93baaaaaaaabbbbccccddddeeeeeeeeeeee0008000000000000ff0f00000000000000000000000000004500460049002000730079007300740065006d00200070006100720074006900740069006f006e000000000000000000000000000000000000000000000000000000000000000000a2a0d0ebe5b9334487c068b6b72699c767452301ab89efcd0123456789abcdef0018000000000000ff270000000000000000000000000080420061007300690063002000640061007400610000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000000";
const BACKUP_ENTRIES_LBA: u64 = 16351;

fn hex(text: &str) -> Vec<u8> {
    (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect()
}

fn put(disk: &mut Memory, lba: u64, bytes: &[u8]) {
    let at = lba as usize * 512;
    disk.bytes[at..at + bytes.len()].copy_from_slice(bytes);
}

/// The disk `sgdisk` partitioned.
fn reference() -> Memory {
    let mut disk = Memory::new(512, SECTORS);
    disk.bytes[446..462].copy_from_slice(&hex(MBR_ENTRY));
    disk.bytes[510..512].copy_from_slice(&[0x55, 0xAA]);
    put(&mut disk, 1, &hex(PRIMARY));
    put(&mut disk, 2, &hex(ENTRIES));
    put(&mut disk, BACKUP_ENTRIES_LBA, &hex(ENTRIES));
    put(&mut disk, SECTORS - 1, &hex(BACKUP));
    disk
}

/// A partition to add in the reference disk's free space.
fn veda(first: u64, last: u64) -> NewPartition<'static> {
    NewPartition {
        type_guid: kinds::VEDA_SYSTEM,
        guid: Guid::random([0x42; 16]),
        span: Span { first, last },
        name: kinds::VEDA_SYSTEM_NAME,
    }
}

/// Writes the header in sector `lba` again with its checksum, after `edit`
/// changed it.
fn rewrite_header(disk: &mut Memory, lba: u64, edit: impl FnOnce(&mut [u8])) {
    let at = lba as usize * 512;
    let header = &mut disk.bytes[at..at + 92];
    edit(header);
    header[16..20].fill(0);
    let crc = crc32fast::hash(header);
    header[16..20].copy_from_slice(&crc.to_le_bytes());
}

#[test]
fn it_reads_the_table_sgdisk_wrote() {
    let mut disk = reference();
    assert_eq!(Mbr::read(&mut disk), Ok(Mbr::Protective));
    for table in [Table::open(&mut disk).unwrap(), Table::open_to_change(&mut disk).unwrap()] {
        assert_eq!(table.disk_guid().to_string(), "11111111-2222-3333-4444-555555555555");
        assert_eq!(table.usable(), Span { first: 34, last: 16350 });
        assert_eq!(table.free_entries(), 126);
        let partitions = table.partitions();
        assert_eq!(partitions.len(), 2);
        let esp = &partitions[0];
        assert_eq!((esp.index, esp.type_guid, esp.attributes), (0, kinds::EFI_SYSTEM, 0));
        assert_eq!(esp.guid.to_string(), "aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee");
        assert_eq!((esp.span, esp.name.as_str()), (Span { first: 2048, last: 4095 }, "EFI system partition"));
        let data = &partitions[1];
        assert_eq!(kinds::Kind::of(&data.type_guid), kinds::Kind::Windows);
        assert_eq!(data.guid.to_string(), "01234567-89ab-cdef-0123-456789abcdef");
        assert_eq!((data.span, data.name.as_str()), (Span { first: 6144, last: 10239 }, "Basic data"));
        assert_eq!(data.attributes, 1 << 63);
        // The megabytes between and after them.
        assert_eq!(table.free(2048), [Span { first: 4096, last: 6143 }, Span { first: 10240, last: 14335 }]);
        assert_eq!(table.free(1).first(), Some(&Span { first: 34, last: 2047 }));
        assert_eq!(table.free(1).last(), Some(&Span { first: 10240, last: 16350 }));
    }
    assert_eq!(disk.writes, []);
}

#[test]
fn it_writes_the_table_as_sgdisk_wrote_it() {
    let mut reference = reference();
    let table = Table::open_to_change(&mut reference).unwrap();
    let mut disk = Memory::new(512, SECTORS);
    table.write(&mut disk).unwrap();
    // Every sector but the first, which the table's writer leaves alone.
    assert_eq!(disk.bytes[512..], reference.bytes[512..]);
    assert_eq!(disk.bytes[..512], [0; 512]);
}

#[test]
fn a_new_table_is_laid_out_as_sgdisk_lays_one_out() {
    let mut table = Table::new(512, SECTORS, Guid::parse("11111111-2222-3333-4444-555555555555").unwrap()).unwrap();
    assert_eq!(table.usable(), Span { first: 34, last: 16350 });
    assert_eq!(table.free(2048), [Span { first: 2048, last: 14335 }]);
    let esp = NewPartition {
        type_guid: kinds::EFI_SYSTEM,
        guid: Guid::parse("AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE").unwrap(),
        span: Span { first: 2048, last: 4095 },
        name: kinds::EFI_SYSTEM_NAME,
    };
    assert_eq!(table.add(&esp), Ok(0));
    let mut disk = Memory::new(512, SECTORS);
    table.write(&mut disk).unwrap();
    // The entry, byte for byte, where sgdisk puts it in both copies.
    assert_eq!(disk.at(2, 1)[..128], hex(ENTRIES)[..128]);
    assert_eq!(disk.at(BACKUP_ENTRIES_LBA, 1)[..128], hex(ENTRIES)[..128]);
    disk.bytes[..512].copy_from_slice(&protective_mbr(512, SECTORS));
    assert_eq!(disk.bytes[446 + 8..462], hex(MBR_ENTRY)[8..]);
    assert_eq!(Table::open_to_change(&mut disk).unwrap(), table);
}

#[test]
fn a_table_of_4096_byte_sectors_reads_back() {
    let sectors = 4096;
    let mut table = Table::new(4096, sectors, Guid::random([1; 16])).unwrap();
    // Its entries take four sectors, not thirty-two.
    assert_eq!(table.usable(), Span { first: 6, last: sectors - 6 });
    table.add(&veda(256, 1023)).unwrap();
    let mut disk = Memory::new(4096, sectors);
    disk.write(0, &protective_mbr(4096, sectors)).unwrap();
    table.write(&mut disk).unwrap();
    let read = Table::open_to_change(&mut disk).unwrap();
    assert_eq!(read, table);
    assert_eq!(read.partitions()[0].name, "Veda");
    assert_eq!(read.free(256), [Span { first: 1024, last: 3839 }]);
}

#[test]
fn a_partition_goes_only_where_nothing_is() {
    let mut disk = reference();
    let mut table = Table::open_to_change(&mut disk).unwrap();
    // Over the EFI system partition, over the data partition's first
    // sector, before the usable space, beyond it, and the wrong way round.
    for (first, last) in [(2048, 2048), (4096, 6144), (33, 40), (16000, 16351), (5000, 4999)] {
        assert_eq!(table.add(&veda(first, last)), Err(GptError::Placement), "{first}..{last}");
    }
    // A GUID a partition has, a partition without one, and one without a
    // type.
    let taken = NewPartition { guid: table.partitions()[0].guid, ..veda(4096, 6143) };
    assert_eq!(table.add(&taken), Err(GptError::Placement));
    assert_eq!(table.add(&NewPartition { guid: Guid::ZERO, ..veda(4096, 6143) }), Err(GptError::Placement));
    assert_eq!(table.add(&NewPartition { type_guid: Guid::ZERO, ..veda(4096, 6143) }), Err(GptError::Placement));
    assert_eq!(table.partitions().len(), 2);
    // Between the two, to the sector.
    assert_eq!(table.add(&veda(4096, 6143)), Ok(2));
    assert_eq!(table.free(2048), [Span { first: 10240, last: 14335 }]);
    let added = table.partition(2).unwrap();
    assert_eq!((added.type_guid, added.name.as_str(), added.attributes), (kinds::VEDA_SYSTEM, "Veda", 0));
}

#[test]
fn a_full_table_takes_no_more() {
    let mut table = Table::new(512, 1 << 20, Guid::random([1; 16])).unwrap();
    for i in 0..128u64 {
        let mut guid = [0x11; 16];
        guid[0] = i as u8;
        let new = NewPartition { guid: Guid::random(guid), ..veda(2048 + i * 8, 2048 + i * 8 + 7) };
        assert_eq!(table.add(&new), Ok(i as usize));
    }
    assert_eq!(table.free_entries(), 0);
    assert_eq!(table.add(&veda(100_000, 100_007)), Err(GptError::Full));
    // A name longer than the table keeps is cut, not refused.
    let mut table = Table::new(512, 1 << 20, Guid::random([1; 16])).unwrap();
    table.add(&NewPartition { name: &"n".repeat(50), ..veda(2048, 4095) }).unwrap();
    assert_eq!(table.partitions()[0].name, "n".repeat(36));
}

#[test]
fn the_backup_is_written_first_and_each_copy_made_durable() {
    let mut disk = reference();
    let mut table = Table::open_to_change(&mut disk).unwrap();
    table.add(&veda(4096, 6143)).unwrap();
    table.write(&mut disk).unwrap();
    assert_eq!(disk.writes, [(BACKUP_ENTRIES_LBA, 32), (SECTORS - 1, 1), (2, 32), (1, 1)]);
    assert_eq!(disk.flushes, 4);
    assert_eq!(Table::open_to_change(&mut disk).unwrap(), table);
}

#[test]
fn the_disk_has_a_whole_table_whenever_the_power_goes() {
    let mut before = reference();
    let old = Table::open_to_change(&mut before).unwrap();
    let mut new = old.clone();
    new.add(&veda(4096, 6143)).unwrap();
    // What every system finds on `disk`: the old table or the new one.
    let found = |disk: &mut Memory, when: &str| {
        let found = Table::open(disk).unwrap_or_else(|e| panic!("{when}: {e}")).partitions();
        assert!(found == old.partitions() || found == new.partitions(), "{when}");
        found == new.partitions()
    };
    let mut seen_new = false;
    for writes in 0..=4 {
        let mut disk = before.clone();
        disk.writes_left = Some(writes);
        assert_eq!(new.write(&mut disk).is_ok(), writes == 4);
        disk.writes_left = None;
        let is_new = found(&mut disk, &format!("after {writes} writes"));
        // Once the new one, never the old one again.
        assert!(!seen_new || is_new, "after {writes} writes");
        seen_new |= is_new;

        // An installation that comes after takes the table systems go by,
        // and knows which copy the cut left behind.
        let table = Table::open_to_change(&mut disk).unwrap_or_else(|e| panic!("after {writes} writes: {e}"));
        assert_eq!(table.partitions(), if is_new { new.partitions() } else { old.partitions() });
        let stale = [None, Some(Copy::Backup), Some(Copy::Backup), Some(Copy::Main), None][writes];
        assert_eq!(table.stale(), stale, "after {writes} writes");

        // It writes the new table from there, and the power may go again
        // at any write of that: a whole table is there all the same.
        let mut again = table.clone();
        if !is_new {
            again.add(&veda(4096, 6143)).unwrap();
        }
        for second in 0..=4 {
            let mut disk = disk.clone();
            disk.writes_left = Some(second);
            assert_eq!(again.write(&mut disk).is_ok(), second == 4);
            disk.writes_left = None;
            let when = format!("after {writes} writes, then {second}");
            let now_new = found(&mut disk, &when);
            assert!(!is_new || now_new, "{when}: the new table was lost");
            if second == 4 {
                let settled = Table::open_to_change(&mut disk).unwrap();
                assert_eq!((settled.partitions(), settled.stale()), (new.partitions(), None), "{when}");
            }
        }
    }
    assert!(seen_new);
}

/// The disk refuses a write of the new table, and the old one is put
/// back: whichever write was refused, and wherever the power goes or the
/// disk refuses again while it is put back, every system finds a whole
/// table, and at the end the disk is what it was.
#[test]
fn a_table_whose_writing_failed_is_put_back_with_a_whole_copy_throughout() {
    let before = reference();
    let old = Table::open_to_change(&mut before.clone()).unwrap();
    let mut new = old.clone();
    new.add(&veda(4096, 6143)).unwrap();
    let mut main_first = 0;
    for writes in 0..4 {
        let mut failed = before.clone();
        failed.writes_left = Some(writes);
        assert!(new.write(&mut failed).is_err(), "after {writes} writes");
        for second in 0..=4 {
            let when = format!("after {writes} writes, then {second} of putting back");
            let mut disk = failed.clone();
            disk.writes.clear();
            disk.writes_left = Some(second);
            assert_eq!(old.put_back(&mut disk).is_ok(), second == 4, "{when}");
            disk.writes_left = None;
            let found = Table::open(&mut disk).unwrap_or_else(|e| panic!("{when}: {e}")).partitions();
            assert!(found == old.partitions() || found == new.partitions(), "{when}");
            // A table to change again, whatever was left: by the next
            // installation, or by this one's person trying once more.
            let table = Table::open_to_change(&mut disk).unwrap_or_else(|e| panic!("{when}: {e}"));
            assert_eq!(table.partitions(), found, "{when}");
            if second == 4 {
                assert!(disk.bytes == before.bytes, "{when}: the disk is not what it was");
                assert_eq!((table.partitions(), table.stale()), (old.partitions(), None), "{when}");
                main_first += usize::from(disk.writes[0] == (2, 32));
            }
        }
    }
    // The main copy first where the write had got to it: its entries
    // written under the header of the old ones (after three writes).
    assert_eq!(main_first, 1);
}

#[test]
fn a_running_system_falls_back_to_the_backup() {
    let mut disk = reference();
    let whole = Table::open(&mut disk).unwrap().partitions();
    // The main header gone, its checksum wrong, its entries changed.
    for damage in [
        (|d: &mut Memory| d.bytes[512..1024].fill(0)) as fn(&mut Memory),
        |d| d.bytes[512 + 40] ^= 1,
        |d| d.bytes[1024 + 32] ^= 1,
    ] {
        let mut damaged = disk.clone();
        damage(&mut damaged);
        assert_eq!(Table::open(&mut damaged).unwrap().partitions(), whole);
        // What a running system read of one copy is not written back.
        let table = Table::open(&mut damaged).unwrap();
        assert!(matches!(table.write(&mut damaged), Err(GptError::Unsupported(_))));
        assert_eq!(damaged.writes, []);
        // An installation goes by the backup too, as every system does,
        // and writes the main copy first: the backup stays whole until
        // the main copy is.
        let table = Table::open_to_change(&mut damaged).unwrap();
        assert_eq!((table.partitions(), table.stale()), (whole.clone(), Some(Copy::Main)));
        assert_eq!(damaged.writes, []);
        table.write(&mut damaged).unwrap();
        assert_eq!(damaged.writes, [(2, 32), (1, 1), (BACKUP_ENTRIES_LBA, 32), (SECTORS - 1, 1)]);
        assert!(damaged.bytes == disk.bytes, "the disk is as sgdisk wrote it again");
    }
    // Both copies damaged: no table to use, and none to change.
    let mut both = disk.clone();
    both.bytes[512 + 40] ^= 1;
    both.bytes[(SECTORS as usize - 1) * 512 + 40] ^= 1;
    assert!(matches!(Table::open(&mut both), Err(GptError::Damaged(_))));
    assert_eq!(Table::open_to_change(&mut both), Err(GptError::Damaged("its main copy is not whole")));
    // No table at all.
    let mut blank = Memory::new(512, SECTORS);
    assert_eq!(Table::open(&mut blank), Err(GptError::Absent));
    assert_eq!(Table::open_to_change(&mut blank), Err(GptError::Absent));
    assert_eq!(Mbr::read(&mut blank), Ok(Mbr::None));
}

#[test]
fn a_table_to_change_is_whole_in_what_systems_go_by() {
    let reference = reference();
    let whole = Table::open_to_change(&mut reference.clone()).unwrap();
    assert_eq!(whole.stale(), None);
    let last = SECTORS - 1;

    // The backup gone, damaged, its entries changed, or another table's:
    // systems go by the main copy, which is whole, and the backup is
    // written again from it.
    for damage in [
        (|d: &mut Memory| d.bytes[(SECTORS as usize - 1) * 512..].fill(0)) as fn(&mut Memory),
        |d| d.bytes[(SECTORS as usize - 1) * 512 + 60] ^= 0x80,
        |d| d.bytes[BACKUP_ENTRIES_LBA as usize * 512 + 130] ^= 1,
        |d| rewrite_header(d, SECTORS - 1, |h| h[56] ^= 1),
        |d| rewrite_header(d, SECTORS - 1, |h| h[32] = 7),
    ] {
        let mut disk = reference.clone();
        damage(&mut disk);
        let table = Table::open_to_change(&mut disk).unwrap();
        assert_eq!(disk.writes, [], "opening writes nothing");
        assert_eq!((table.partitions(), table.stale()), (whole.partitions(), Some(Copy::Backup)));
        table.write(&mut disk).unwrap();
        assert_eq!(disk.writes[0], (BACKUP_ENTRIES_LBA, 32), "the stale copy first");
        assert!(disk.bytes == reference.bytes, "the disk is as sgdisk wrote it again");
    }

    let refused = |damage: &dyn Fn(&mut Memory)| {
        let mut disk = reference.clone();
        damage(&mut disk);
        let result = Table::open_to_change(&mut disk);
        assert_eq!(disk.writes, []);
        result.unwrap_err()
    };
    // A disk that grew, or a table copied to a larger disk: the backup is
    // where the end was.
    let grown = {
        let mut disk = reference.clone();
        disk.bytes.resize(disk.bytes.len() * 2, 0);
        Table::open_to_change(&mut disk).unwrap_err()
    };
    assert_eq!(grown, GptError::Damaged("its backup copy is not at the end of the disk"));
    // The first sector: no MBR, an MBR with partitions of its own, both.
    assert_eq!(refused(&|d| d.bytes[510] = 0), GptError::Damaged("the disk's first sector does not protect it"));
    assert_eq!(refused(&|d| d.bytes[446 + 4] = 0x07), GptError::Damaged("the disk's first sector does not protect it"));
    assert!(matches!(refused(&|d| d.bytes[446 + 16 + 4] = 0x07), GptError::Unsupported(_)));
    // A disk wiped at its start, whose backup copy was left at its end,
    // is no disk with a table.
    let wiped = refused(&|d| d.bytes[..34 * 512].fill(0));
    assert_eq!(wiped, GptError::Damaged("the disk's first sector does not protect it"));
    // A revision or sizes this code does not write, in both copies or in
    // either: a copy of a kind Veda does not know is not written over.
    let both =
        |edit: fn(&mut [u8])| move |d: &mut Memory| [1, last].iter().for_each(|&lba| rewrite_header(d, lba, edit));
    assert!(matches!(refused(&both(|h| h[10] = 2)), GptError::Unsupported(_)));
    assert!(matches!(refused(&|d| rewrite_header(d, 1, |h| h[10] = 2)), GptError::Unsupported(_)));
    assert!(matches!(refused(&|d| rewrite_header(d, last, |h| h[10] = 2)), GptError::Unsupported(_)));
    assert!(matches!(
        refused(&both(|h| h[84..88].copy_from_slice(&256u32.to_le_bytes()))),
        GptError::Damaged(_) | GptError::Unsupported(_)
    ));
    // Usable space that reaches into the backup's entries, in both copies
    // and in the one systems go by.
    assert_eq!(
        refused(&both(|h| h[48..56].copy_from_slice(&16360u64.to_le_bytes()))),
        GptError::Damaged("its parts are not where a table has them")
    );
    assert_eq!(
        refused(&|d| rewrite_header(d, 1, |h| h[48..56].copy_from_slice(&16360u64.to_le_bytes()))),
        GptError::Damaged("its parts are not where a table has them")
    );
}

fn rewrite_entry(disk: &mut Memory, index: usize, edit: impl Fn(&mut [u8])) {
    for lba in [2, BACKUP_ENTRIES_LBA] {
        let at = lba as usize * 512 + index * 128;
        edit(&mut disk.bytes[at..at + 128]);
    }
    let crc = crc32fast::hash(disk.at(2, 32));
    for lba in [1, SECTORS - 1] {
        rewrite_header(disk, lba, |h| h[88..92].copy_from_slice(&crc.to_le_bytes()));
    }
}

#[test]
fn partitions_that_overlap_or_leave_the_disk_are_no_table_to_use() {
    for (edit, why) in [
        // The data partition from inside the EFI system partition on.
        (
            (|e: &mut [u8]| e[32..40].copy_from_slice(&4000u64.to_le_bytes())) as fn(&mut [u8]),
            "two partitions share sectors",
        ),
        // Beyond the usable space, into the backup's entries.
        (
            |e| e[40..48].copy_from_slice(&16360u64.to_le_bytes()),
            "a partition is outside the space it gives partitions",
        ),
        // Ending before it starts.
        (|e| e[40..48].copy_from_slice(&6000u64.to_le_bytes()), "a partition is outside the space it gives partitions"),
    ] {
        let mut disk = reference();
        rewrite_entry(&mut disk, 1, edit);
        assert_eq!(Table::open(&mut disk), Err(GptError::Damaged(why)));
        assert_eq!(Table::open_to_change(&mut disk), Err(GptError::Damaged(why)));
    }
}

#[test]
fn a_header_is_not_believed_about_how_much_to_read() {
    // More entries than a table has, each checksum right.
    let mut disk = reference();
    for lba in [1, SECTORS - 1] {
        rewrite_header(&mut disk, lba, |h| h[80..84].copy_from_slice(&u32::MAX.to_le_bytes()));
    }
    assert_eq!(Table::open(&mut disk), Err(GptError::Damaged("it has more entries than a table has")));
    // Entries beyond the end of the disk.
    let mut disk = reference();
    for lba in [1, SECTORS - 1] {
        rewrite_header(&mut disk, lba, |h| h[72..80].copy_from_slice(&u64::MAX.to_le_bytes()));
    }
    assert_eq!(Table::open(&mut disk), Err(GptError::Damaged("its entries are not on the disk")));
    // A header longer than its sector.
    let mut disk = reference();
    disk.bytes[512 + 12..512 + 16].copy_from_slice(&4096u32.to_le_bytes());
    disk.bytes[(SECTORS as usize - 1) * 512 + 12] = 0;
    assert!(matches!(Table::open(&mut disk), Err(GptError::Damaged(_))));
}

#[test]
fn no_changed_byte_goes_unnoticed_or_panics() {
    let reference = reference();
    let whole = Table::open_to_change(&mut reference.clone()).unwrap();
    // Every byte of the main header and of the entries in use, in the main
    // copy and in the backup.
    let main = (512..512 + 92).chain(1024..1024 + 256).map(|at| (at, Copy::Main));
    let backup = (BACKUP_ENTRIES_LBA as usize * 512..BACKUP_ENTRIES_LBA as usize * 512 + 256)
        .chain((SECTORS as usize - 1) * 512..(SECTORS as usize - 1) * 512 + 92)
        .map(|at| (at, Copy::Backup));
    for (at, copy) in main.chain(backup) {
        for bit in [0x01, 0x80] {
            let mut disk = reference.clone();
            disk.bytes[at] ^= bit;
            // A running system finds the table, from the other copy.
            assert_eq!(Table::open(&mut disk).unwrap().partitions(), whole.partitions(), "byte {at} changed");
            // An installation too: never what the changed copy says, and
            // it knows which copy that is and writes it again.
            let table = Table::open_to_change(&mut disk).unwrap_or_else(|e| panic!("byte {at} changed: {e}"));
            assert_eq!((table.partitions(), table.stale()), (whole.partitions(), Some(copy)), "byte {at} changed");
            table.write(&mut disk).unwrap();
            assert!(disk.bytes == reference.bytes, "byte {at} changed");
        }
    }
}

#[test]
fn a_disk_too_small_or_of_odd_sectors_has_no_table() {
    assert!(matches!(Table::new(512, 66, Guid::random([1; 16])), Err(GptError::Unsupported(_))));
    assert!(Table::new(512, 68, Guid::random([1; 16])).is_ok());
    for size in [0, 256, 520, 8192] {
        assert!(matches!(Table::new(size, 1 << 20, Guid::random([1; 16])), Err(GptError::Unsupported(_))), "{size}");
    }
    let mut tiny = Memory::new(512, 2);
    assert_eq!(Table::open(&mut tiny), Err(GptError::Absent));
    assert_eq!(protective_mbr(512, 1 << 40)[446 + 12..462], [0xFF; 4]);
    assert_eq!(Mbr::of(&protective_mbr(512, 1 << 40)), Mbr::Protective);
    let mut legacy = protective_mbr(512, 1 << 20);
    legacy[446 + 4] = 0x83;
    assert_eq!(Mbr::of(&legacy), Mbr::Legacy);
}

/// A disk some of whose sectors cannot be read.
struct Unread<'a> {
    disk: &'a mut Memory,
    bad: core::ops::Range<u64>,
}

impl Sectors for Unread<'_> {
    fn sector_size(&self) -> u32 {
        self.disk.sector_size()
    }
    fn sectors(&self) -> u64 {
        self.disk.sectors()
    }
    fn read(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), DiskError> {
        let end = lba + (buf.len() as u64).div_ceil(self.disk.sector_size() as u64);
        if lba < self.bad.end && self.bad.start < end {
            return Err(DiskError::Io);
        }
        self.disk.read(lba, buf)
    }
    fn write(&mut self, lba: u64, data: &[u8]) -> Result<(), DiskError> {
        self.disk.write(lba, data)
    }
    fn flush(&mut self) -> Result<(), DiskError> {
        self.disk.flush()
    }
}

#[test]
fn a_copy_that_cannot_be_read_leaves_the_other() {
    let mut disk = reference();
    let whole = Table::open(&mut disk).unwrap().partitions();
    // The main header's sector, the main entries', and the backup header's.
    for bad in [1..2, 2..3, SECTORS - 1..SECTORS] {
        let mut unread = Unread { disk: &mut disk, bad };
        assert_eq!(Table::open(&mut unread).unwrap().partitions(), whole);
    }
    // Neither copy read: the disk's fault is what is told, not that it has
    // no table (a disk taken for empty is one offered to be erased).
    let mut unread = Unread { disk: &mut disk, bad: 1..SECTORS };
    assert!(matches!(Table::open(&mut unread), Err(GptError::Disk(DiskError::Io))));
    // An installation changes nothing on a disk it cannot read all of.
    let mut unread = Unread { disk: &mut disk, bad: 1..2 };
    assert!(matches!(Table::open_to_change(&mut unread), Err(GptError::Disk(DiskError::Io))));
}
