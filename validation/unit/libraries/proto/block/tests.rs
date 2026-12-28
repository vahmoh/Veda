// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of who may use which disk, what is served of one, and what they
//! are called; and the disks the tests here and in `requests` serve
//! ([`Fake`]).

use alloc::vec;
use core::cell::{Cell, RefCell};

use disks::memory::Memory as Image;
use runtime::object::Handle;

use super::*;

/// Memory of [`Fake`]'s disks, which knows how much of it there is.
pub(super) struct Ram {
    pub bytes: RefCell<Vec<u8>>,
    in_use: Rc<Cell<usize>>,
}

impl Memory for Ram {
    fn size(&self) -> usize {
        self.bytes.borrow().len()
    }

    fn read(&self, at: usize, out: &mut [u8]) -> Result<(), Error> {
        out.copy_from_slice(self.bytes.borrow().get(at..at + out.len()).ok_or(Error::OutOfRange)?);
        Ok(())
    }

    fn write(&mut self, at: usize, data: &[u8]) -> Result<(), Error> {
        self.bytes.get_mut().get_mut(at..at + data.len()).ok_or(Error::OutOfRange)?.copy_from_slice(data);
        Ok(())
    }

    fn share(&self) -> Result<Vmo, Error> {
        Ok(Vmo::from_handle(Handle::invalid()))
    }
}

impl Drop for Ram {
    fn drop(&mut self) {
        self.in_use.set(self.in_use.get() - self.size());
    }
}

/// What a disk was told to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Told {
    Read { lba: u64, count: u32, at: usize },
    Write { lba: u64, count: u32, at: usize },
    Flush,
    Discard { lba: u64, count: u32 },
}

/// Disks that do what they are told when the test says so ([`Fake::end`]),
/// and remember it.
pub(super) struct Fake {
    pub images: Vec<Image>,
    /// The commands that were begun and have not ended: what each is told
    /// by, its disk and what it is.
    pub under_way: Vec<(u64, usize, Command<Ram>)>,
    /// How many of them there may be.
    pub room: usize,
    /// Each command that was begun, with its disk.
    pub told: Vec<(usize, Told)>,
    /// How much memory there is, in bytes, and how much of it is in use.
    pub memory: usize,
    pub in_use: Rc<Cell<usize>>,
    pub resets: u64,
    /// It was waited for since the last command ended.
    waited: bool,
}

impl Fake {
    pub fn new(images: Vec<Image>) -> Fake {
        Fake {
            images,
            under_way: Vec::new(),
            room: 8,
            told: Vec::new(),
            memory: 64 << 20,
            in_use: Rc::default(),
            resets: 0,
            waited: false,
        }
    }

    /// Has the command at `index` of those under way done: what tells which
    /// it was, and how it ended.
    pub fn end(&mut self, index: usize) -> (u64, Result<(), BlockError>) {
        let (id, disk, command) = self.under_way.remove(index);
        let image = &mut self.images[disk];
        let size = image.sector_size() as usize;
        let done = match command {
            Command::Transfer(Transfer { write, lba, count, memory, at }) => {
                let mut memory = memory.bytes.borrow_mut();
                let bytes = &mut memory[at..at + count as usize * size];
                if write { image.write(lba, bytes) } else { image.read(lba, bytes) }
            }
            Command::Flush => image.flush(),
            // What is kept no more reads as anything.
            Command::Discard { lba, count } => image.write(lba, &vec![0xDD; count as usize * size]),
        };
        (id, done.map_err(|_| BlockError::Io))
    }
}

impl Disks for Fake {
    type Memory = Ram;

    fn memory(&mut self, bytes: usize) -> Option<Ram> {
        let in_use = self.in_use.get() + bytes;
        if in_use > self.memory {
            return None;
        }
        self.in_use.set(in_use);
        Some(Ram { bytes: RefCell::new(vec![0; bytes]), in_use: Rc::clone(&self.in_use) })
    }

    fn has_room(&self) -> bool {
        self.under_way.len() < self.room
    }

    fn begin(&mut self, id: u64, disk: usize, command: Command<Ram>) {
        assert!(self.has_room());
        let told = match &command {
            &Command::Transfer(Transfer { write: false, lba, count, at, .. }) => Told::Read { lba, count, at },
            &Command::Transfer(Transfer { lba, count, at, .. }) => Told::Write { lba, count, at },
            Command::Flush => Told::Flush,
            &Command::Discard { lba, count } => Told::Discard { lba, count },
        };
        // A request with commands for nothing would never be done.
        assert!(!matches!(
            told,
            Told::Read { count: 0, .. } | Told::Write { count: 0, .. } | Told::Discard { count: 0, .. }
        ));
        self.told.push((disk, told));
        self.under_way.push((id, disk, command));
    }

    fn wait(&mut self, _others: &mut WaitSet, _until: u64) -> Vec<(u64, u32)> {
        self.waited = true;
        Vec::new()
    }

    fn ended(&mut self) -> Vec<(u64, Result<(), BlockError>)> {
        let count = if core::mem::take(&mut self.waited) { self.under_way.len() } else { 0 };
        (0..count).map(|_| self.end(0)).collect()
    }

    fn resets(&self) -> u64 {
        self.resets
    }
}

pub(super) fn disk(sectors: u64, sector_size: u32, read_only: bool) -> BlockInfo {
    BlockInfo { sectors, sector_size, read_only, serial: String::from("veda-home"), model: String::new() }
}

fn served(info: BlockInfo) -> Served {
    let limits = Limits { transfer: 8192, discard: 0 };
    Served { id: info.serial.clone(), info, limits, description: String::new() }
}

fn who(name: &str, service: bool) -> ClientIdentity {
    ClientIdentity { koid: 9, name: String::from(name), service, app: !service, ..Default::default() }
}

#[test]
fn only_the_file_system_may_use_a_home() {
    for home in [What::Disk(HOME_DISK), What::Home] {
        assert!(may_use(&who("filesystem", true), home));
        // An application may take the file system's name, but is none.
        assert!(!may_use(&who("filesystem", false), home));
        assert!(!may_use(&who("shell", true), home));
        assert!(!may_use(&who("terminal", false), home));
        assert!(!may_use(&who("models", true), home));
        assert!(!may_use(&ClientIdentity::default(), home));
    }
}

#[test]
fn only_the_models_service_may_use_the_models() {
    for models in [What::Disk(MODEL_DISK), What::Models] {
        assert!(may_use(&who("models", true), models));
        assert!(!may_use(&who("models", false), models));
        // Each has one user: the file system keeps nothing with the
        // models, and the models service reads nothing else.
        assert!(!may_use(&who("filesystem", true), models));
        assert!(!may_use(&who("agent", true), models));
    }
}

#[test]
fn only_the_installer_may_use_a_disk_whole() {
    // A PC's disk, with whatever systems are on it.
    let disk = What::Disk("S4EVNF0M123456");
    assert!(may_use(&who("installer", true), disk));
    // An application may take the installer's name, but is none.
    assert!(!may_use(&who("installer", false), disk));
    for other in ["filesystem", "models", "shell", "device-manager", "agent"] {
        assert!(!may_use(&who(other, true), disk), "{other}");
    }
    assert!(!may_use(&who("terminal", false), disk));
    assert!(!may_use(&ClientIdentity::default(), disk));
    // It installs on a disk Veda had to itself too, but has no business
    // in the partitions of a Veda that is installed.
    assert!(may_use(&who("installer", true), What::Disk(HOME_DISK)));
    assert!(may_use(&who("installer", true), What::Disk(MODEL_DISK)));
    assert!(!may_use(&who("installer", true), What::Home));
    assert!(!may_use(&who("installer", true), What::Models));
}

/// A disk of 64 MiB with a Windows partition, and a Veda installed beside
/// it: its system, its home and its models.
fn shared_disk() -> (Image, [Guid; 2]) {
    use disks::gpt::{NewPartition, Table, protective_mbr};
    use disks::{Span, kinds};
    let sectors = 64 * 2048;
    let mut image = Image::new(512, sectors);
    image.write(0, &protective_mbr(512, sectors)).unwrap();
    let mut table = Table::new(512, sectors, Guid::random([1; 16])).unwrap();
    let windows = Guid::parse("ebd0a0a2-b9e5-4433-87c0-68b6b72699c7").unwrap();
    let (home, models) = (Guid::random([3; 16]), Guid::random([4; 16]));
    for (i, (type_guid, guid, mib)) in [
        (windows, Guid::random([2; 16]), 8),
        (kinds::VEDA_SYSTEM, Guid::random([5; 16]), 8),
        (kinds::VEDA_HOME, home, 16),
        (kinds::VEDA_MODELS, models, 24),
    ]
    .into_iter()
    .enumerate()
    {
        let first = (1 + i as u64 * 8).max(if i == 3 { 33 } else { 0 }) * 2048;
        let span = Span { first, last: first + mib * 2048 - 1 };
        table.add(&NewPartition { type_guid, guid, span, name: "" }).unwrap();
    }
    table.write(&mut image).unwrap();
    (image, [home, models])
}

#[test]
fn of_a_shared_disk_only_vedas_home_and_models_are_served() {
    let (image, [home, models]) = shared_disk();
    let mut disks = Fake::new(vec![image]);
    let found = veda_partitions(&mut disks, 0, &served(disk(64 * 2048, 512, false)));
    // Not the other system's partition, nor Veda's system partition, which
    // no service of a running Veda reads.
    assert_eq!(found.len(), 2);
    assert_eq!((found[0].what, found[0].first, found[0].info.sectors), (What::Home, 17 * 2048, 16 * 2048));
    assert_eq!((found[1].what, found[1].first, found[1].info.sectors), (What::Models, 33 * 2048, 24 * 2048));
    assert_eq!(found[0].id, partition_id(&home));
    assert_eq!(service_name(&found[1].id), partition_service(&format!("{models}")).unwrap());
    assert_eq!(found[0].info.sector_size, 512);
    // The table was read, at most as much at once as the disk takes, and
    // nothing written. The memory for it is free again.
    assert!(disks.told.iter().all(|&(disk, told)| disk == 0 && matches!(told, Told::Read { count: 1..=16, .. })));
    assert_eq!((disks.under_way.len(), disks.in_use.get()), (0, 0));
}

#[test]
fn a_disk_without_a_whole_table_has_no_partitions_to_serve() {
    let whole = served(disk(64 * 2048, 512, false));
    // No table: a disk Veda has to itself, or another system's.
    let mut disks = Fake::new(vec![Image::new(512, 64 * 2048)]);
    assert_eq!(veda_partitions(&mut disks, 0, &whole), []);
    // A table of which both copies are damaged.
    let (mut image, _) = shared_disk();
    image.bytes[512 + 40] ^= 1;
    let last = image.bytes.len() - 512;
    image.bytes[last + 40] ^= 1;
    let mut disks = Fake::new(vec![image]);
    assert_eq!(veda_partitions(&mut disks, 0, &whole), []);
    // A disk that fails its reads: it ends before it says it does.
    let mut disks = Fake::new(vec![Image::new(512, 0)]);
    assert_eq!(veda_partitions(&mut disks, 0, &whole), []);
    assert!(!disks.told.is_empty());
    // One of sectors no table is read in, and no memory to read into.
    let mut disks = Fake::new(vec![Image::new(512, 100)]);
    assert_eq!(veda_partitions(&mut disks, 0, &served(disk(100, 0, false))), []);
    disks.memory = 0;
    assert_eq!(veda_partitions(&mut disks, 0, &whole), []);
    assert_eq!(disks.told, []);
    // What names no partition.
    assert_eq!(partition_service("veda-home"), None);
    assert_eq!(partition_service(""), None);
}

#[test]
fn disks_are_named_by_what_they_say_fit_for_a_name() {
    assert_eq!(device_text(b"veda-home\0\0\0\0\0\0\0\0\0\0\0"), "veda-home");
    assert_eq!(device_text(b"  S4EVNF0M123456     "), "S4EVNF0M123456");
    // Nothing of a line of its own in the log, nor a name below another's.
    assert_eq!(device_text(b"veda\nhome/\x1b[2J\xff"), "vedahome[2J");
    assert_eq!(device_text(b"\0veda-home"), "");
    assert_eq!(device_text(b"    "), "");
    assert_eq!(disk_id("veda-home", "pci-00:04.0"), "veda-home");
    assert_eq!(disk_id("", "pci-00:04.0"), "pci-00:04.0");
    assert_eq!(service_name(&disk_id("", "nvme-00:05.0")), "block/nvme-00:05.0");
}

#[test]
fn a_disk_of_any_size_has_a_size_in_mib() {
    assert_eq!(disk(2048, 512, false).mib(), 1);
    assert_eq!(disk(u64::MAX, 4096, false).mib(), u64::MAX >> 20);
}
