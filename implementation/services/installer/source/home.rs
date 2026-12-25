// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The home of whoever has their files encrypted, which the installation
//! makes: its key has to be locked with the password they chose. A home
//! that is not encrypted Veda makes by itself, the first time it starts.

use std::cell::RefCell;
use std::collections::BTreeMap;

use disks::{DiskError, Sectors, Span};
use encryption::{KEY, Key, Lock, RANDOM, Refused};
use filesystem::home::{BLOCK, Home};
use filesystem::slots::{Disk, SECTOR};
use proto::fs::FsError;

/// What an encrypted home is made with.
pub struct Encrypted {
    key: Key,
    lock: Lock,
    id: [u8; 16],
    now: i64,
}

impl Encrypted {
    /// For a home that `password` opens, made at `now`, in nanoseconds of
    /// UTC since 1970. `random` fills what it is given with random bytes.
    pub fn new(password: &str, now: i64, random: &mut dyn FnMut(&mut [u8])) -> Result<Encrypted, Refused> {
        let (mut key, mut salt, mut id) = ([0; KEY], [0; RANDOM], [0; 16]);
        [&mut key[..], &mut salt, &mut id].into_iter().for_each(random);
        let key = Key::take(&mut key);
        let lock = Lock::new(&key, password, &salt)?;
        Ok(Encrypted { key, lock, id, now })
    }

    /// Makes the home in `span` of `disk`. Whether it reads back as it was
    /// written.
    pub fn make<D: Sectors>(&self, disk: &mut D, span: Span) -> Result<bool, DiskError> {
        let partition = Partition::new(disk, span);
        let made = Home::make(&partition, partition.blocks(), self.id, self.now, Some((&self.key, &self.lock)));
        made.map_err(|_| DiskError::Io)?;
        let written = partition.written.take();
        Ok(written.iter().all(|(&lba, data)| partition.read(lba, data.len() / SECTOR).as_ref() == Ok(data)))
    }

    /// One whose lock is made in no time, and opens with no password.
    #[cfg(test)]
    pub fn cheap() -> Encrypted {
        let (key, lock) = (Key::new(&[7; KEY]), Lock::from_bytes(&[8; encryption::LOCK]));
        Encrypted { key, lock, id: [9; 16], now: 1 }
    }
}

/// A partition, as a home reads and writes it: whole blocks, in sectors of
/// [`SECTOR`] bytes whatever the disk's are.
pub struct Partition<'a, D> {
    disk: RefCell<&'a mut D>,
    span: Span,
    /// Bytes in a sector of the disk.
    sector: usize,
    /// What was written, and where.
    written: RefCell<BTreeMap<u64, Vec<u8>>>,
}

impl<'a, D: Sectors> Partition<'a, D> {
    pub fn new(disk: &'a mut D, span: Span) -> Partition<'a, D> {
        let sector = disk.sector_size() as usize;
        Partition { disk: RefCell::new(disk), span, sector, written: RefCell::default() }
    }

    /// The blocks of a home that takes all of it.
    pub fn blocks(&self) -> u64 {
        self.span.sectors() * self.sector as u64 / BLOCK as u64
    }

    fn at(&self, lba: u64) -> u64 {
        self.span.first + lba * SECTOR as u64 / self.sector as u64
    }
}

impl<D: Sectors> Disk for Partition<'_, D> {
    fn read(&self, lba: u64, count: usize) -> Result<Vec<u8>, FsError> {
        let mut data = vec![0; count * SECTOR];
        self.disk.borrow_mut().read(self.at(lba), &mut data).map_err(|_| FsError::Io)?;
        Ok(data)
    }

    fn write(&self, lba: u64, data: Vec<u8>) -> Result<(), FsError> {
        self.disk.borrow_mut().write(self.at(lba), &data).map_err(|_| FsError::Io)?;
        self.written.borrow_mut().insert(lba, data);
        Ok(())
    }

    fn flush(&self) -> Result<(), FsError> {
        self.disk.borrow_mut().flush().map_err(|_| FsError::Io)
    }
}

#[cfg(test)]
mod tests {
    use disks::memory::Sparse;
    use filesystem::home::Unopened;

    use super::*;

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
}
