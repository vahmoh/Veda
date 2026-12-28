// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `disks::memory`.

use super::*;

#[test]
fn a_sparse_disk_keeps_what_was_written_and_where() {
    // A disk of a terabyte, of which a few sectors are written.
    let mut disk = Sparse::new(512, 1 << 31);
    let mut sector = [0u8; 1024];
    disk.read(1 << 30, &mut sector).unwrap();
    assert!(sector.iter().all(|&b| b == 0));
    // A write across two of the pieces it keeps.
    let at = (CHUNK as u64 / 512) * 7 - 1;
    disk.write(at, &[0xA5; 1024]).unwrap();
    disk.write(at + 2, &[0x5A; 512]).unwrap();
    disk.write(5, &[1; 512]).unwrap();
    disk.read(at, &mut sector).unwrap();
    assert!(sector.iter().all(|&b| b == 0xA5));
    assert_eq!(disk.written(), [Span { first: 5, last: 5 }, Span { first: at, last: at + 2 }]);
    assert_eq!(disk.writes, 3);

    // Past its end, and in parts of sectors, nothing is read or written.
    assert_eq!(disk.write((1 << 31) - 1, &[0; 1024]), Err(DiskError::OutOfRange));
    assert_eq!(disk.read(1 << 31, &mut sector), Err(DiskError::OutOfRange));
    assert_eq!(disk.write(0, &[0; 100]), Err(DiskError::OutOfRange));

    // The power goes: no write after it arrives.
    let mut before = disk.clone();
    disk.writes_left = Some(1);
    disk.write(9, &[2; 512]).unwrap();
    assert_eq!(disk.write(10, &[3; 512]), Err(DiskError::Io));
    assert!(disk.same(&mut before, Span { first: 10, last: 4096 }));
    assert!(!disk.same(&mut before, Span { first: 0, last: 9 }));
}
