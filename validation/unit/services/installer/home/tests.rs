// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `installer::home`.

use disks::memory::Sparse;
use filesystem::home::Unopened;

use super::*;

impl Encrypted {
    /// One whose lock is made in no time, and opens with no password.
    pub fn cheap() -> Encrypted {
        let (key, lock) = (Key::new(&[7; KEY]), Lock::from_bytes(&[8; encryption::LOCK]));
        Encrypted { key, lock, id: [9; 16], now: 1 }
    }
}

/// A disk that says it wrote everything, and leaves out what goes to
/// one sector.
struct Forgetful(Sparse, u64);

impl Sectors for Forgetful {
    fn sector_size(&self) -> u32 {
        self.0.sector_size()
    }

    fn sectors(&self) -> u64 {
        self.0.sectors()
    }

    fn read(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), DiskError> {
        self.0.read(lba, buf)
    }

    fn write(&mut self, lba: u64, data: &[u8]) -> Result<(), DiskError> {
        if lba == self.1 { Ok(()) } else { self.0.write(lba, data) }
    }

    fn flush(&mut self) -> Result<(), DiskError> {
        self.0.flush()
    }
}

/// In a partition of an odd size, on disks of either kind of sectors.
#[test]
fn a_home_is_made_in_its_partition_alone() {
    for sector in [512, 4096] {
        let each = BLOCK as u64 / u64::from(sector);
        let span = Span { first: 2048, last: 2048 + 50_001 * each - 2 };
        let mut disk = Sparse::new(sector, 200_000 * each);
        assert_eq!(Encrypted::cheap().make(&mut disk, span), Ok(true));
        let written = disk.written();
        assert!(!written.is_empty());
        assert!(written.iter().all(|w| w.first >= span.first && w.last <= span.last), "{sector}: {written:?}");
        let partition = Partition::new(&mut disk, span);
        assert_eq!(partition.blocks(), 50_000);
        assert_eq!(Home::open(&partition, partition.blocks()).err(), Some(Unopened::Locked));
    }
}

/// Whatever the disk did not keep is found out, and what it refuses is
/// its failure.
#[test]
fn a_home_that_the_disk_did_not_keep_is_none() {
    let span = Span { first: 2048, last: 200_000 };
    let mut whole = Sparse::new(512, 300_000);
    assert_eq!(Encrypted::cheap().make(&mut whole, span), Ok(true));
    let writes = whole.writes;
    let blocks: Vec<u64> = whole.written().iter().flat_map(|w| (w.first..=w.last).step_by(8)).collect();
    assert!(blocks.len() > 4);
    for block in blocks {
        let mut before = Sparse::new(512, 300_000);
        before.write(block, &[0xFF; BLOCK]).unwrap();
        assert_eq!(Encrypted::cheap().make(&mut Forgetful(before, block), span), Ok(false), "{block}");
    }
    for left in 0..writes {
        let mut disk = Sparse::new(512, 300_000);
        disk.writes_left = Some(left);
        assert_eq!(Encrypted::cheap().make(&mut disk, span), Err(DiskError::Io), "{left}");
    }
}
