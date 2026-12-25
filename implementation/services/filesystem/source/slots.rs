// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The two slots of the home disk, which hold the snapshots of `/home`
//! ([`crate::snapshot`]), apart from the disk they are on ([`Disk`]).
//!
//! Each slot is a header sector followed by a snapshot. A save writes the
//! slot not holding the newest snapshot, its data first and its header
//! last, each made durable before the next; loading takes the newest slot
//! whose snapshot reads back whole and matches its checksum, else the
//! other. So a crash or power loss in the middle of a save loses at most
//! that save.
//!
//! A disk that holds a snapshot none of which can be restored is never
//! written ([`Loaded::Unreadable`]): what it holds may be whole all the
//! same (the disk failed a read as the computer started, or the computer
//! has too little memory for its home this once), or be worth recovering,
//! and a new home saved over it would be the end of it. Only a disk with
//! no snapshot at all is a new one ([`Loaded::Empty`]).
//!
//! Snapshots stream to and from the disk a transfer at a time: neither
//! saving nor loading holds a second copy of the home directory in memory.

use alloc::vec::Vec;
use core::fmt;

use proto::fs::FsError;

use crate::snapshot::{self, ReadError, Samples, Sink, Source};
use crate::tree::Tree;

pub(crate) const MAGIC: [u8; 8] = *b"VHOMEFS1";
/// The size of the disk's sectors.
pub const SECTOR: usize = 512;
/// First sector of slot 0 (the start of the disk is left alone).
const SLOT0: u64 = 8;
/// The fewest sectors a disk may have to hold the slots.
pub const MIN_SECTORS: u64 = 2 * (SLOT0 + 64);
/// Bytes read or written at a time.
const TRANSFER: usize = proto::block::MAX_TRANSFER as usize;

/// The disk the slots are on, in sectors of [`SECTOR`] bytes.
pub trait Disk {
    /// Reads `count` sectors (at most a transfer's worth) from `lba`: all
    /// of them, or an error.
    fn read(&self, lba: u64, count: usize) -> Result<Vec<u8>, FsError>;
    /// Writes `data`, whole sectors (at most a transfer's worth), at `lba`.
    fn write(&self, lba: u64, data: Vec<u8>) -> Result<(), FsError>;
    /// Makes what was written durable.
    fn flush(&self) -> Result<(), FsError>;
}

/// The home disk's slots.
pub struct Slots<D> {
    disk: D,
    sectors: u64,
    /// The newest snapshot's generation.
    generation: u64,
    /// The slot the next save goes to.
    next_slot: u64,
}

/// The header of a slot that holds a snapshot.
struct Header {
    generation: u64,
    len: u64,
    crc: u32,
}

/// What the disk held as its slots were loaded.
pub enum Loaded {
    /// The newest snapshot that read back whole.
    Restored(Tree),
    /// No snapshot: a new disk, which the first save writes.
    Empty,
    /// A snapshot, or what may be one, and none that could be restored:
    /// the disk is not to be written.
    Unreadable,
}

/// Why a slot's snapshot was not restored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ignored {
    /// The disk failed to give its header or its data.
    Unread,
    /// Its header or its data is not what was written.
    Damaged,
    /// It could not be read back into memory.
    Unrestored(ReadError),
}

impl fmt::Display for Ignored {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Ignored::Unread => f.write_str("could not be read from the disk"),
            Ignored::Damaged => f.write_str("is damaged"),
            Ignored::Unrestored(e) => write!(f, "cannot be restored ({e})"),
        }
    }
}

/// What [`Slots::load`] found: the home, if one was restored, and the
/// slots it passed over, each with why.
pub struct Load {
    pub outcome: Loaded,
    pub ignored: Vec<(u64, Ignored)>,
}

impl<D: Disk> Slots<D> {
    /// The slots of `disk`, of `sectors` sectors ([`MIN_SECTORS`] at
    /// least).
    pub fn new(disk: D, sectors: u64) -> Slots<D> {
        Slots { disk, sectors, generation: 0, next_slot: 0 }
    }

    fn slot_start(&self, slot: u64) -> u64 {
        if slot == 0 { SLOT0 } else { self.sectors / 2 }
    }

    /// Bytes of snapshot data a slot can hold.
    pub fn capacity(&self) -> usize {
        ((self.sectors / 2 - SLOT0 - 1) as usize) * SECTOR
    }

    /// Reads `count` sectors (at most a transfer's worth) from `lba`.
    fn read(&self, lba: u64, count: usize) -> Result<Vec<u8>, FsError> {
        let data = self.disk.read(lba, count)?;
        if data.len() != count * SECTOR {
            return Err(FsError::Io);
        }
        Ok(data)
    }

    /// Writes `data` (at most a transfer's worth), padded to whole sectors,
    /// at `lba`.
    fn write(&self, lba: u64, data: &[u8]) -> Result<(), FsError> {
        let mut buf = data.to_vec();
        buf.resize(data.len().next_multiple_of(SECTOR), 0);
        self.disk.write(lba, buf)
    }

    /// The header of `slot`, if it holds a snapshot; an error if it may
    /// hold one that its header does not tell of (the sector cannot be
    /// read, or says what no save wrote).
    fn header(&self, slot: u64) -> Result<Option<Header>, Ignored> {
        let h = self.read(self.slot_start(slot), 1).map_err(|_| Ignored::Unread)?;
        if h[0..8] != MAGIC {
            return Ok(None);
        }
        let word = |at: usize| u64::from_le_bytes(h[at..at + 8].try_into().unwrap_or_default());
        let header = Header {
            generation: word(8),
            len: word(16),
            crc: u32::from_le_bytes(h[24..28].try_into().unwrap_or_default()),
        };
        // A snapshot fits in its slot, and its generation has one after it.
        if header.len > self.capacity() as u64 || header.generation == u64::MAX {
            return Err(Ignored::Damaged);
        }
        Ok(Some(header))
    }

    /// Restores `/home` from the newest snapshot that reads back whole,
    /// each read into a file system that `fresh` makes.
    pub fn load(&mut self, fresh: impl Fn() -> Tree, samples: &Samples) -> Load {
        let mut ignored = Vec::new();
        let mut found: Vec<(u64, Header)> = Vec::new();
        for slot in 0..2 {
            match self.header(slot) {
                Ok(Some(h)) => found.push((slot, h)),
                Ok(None) => {}
                Err(why) => ignored.push((slot, why)),
            }
        }
        // Newest first. Until one is restored, the next save goes where the
        // older is (or to slot 0), keeping the newest.
        found.sort_by_key(|(_, h)| core::cmp::Reverse(h.generation));
        self.generation = found.first().map_or(0, |(_, h)| h.generation);
        self.next_slot = match found.as_slice() {
            [_, (older, _)] => *older,
            [(only, _)] => 1 - only,
            _ => 0,
        };
        for (slot, h) in &found {
            let mut ram = fresh();
            let mut src = DiskSource::new(self, self.slot_start(*slot) + 1, h.len);
            let why = match snapshot::read(&mut src, h.len, &mut ram, samples) {
                Ok(()) if src.hasher.clone().finalize() == h.crc => {
                    self.next_slot = 1 - slot;
                    return Load { outcome: Loaded::Restored(ram), ignored };
                }
                // What the disk did not give says nothing of what it holds.
                _ if src.failed => Ignored::Unread,
                Ok(()) => Ignored::Damaged,
                Err(e) => Ignored::Unrestored(e),
            };
            ignored.push((*slot, why));
        }
        let outcome = if ignored.is_empty() { Loaded::Empty } else { Loaded::Unreadable };
        Load { outcome, ignored }
    }

    /// Writes a snapshot of `/home` in `ram`, `len` bytes long
    /// (`snapshot::len`), into the slot that does not hold the newest: data
    /// first, then its header.
    pub fn save(&mut self, ram: &Tree, samples: &Samples, len: usize) -> Result<(), FsError> {
        if len > self.capacity() {
            return Err(FsError::NoSpace);
        }
        // `header` takes no snapshot for one whose generation has none
        // after it, so there is one.
        let generation = self.generation.checked_add(1).ok_or(FsError::Io)?;
        let start = self.slot_start(self.next_slot);
        let mut sink = DiskSink::new(self, start + 1);
        snapshot::write(ram, samples, &mut sink);
        let (written, crc) = sink.finish()?;
        if written != len {
            // Measured and written the same way: not the tree it measured.
            return Err(FsError::Io);
        }
        self.disk.flush()?;
        let mut header = [0u8; SECTOR];
        header[0..8].copy_from_slice(&MAGIC);
        header[8..16].copy_from_slice(&generation.to_le_bytes());
        header[16..24].copy_from_slice(&(len as u64).to_le_bytes());
        header[24..28].copy_from_slice(&crc.to_le_bytes());
        self.write(start, &header)?;
        self.disk.flush()?;
        self.generation = generation;
        self.next_slot = 1 - self.next_slot;
        Ok(())
    }
}

/// A snapshot's bytes read from the disk a transfer at a time, and their
/// checksum.
struct DiskSource<'a, D> {
    slots: &'a Slots<D>,
    /// The next sector to read, and the snapshot's bytes still on the disk.
    lba: u64,
    left: u64,
    buf: Vec<u8>,
    pos: usize,
    hasher: crc32fast::Hasher,
    /// The disk failed a read.
    failed: bool,
}

impl<D> DiskSource<'_, D> {
    fn new(slots: &Slots<D>, lba: u64, len: u64) -> DiskSource<'_, D> {
        DiskSource { slots, lba, left: len, buf: Vec::new(), pos: 0, hasher: crc32fast::Hasher::new(), failed: false }
    }
}

impl<D: Disk> Source for DiskSource<'_, D> {
    fn read(&mut self, out: &mut [u8]) -> bool {
        let mut done = 0;
        while done < out.len() {
            if self.pos == self.buf.len() {
                if self.left == 0 {
                    return false;
                }
                let bytes = self.left.min(TRANSFER as u64) as usize;
                let sectors = bytes.div_ceil(SECTOR);
                let Ok(mut data) = self.slots.read(self.lba, sectors) else {
                    self.failed = true;
                    return false;
                };
                data.truncate(bytes);
                self.hasher.update(&data);
                self.buf = data;
                self.pos = 0;
                self.lba += sectors as u64;
                self.left -= bytes as u64;
            }
            let n = (out.len() - done).min(self.buf.len() - self.pos);
            out[done..done + n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
            done += n;
            self.pos += n;
        }
        true
    }
}

/// Writes a snapshot to the disk a transfer at a time, and its checksum.
/// The first failure stops it.
struct DiskSink<'a, D> {
    slots: &'a Slots<D>,
    /// The next sector to write.
    lba: u64,
    buf: Vec<u8>,
    written: usize,
    hasher: crc32fast::Hasher,
    failed: Option<FsError>,
}

impl<D: Disk> DiskSink<'_, D> {
    fn new(slots: &Slots<D>, lba: u64) -> DiskSink<'_, D> {
        DiskSink {
            slots,
            lba,
            buf: Vec::with_capacity(TRANSFER),
            written: 0,
            hasher: crc32fast::Hasher::new(),
            failed: None,
        }
    }

    /// Writes what is buffered.
    fn drain(&mut self) {
        if self.failed.is_none()
            && !self.buf.is_empty()
            && let Err(e) = self.slots.write(self.lba, &self.buf)
        {
            self.failed = Some(e);
        }
        self.lba += self.buf.len().div_ceil(SECTOR) as u64;
        self.buf.clear();
    }

    /// Writes the rest; returns how many bytes there were and their
    /// checksum.
    fn finish(mut self) -> Result<(usize, u32), FsError> {
        self.drain();
        match self.failed {
            Some(e) => Err(e),
            None => Ok((self.written, self.hasher.finalize())),
        }
    }
}

impl<D: Disk> Sink for DiskSink<'_, D> {
    fn bytes(&mut self, mut b: &[u8]) {
        if self.failed.is_some() {
            return;
        }
        self.written += b.len();
        self.hasher.update(b);
        while !b.is_empty() {
            let n = b.len().min(TRANSFER - self.buf.len());
            self.buf.extend_from_slice(&b[..n]);
            b = &b[n..];
            if self.buf.len() == TRANSFER {
                self.drain();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use alloc::rc::Rc;
    use alloc::string::String;
    use alloc::vec;
    use core::cell::{Cell, RefCell};
    use core::sync::atomic::{AtomicU64, Ordering};

    use super::*;
    use crate::tree::{Data, Kind};

    /// A disk in memory, which can be told to fail the reads of some of
    /// its sectors; clones are the same disk.
    #[derive(Clone)]
    struct MemDisk {
        bytes: Rc<RefCell<Vec<u8>>>,
        /// Reads that touch a sector from the first to before the second
        /// fail.
        failing: Rc<Cell<(u64, u64)>>,
        writes: Rc<Cell<usize>>,
    }

    const SECTORS: u64 = 4096;

    impl MemDisk {
        fn new() -> MemDisk {
            MemDisk {
                bytes: Rc::new(RefCell::new(vec![0; SECTORS as usize * SECTOR])),
                failing: Rc::new(Cell::new((0, 0))),
                writes: Rc::new(Cell::new(0)),
            }
        }

        fn slots(&self) -> Slots<MemDisk> {
            Slots::new(self.clone(), SECTORS)
        }

        /// Flips a bit of the sector `lba`.
        fn damage(&self, lba: u64) {
            self.bytes.borrow_mut()[lba as usize * SECTOR + 40] ^= 1;
        }
    }

    impl Disk for MemDisk {
        fn read(&self, lba: u64, count: usize) -> Result<Vec<u8>, FsError> {
            let (from, to) = self.failing.get();
            if lba < to && lba + count as u64 > from {
                return Err(FsError::Io);
            }
            let at = lba as usize * SECTOR;
            self.bytes.borrow().get(at..at + count * SECTOR).map(<[u8]>::to_vec).ok_or(FsError::Io)
        }

        fn write(&self, lba: u64, data: Vec<u8>) -> Result<(), FsError> {
            let at = lba as usize * SECTOR;
            self.writes.set(self.writes.get() + 1);
            self.bytes.borrow_mut().get_mut(at..at + data.len()).ok_or(FsError::Io)?.copy_from_slice(&data);
            Ok(())
        }

        fn flush(&self) -> Result<(), FsError> {
            Ok(())
        }
    }

    fn clock() -> u64 {
        static NOW: AtomicU64 = AtomicU64::new(1_000);
        NOW.fetch_add(1, Ordering::Relaxed)
    }

    fn fresh() -> Tree {
        let mut t = Tree::new(false, 1, clock);
        t.mkdir_all(&["home", "user"]).unwrap();
        t
    }

    /// A home with a note that says `text`.
    fn home(text: &str) -> Tree {
        let mut t = fresh();
        t.create(&["home", "user", "note.txt"], Kind::File(Data::owned(text.as_bytes().to_vec()))).unwrap();
        t
    }

    fn save(slots: &mut Slots<MemDisk>, text: &str) {
        let (ram, samples) = (home(text), Samples::new([]));
        slots.save(&ram, &samples, snapshot::len(&ram, &samples)).unwrap();
    }

    /// The note of the home `slots` restores, or what it found instead.
    fn note(slots: &mut Slots<MemDisk>) -> Result<String, &'static str> {
        match slots.load(fresh, &Samples::new([])).outcome {
            Loaded::Restored(t) => {
                let id = t.lookup(&["home", "user", "note.txt"]).unwrap();
                match &t.node(id).unwrap().kind {
                    Kind::File(d) => Ok(String::from_utf8(d.bytes().to_vec()).unwrap()),
                    _ => Err("no note"),
                }
            }
            Loaded::Empty => Err("empty"),
            Loaded::Unreadable => Err("unreadable"),
        }
    }

    #[test]
    fn the_newest_snapshot_is_restored() {
        let disk = MemDisk::new();
        let mut slots = disk.slots();
        assert_eq!(note(&mut slots), Err("empty"));
        for text in ["one", "two", "three"] {
            save(&mut slots, text);
            assert_eq!(note(&mut disk.slots()).as_deref(), Ok(text));
        }
    }

    /// A save cut short leaves its slot with the header of the snapshot it
    /// was writing over: the other slot, the newest whole one, is restored,
    /// and the next save goes to the slot cut short.
    #[test]
    fn a_save_cut_short_loses_only_itself() {
        let disk = MemDisk::new();
        let mut slots = disk.slots();
        save(&mut slots, "one");
        save(&mut slots, "two");
        // The third save would go to slot 0, where "one" is.
        disk.damage(SLOT0 + 1);
        let mut again = disk.slots();
        let load = again.load(fresh, &Samples::new([]));
        assert!(matches!(load.outcome, Loaded::Restored(_)));
        assert_eq!(load.ignored, []);
        save(&mut again, "three");
        assert_eq!(note(&mut disk.slots()).as_deref(), Ok("three"));
        // And the one after it where "two" was: both slots are whole again.
        save(&mut again, "four");
        disk.damage(SLOT0 + 1);
        assert_eq!(note(&mut disk.slots()).as_deref(), Ok("four"));
    }

    /// The disk fails its reads as the computer starts: what it holds is
    /// not a new disk's, and is there when the disk answers again.
    #[test]
    fn a_disk_that_fails_to_read_is_not_a_new_one() {
        let disk = MemDisk::new();
        let mut slots = disk.slots();
        save(&mut slots, "one");
        save(&mut slots, "two");
        // Every read fails; then the headers read and the snapshots do not;
        // then one header alone fails, the one of the newest.
        for failing in [(0, SECTORS), (SLOT0 + 1, SECTORS / 2), (SECTORS / 2, SECTORS / 2 + 1)] {
            disk.failing.set(failing);
            let load = disk.slots().load(fresh, &Samples::new([]));
            match failing {
                (0, _) => {
                    assert!(matches!(load.outcome, Loaded::Unreadable));
                    assert_eq!(load.ignored, [(0, Ignored::Unread), (1, Ignored::Unread)]);
                }
                // Slot 0's snapshot cannot be read; slot 1's, the newest, can.
                (_, to) if to == SECTORS / 2 => assert!(matches!(load.outcome, Loaded::Restored(_))),
                // The newest's header cannot be read: the one before it is
                // restored.
                _ => {
                    assert!(matches!(load.outcome, Loaded::Restored(_)));
                    assert_eq!(load.ignored, [(1, Ignored::Unread)]);
                }
            }
        }
        // The only snapshot there is cannot be read.
        let disk = MemDisk::new();
        save(&mut disk.slots(), "only");
        disk.failing.set((SLOT0 + 1, SLOT0 + 2));
        let load = disk.slots().load(fresh, &Samples::new([]));
        assert!(matches!(load.outcome, Loaded::Unreadable));
        assert_eq!(load.ignored, [(0, Ignored::Unread)]);
        disk.failing.set((0, 0));
        assert_eq!(note(&mut disk.slots()).as_deref(), Ok("only"));
    }

    /// Snapshots that are damaged are not a new disk's either: nothing
    /// says they are past recovering.
    #[test]
    fn damaged_snapshots_are_not_a_new_disk() {
        let disk = MemDisk::new();
        let mut slots = disk.slots();
        save(&mut slots, "one");
        save(&mut slots, "two");
        disk.damage(SLOT0 + 1);
        disk.damage(SECTORS / 2 + 1);
        let load = disk.slots().load(fresh, &Samples::new([]));
        assert!(matches!(load.outcome, Loaded::Unreadable));
        assert_eq!(load.ignored.len(), 2);
        assert!(load.ignored.iter().all(|(_, why)| matches!(why, Ignored::Damaged | Ignored::Unrestored(_))));
    }

    /// A header that says what no save wrote (a snapshot larger than its
    /// slot, a generation with none after it) is passed over, and is not
    /// the generation the next save follows.
    #[test]
    fn a_header_no_save_wrote_is_passed_over() {
        for (at, value) in [(8, u64::MAX), (16, u64::MAX)] {
            let disk = MemDisk::new();
            let mut slots = disk.slots();
            save(&mut slots, "one");
            save(&mut slots, "two");
            // Slot 0's header, where "one" is.
            let header = SLOT0 as usize * SECTOR;
            disk.bytes.borrow_mut()[header + at..header + at + 8].copy_from_slice(&value.to_le_bytes());
            let mut again = disk.slots();
            let load = again.load(fresh, &Samples::new([]));
            assert!(matches!(load.outcome, Loaded::Restored(_)));
            assert_eq!(load.ignored, [(0, Ignored::Damaged)]);
            save(&mut again, "three");
            assert_eq!(note(&mut disk.slots()).as_deref(), Ok("three"));
        }
    }

    #[test]
    fn a_home_larger_than_a_slot_is_not_saved() {
        let disk = MemDisk::new();
        let mut slots = disk.slots();
        let mut ram = fresh();
        let large = Data::owned(vec![7; slots.capacity()]);
        ram.create(&["home", "user", "large"], Kind::File(large)).unwrap();
        let samples = Samples::new([]);
        assert_eq!(slots.save(&ram, &samples, snapshot::len(&ram, &samples)), Err(FsError::NoSpace));
        assert_eq!(disk.writes.get(), 0);
    }
}
