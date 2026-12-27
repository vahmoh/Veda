// SPDX-FileCopyrightText: © 2026 Eavox
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `iommu::amd64::ivrs`.

use super::*;
use std::vec;

/// A table with `info` and the blocks `blocks`.
fn table(info: u32, blocks: &[Vec<u8>]) -> Vec<u8> {
    let mut t = vec![0u8; 48];
    t[0..4].copy_from_slice(b"IVRS");
    t[8] = 2;
    t[36..40].copy_from_slice(&info.to_le_bytes());
    for b in blocks {
        t.extend_from_slice(b);
    }
    let len = t.len() as u32;
    t[4..8].copy_from_slice(&len.to_le_bytes());
    t
}

/// An IVHD block of type `kind` for the unit at `base`, with `entries`.
fn block(kind: u8, base: u64, features: u64, entries: &[u8]) -> Vec<u8> {
    let header = if kind == IVHD_BASIC { 24 } else { 40 };
    let mut b = vec![0u8; header];
    b[0] = kind;
    b[2..4].copy_from_slice(&((header + entries.len()) as u16).to_le_bytes());
    b[4..6].copy_from_slice(&0x00F0u16.to_le_bytes());
    b[6..8].copy_from_slice(&0x40u16.to_le_bytes());
    b[8..16].copy_from_slice(&base.to_le_bytes());
    if kind != IVHD_BASIC {
        b[24..32].copy_from_slice(&features.to_le_bytes());
    }
    b.extend_from_slice(entries);
    b
}

fn ivmd(kind: u8, flags: u8, first: u16, last: u16, base: u64, length: u64) -> Vec<u8> {
    let mut b = vec![0u8; 32];
    b[0] = kind;
    b[1] = flags;
    b[2] = 32;
    b[4..6].copy_from_slice(&first.to_le_bytes());
    b[6..8].copy_from_slice(&last.to_le_bytes());
    b[16..24].copy_from_slice(&base.to_le_bytes());
    b[24..32].copy_from_slice(&length.to_le_bytes());
    b
}

/// The I/O APIC 0 at 00:14.0, as QEMU writes it.
const IOAPIC: [u8; 8] = [0x48, 0, 0, 0, 0, 0xA0, 0x00, 0x01];

/// The entries QEMU writes: a device of bus 0, a root port and the
/// range of its bus, and the I/O APIC.
fn qemu_entries() -> Vec<u8> {
    let mut e = vec![0x02, 0x08, 0x00, 0, 0x02, 0x10, 0x00, 0, 0x03, 0x00, 0x01, 0, 0x04, 0xFF, 0x01, 0];
    e.extend_from_slice(&IOAPIC);
    e
}

#[test]
fn a_unit_described_twice_is_one() {
    // As QEMU's amd-iommu makes it: EFRSup and 40 physical bits, then a
    // 10h block and an 11h block for the same registers.
    let entries = qemu_entries();
    let both = [block(0x10, 0xFED8_0000, 0, &entries), block(0x11, 0xFED8_0000, 0x21E4, &entries)];
    let t = parse(&table(1 | 40 << 8, &both)).unwrap();
    assert!(t.info.efr_supported());
    assert_eq!((t.info.physical_size(), t.info.virtual_size(), t.info.gva_size()), (40, 0, 0));
    assert_eq!(t.units.len(), 1);
    assert_eq!(t.duplicates, 0);
    let u = &t.units[0];
    assert_eq!((u.kind, u.base, u.features), (0x11, 0xFED8_0000, Some(0x21E4)));
    assert_eq!((u.device_id, u.capability, u.segment), (0x00F0, 0x40, 0));
    assert_eq!(u.devices.len(), 3);
    assert_eq!(u.special, [Special { variety: VARIETY_IOAPIC, handle: 0, source: 0xA0, setting: 0 }]);
    assert_eq!(t.ioapic_source(0), Some(0xA0));
    assert_eq!(t.ioapic_source(1), None);
    for sid in [0x0008, 0x0010, 0x00A0, 0x0100, 0x01FF] {
        assert_eq!(t.units_for(0, sid), [0], "{sid:#x}");
        assert_eq!(t.effective_sid(0, sid), sid);
    }
    assert_eq!(t.units_for(0, 0x0200), []);
    assert_eq!(t.units_for(1, 0x0008), []);

    // The other way round, and the later type wins still.
    let t = parse(&table(1, &[both[1].clone(), both[0].clone()])).unwrap();
    assert_eq!((t.units.len(), t.units[0].kind), (1, 0x11));
    // A block without entries takes the other's.
    let bare = [block(0x10, 0xFED8_0000, 0, &entries), block(0x40, 0xFED8_0000, 7, &[])];
    let t = parse(&table(1, &bare)).unwrap();
    assert_eq!((t.units.len(), t.units[0].kind, t.units[0].devices.len()), (1, 0x40, 3));
    // The same type again is left out, and counted; another unit is not.
    let again = [both[0].clone(), both[0].clone(), block(0x10, 0xFED9_0000, 0, &entries)];
    let t = parse(&table(0, &again)).unwrap();
    assert_eq!((t.units.len(), t.duplicates), (2, 1));
}

#[test]
fn every_entry_is_read() {
    let mut e = vec![0x00, 0, 0, 0, 0x01, 0, 0, 0x00];
    e.extend([0x02, 0x08, 0x00, 0xD7]);
    e.extend([0x03, 0x00, 0x01, 0x01, 0x04, 0x07, 0x01, 0]);
    e.extend([0x40, 0, 0, 0, 0, 0, 0, 0]);
    e.extend([0x42, 0x00, 0x02, 0x02, 0, 0x00, 0x05, 0]);
    e.extend([0x43, 0x00, 0x03, 0x03, 0, 0xA5, 0x00, 0, 0x04, 0xFF, 0x03, 0]);
    e.extend([0x46, 0x18, 0x00, 0x04, 0x78, 0x56, 0x34, 0x12]);
    e.extend([0x47, 0x00, 0x04, 0x05, 1, 0, 0, 0, 0x04, 0x0F, 0x04, 0]);
    e.extend(IOAPIC);
    e.extend([0x48, 0, 0, 0, 0, 0xA0, 0x00, VARIETY_HPET]);
    // An ACPI device with a string for its unique id, and one with an
    // integer.
    for (sid, format, uid) in [(0x00A5u16, 2u8, &b"UART0"[..]), (0x00A6, 1, &[3, 0, 0, 0])] {
        e.push(0xF0);
        e.extend(sid.to_le_bytes());
        e.push(0x40);
        e.extend(b"AMDI0020AMDI0020");
        e.extend([format, uid.len() as u8]);
        e.extend(uid);
    }
    // A type from later, whose size its type says.
    e.extend([0x80; 16]);
    let t = parse(&table(1, &[block(0x40, 0xFEB8_0000, 0, &e)])).unwrap();
    let u = &t.units[0];
    let devices: Vec<_> = u.devices.iter().map(|d| (d.first, d.last, d.all, d.alias)).collect();
    assert_eq!(
        devices,
        [
            (0, 0xFFFF, true, None),
            (0x0008, 0x0008, false, None),
            (0x0100, 0x0107, false, None),
            (0x0200, 0x0200, false, Some(0x0500)),
            (0x0300, 0x03FF, false, Some(0x00A5)),
            (0x0018, 0x0018, false, None),
            (0x0400, 0x040F, false, None),
        ]
    );
    assert_eq!(u.devices[1].setting, 0xD7);
    assert_eq!(u.devices[5].extended, 0x1234_5678);
    assert_eq!(u.devices[6].extended, 1);
    assert_eq!(u.special.len(), 2);
    assert_eq!(u.special[1].variety, VARIETY_HPET);
    assert_eq!(u.named.len(), 2);
    assert_eq!(&u.named[0].hid, b"AMDI0020");
    assert_eq!((u.named[0].source, u.named[0].uid_format, &u.named[0].uid[..]), (0x00A5, 2, &b"UART0"[..]));
    assert_eq!((u.named[1].source, u.named[1].uid_format, &u.named[1].uid[..]), (0x00A6, 1, &[3, 0, 0, 0][..]));
    // Aliases: requests carry the alias.
    assert_eq!(t.effective_sid(0, 0x0200), 0x0500);
    assert_eq!(t.effective_sid(0, 0x0321), 0x00A5);
    assert_eq!(t.effective_sid(0, 0x0008), 0x0008);
    // Named by no entry of its own: the unit that takes every device.
    assert_eq!(t.units_for(0, 0x1234), [0]);
}

#[test]
fn a_unit_that_names_a_device_wins_over_one_that_takes_all() {
    let all = block(0x10, 0x1000_0000, 0, &[0x01, 0, 0, 0]);
    let one = block(0x10, 0x2000_0000, 0, &[0x02, 0x08, 0x00, 0]);
    let t = parse(&table(0, &[all, one])).unwrap();
    assert_eq!(t.units_for(0, 0x0008), [1]);
    assert_eq!(t.units_for(0, 0x0010), [0]);
}

#[test]
fn reads_reserved_memory() {
    let alias = block(0x10, 0xFED8_0000, 0, &[0x42, 0x00, 0x02, 0, 0, 0x10, 0x00, 0]);
    let blocks = [
        alias,
        ivmd(IVMD_ALL, IVMD_UNITY | IVMD_READ, 0x99, 0x99, 0x1000, 0x2000),
        ivmd(IVMD_SELECT, IVMD_EXCLUSION, 0x0010, 0, 0x8000, 0x1000),
        ivmd(IVMD_RANGE, IVMD_READ | IVMD_WRITE, 0x0100, 0x0102, 0xA000, 0x1000),
    ];
    let t = parse(&table(1, &blocks)).unwrap();
    let [all, one, range] = t.reserved[..] else { panic!("{:?}", t.reserved) };
    assert!(all.applies(0) && all.applies(u16::MAX) && all.confines());
    assert_eq!(all.range(), Some(0x1000..0x3000));
    assert_eq!(t.reserved_sources(&all).len(), 1 << 16);
    assert!(one.applies(0x0010) && !one.applies(0x0011) && one.confines());
    // Device 02:00.0 asks under 00:02.0's id: its memory too.
    assert_eq!(t.reserved_sources(&one), [0x0010, 0x0200]);
    assert!(range.applies(0x0102) && !range.applies(0x0103) && !range.confines());
    assert_eq!(t.reserved_sources(&range), [0x0100, 0x0101, 0x0102]);
}

/// A region that is not whole pages is kept, to keep its devices the
/// host's: the table is read whatever it says.
#[test]
fn reserved_memory_is_whole_pages() {
    for (base, length) in [(0x1800, 0x1000), (0x1000, 0x800), (0x1000, 0), (u64::MAX - 0xFFF, 0x2000)] {
        let t = parse(&table(0, &[ivmd(IVMD_ALL, IVMD_UNITY, 0, 0, base, length)])).unwrap();
        assert_eq!(t.reserved[0].range(), None, "{base:#x}+{length:#x}");
    }
}

#[test]
fn refuses_what_is_not_a_table() {
    assert_eq!(parse(b"DMAR"), Err(IvrsError::NotIvrs));
    let good = table(1, &[block(0x10, 0x1000, 0, &qemu_entries())]);
    let mut t = good.clone();
    t[0] = b'X';
    assert_eq!(parse(&t), Err(IvrsError::NotIvrs));
    // A block longer than the table, one too short for its type, an
    // IVMD cut short.
    let mut t = good.clone();
    t[50] = 0xFF;
    assert_eq!(parse(&t), Err(IvrsError::Truncated));
    assert_eq!(
        parse(&table(0, &[vec![0x11, 0, 24, 0].into_iter().chain([0; 20]).collect()])),
        Err(IvrsError::Truncated)
    );
    assert_eq!(parse(&table(0, &[vec![0x20, 0, 8, 0, 0, 0, 0, 0]])), Err(IvrsError::Truncated));
    // Entries: a range not closed, closed by another entry, closed
    // without being opened, backwards, cut short, of unknown size.
    for (entries, error) in [
        (&[0x03, 0, 1, 0][..], IvrsError::Truncated),
        (&[0x03, 0, 1, 0, 0x02, 8, 0, 0], IvrsError::Malformed),
        (&[0x04, 0, 1, 0], IvrsError::Malformed),
        (&[0x03, 0, 2, 0, 0x04, 0, 1, 0], IvrsError::Malformed),
        (&[0x02, 0, 1], IvrsError::Truncated),
        (&[0xF0, 0, 1, 0], IvrsError::Truncated),
        (&[0xC1, 0, 1, 0], IvrsError::Malformed),
    ] {
        assert_eq!(parse(&table(0, &[block(0x10, 0x1000, 0, entries)])), Err(error), "{entries:?}");
    }
    // An IVMD's range of devices, backwards.
    let backwards = ivmd(IVMD_RANGE, IVMD_UNITY, 0x0102, 0x0100, 0x1000, 0x1000);
    assert_eq!(parse(&table(0, &[backwards])), Err(IvrsError::Malformed));
}
