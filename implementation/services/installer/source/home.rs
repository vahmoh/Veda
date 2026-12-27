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
#[path = "../../../../verification/unit/services/installer/home/tests.rs"]
mod tests;
