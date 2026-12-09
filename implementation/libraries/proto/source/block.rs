// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The block device protocol: sector-level access to a disk, and how disk
//! drivers serve it ([`serve`]).
//!
//! A disk driver registers one service per disk, named after the disk's
//! serial number (see [`service_name`] and [`disk_id`]), so that clients can
//! find a particular disk without probing.
//!
//! **Partitions.** An installed Veda shares its disk with other operating
//! systems, and keeps its home and its language models in partitions of
//! its own (`disks::kinds`). [`serve`] reads each disk's partition table
//! and registers each of those partitions as a service of its own, named
//! after the partition's GUID ([`partition_id`]): a connection to one
//! reaches the partition's sectors and no others, checked here, in the
//! driver, whatever its client asks for. No other system's partition is
//! served at all.
//!
//! **Who may use what** ([`may_use`]). Each has one user. A home partition
//! (and the home disk of a Veda that has a disk to itself, [`HOME_DISK`])
//! is the file system's alone: it decides who reads and writes what of the
//! files there (`/home/.private`), which anyone else reading or writing
//! their sectors would bypass. A model partition (and the model disk,
//! [`MODEL_DISK`]) is the models service's alone, which keeps the language
//! models on it (documentation/MODELS.md) and decides who fetches and
//! removes them. A disk whole, with every system's partitions, is the
//! installer's alone ([`INSTALLER`]), a service that runs only while Veda
//! is being installed (documentation/INSTALLING.md).

use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use abi::signals;
use disks::kinds::Kind;
use disks::{DiskError, Guid, Sectors};
use ipc::{Bytes, WaitSet, enumeration, message, protocol};
use runtime::object::Channel;
use runtime::println;

use crate::init::ClientIdentity;

enumeration! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum BlockError {
        /// The device reported an error.
        Io = 1,
        /// The request goes past the end of the disk.
        OutOfRange = 2,
        ReadOnly = 3,
        /// Bad arguments (unaligned data, too large a transfer).
        Invalid = 4,
    }
}

impl core::fmt::Display for BlockError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            BlockError::Io => "I/O error",
            BlockError::OutOfRange => "beyond the end of the disk",
            BlockError::ReadOnly => "the disk is read-only",
            BlockError::Invalid => "invalid request",
        })
    }
}

message! {
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct BlockInfo {
        /// Capacity in sectors.
        pub sectors: u64,
        /// Bytes per sector (512 for virtio).
        pub sector_size: u32,
        pub read_only: bool,
        /// The disk's serial number ("" if it has none).
        pub serial: String,
        /// What the disk says it is, its maker's name for it ("" if it
        /// says nothing).
        pub model: String,
    }
}

impl BlockInfo {
    /// The disk's capacity in MiB (for the log; as large as a `u64` holds,
    /// whatever its device says).
    pub fn mib(&self) -> u64 {
        self.sectors.saturating_mul(self.sector_size as u64) >> 20
    }
}

/// Largest transfer of one `read` or `write`, in bytes.
pub const MAX_TRANSFER: u32 = 32 * 1024;

/// The service name of the disk with serial number `serial`.
pub fn service_name(serial: &str) -> String {
    format!("block/{serial}")
}

protocol! {
    /// A disk.
    pub mod block = "block" {
        1 => fn info() -> BlockInfo;
        /// Reads `count` sectors starting at sector `lba` (at most
        /// `MAX_TRANSFER` bytes).
        2 => fn read(lba: u64, count: u32) -> Result<Bytes, BlockError>;
        /// Writes whole sectors starting at sector `lba`.
        3 => fn write(lba: u64, data: Bytes) -> Result<(), BlockError>;
        /// Makes previous writes durable.
        4 => fn flush() -> Result<(), BlockError>;
    }
}

/// The serial number of the home disk of a Veda that has a disk to itself
/// (a development machine's), and the program that may use it and every
/// home partition: the file system, a system service of this name.
pub const HOME_DISK: &str = "veda-home";
pub const CLIENT: &str = "filesystem";

/// The serial number of the model disk, and the program that may use it
/// and every model partition: the models service, a system service of this
/// name.
pub const MODEL_DISK: &str = "veda-models";
pub const MODEL_CLIENT: &str = "models";

/// The program that may use a disk whole: the installer, a system service
/// of this name, which `init` starts only where Veda is being installed.
pub const INSTALLER: &str = "installer";

/// What of a disk a connection is to: the disk whole (named by its id, as
/// [`disk_id`] gives it), or one of the partitions an installed Veda keeps
/// on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What<'a> {
    Disk(&'a str),
    Home,
    Models,
}

/// Whether `who` may use `what`: the file system alone a home, the models
/// service alone the models, each deciding who reads and writes what of
/// the files it keeps there; and the installer alone a disk whole (the
/// home disk and the model disk too, which it may be told to install on).
pub fn may_use(who: &ClientIdentity, what: What) -> bool {
    let whole = matches!(what, What::Disk(_));
    let user = match what {
        What::Home | What::Disk(HOME_DISK) => CLIENT,
        What::Models | What::Disk(MODEL_DISK) => MODEL_CLIENT,
        What::Disk(_) => INSTALLER,
    };
    who.service && (who.name == user || whole && who.name == INSTALLER)
}

/// What a partition of a Veda installed on a disk is called (it is served
/// as `block/<id>`): `gpt-` and its GUID, as partition tables write one.
pub fn partition_id(guid: &Guid) -> String {
    format!("gpt-{guid}")
}

/// The service name of the partition whose GUID `text` writes (what
/// `home=` on the kernel command line names); `None` if it writes none.
pub fn partition_service(text: &str) -> Option<String> {
    Guid::parse(text).map(|guid| service_name(&partition_id(&guid)))
}

/// What a disk tells of itself (its serial number, its model) as text fit
/// for its name and the log: of `raw` (ASCII, padded with spaces or ended
/// by a NUL), its printable characters but `/` (which would put its name
/// below another's), without the padding.
pub fn device_text(raw: &[u8]) -> String {
    let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
    let text: String = raw[..end]
        .iter()
        .filter(|&&b| b == b' ' || (b.is_ascii_graphic() && b != b'/'))
        .map(|&b| char::from(b))
        .collect();
    String::from(text.trim())
}

/// What a disk is called (it is served as `block/<id>`): its serial number,
/// or, if it has none, where it is (`location`, which its driver words:
/// `pci-00:04.0`).
pub fn disk_id(serial: &str, location: &str) -> String {
    String::from(if serial.is_empty() { location } else { serial })
}

/// A disk a driver serves (see [`serve`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Served {
    /// What it is called: it is served as `block/<id>` (see [`disk_id`]).
    pub id: String,
    /// What `info` answers.
    pub info: BlockInfo,
    /// Where it is and what it is, for the log (`00:04.0: 64 MiB`).
    pub description: String,
}

/// What a driver does for the disks it serves: the reads, writes and
/// flushes of disk `disk` (its index in what it gave [`serve`]). Each has
/// been checked against the disk first: whole sectors, at least one and at
/// most [`MAX_TRANSFER`] bytes of them, all on the disk; no writes to a
/// read-only one.
pub trait Disks {
    /// Reads `count` sectors from sector `lba` on: `count` times the disk's
    /// sector size bytes.
    fn read(&mut self, disk: usize, lba: u64, count: u32) -> Result<Vec<u8>, BlockError>;
    /// Writes `data`, whole sectors, from sector `lba` on.
    fn write(&mut self, disk: usize, lba: u64, data: &[u8]) -> Result<(), BlockError>;
    /// Makes the disk's earlier writes durable.
    fn flush(&mut self, disk: usize) -> Result<(), BlockError>;
}

/// How many bytes `count` sectors from sector `lba` of the disk `info`
/// describes are, if one request may have them: at least one sector and at
/// most [`MAX_TRANSFER`] bytes (else `Invalid`), all of them on the disk
/// (else `OutOfRange`).
fn transfer(info: &BlockInfo, lba: u64, count: u64) -> Result<usize, BlockError> {
    let bytes = count
        .checked_mul(info.sector_size as u64)
        .filter(|&bytes| bytes > 0 && bytes <= MAX_TRANSFER as u64)
        .ok_or(BlockError::Invalid)?;
    match lba.checked_add(count) {
        Some(end) if end <= info.sectors => Ok(bytes as usize),
        _ => Err(BlockError::OutOfRange),
    }
}

/// One of Veda's partitions on a disk a driver serves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Partition {
    /// What it is called ([`partition_id`]).
    pub id: String,
    /// Whether it is a home or the models'.
    pub what: What<'static>,
    /// Its first sector on the disk.
    pub first: u64,
    /// What `info` answers: its own sectors, of the disk's size.
    pub info: BlockInfo,
}

/// A disk a driver serves, as the partition table's reader reads it.
struct Reader<'a, D: ?Sized> {
    disks: &'a mut D,
    disk: usize,
    info: &'a BlockInfo,
}

impl<D: Disks + ?Sized> Sectors for Reader<'_, D> {
    fn sector_size(&self) -> u32 {
        self.info.sector_size
    }

    fn sectors(&self) -> u64 {
        self.info.sectors
    }

    fn read(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), DiskError> {
        let size = self.info.sector_size as usize;
        let most = (MAX_TRANSFER as usize / size).max(1);
        for (i, chunk) in buf.chunks_mut(most * size).enumerate() {
            let (lba, count) = (lba + (i * most) as u64, (chunk.len() / size) as u64);
            transfer(self.info, lba, count).map_err(|_| DiskError::OutOfRange)?;
            let data = self.disks.read(self.disk, lba, count as u32).map_err(|_| DiskError::Io)?;
            if data.len() != chunk.len() {
                return Err(DiskError::Io);
            }
            chunk.copy_from_slice(&data);
        }
        Ok(())
    }

    /// Nothing is written: the table is only read.
    fn write(&mut self, _lba: u64, _data: &[u8]) -> Result<(), DiskError> {
        Err(DiskError::Io)
    }

    fn flush(&mut self) -> Result<(), DiskError> {
        Ok(())
    }
}

/// The partitions an installed Veda keeps on disk `disk` (which `info`
/// describes), as its partition table names them: its homes and its
/// models. None of a disk without a table, nor of one whose table is not
/// whole (`disks::gpt::Table::open`): partitions that overlap or leave the
/// disk are nobody's to write.
pub fn veda_partitions<D: Disks + ?Sized>(disks: &mut D, disk: usize, info: &BlockInfo) -> Vec<Partition> {
    let Ok(table) = disks::gpt::Table::open(&mut Reader { disks, disk, info }) else { return Vec::new() };
    table
        .partitions()
        .into_iter()
        .filter_map(|p| {
            let what = match Kind::of(&p.type_guid) {
                Kind::VedaHome => What::Home,
                Kind::VedaModels => What::Models,
                _ => return None,
            };
            let id = partition_id(&p.guid);
            let info = BlockInfo { sectors: p.span.sectors(), serial: id.clone(), ..info.clone() };
            Some(Partition { id, what, first: p.span.first, info })
        })
        .collect()
}

/// The requests of a connection to disk `disk`, or to the partition of it
/// that begins at its sector `first`, which `info` describes: they reach
/// the driver checked against it.
struct Session<'a, D: ?Sized> {
    disks: &'a mut D,
    disk: usize,
    first: u64,
    info: &'a BlockInfo,
}

impl<D: Disks + ?Sized> block::Server for Session<'_, D> {
    fn info(&mut self) -> BlockInfo {
        self.info.clone()
    }

    fn read(&mut self, lba: u64, count: u32) -> Result<Bytes, BlockError> {
        let len = transfer(self.info, lba, count as u64)?;
        let data = self.disks.read(self.disk, self.first + lba, count)?;
        // All that was asked for, or the driver failed.
        if data.len() != len {
            return Err(BlockError::Io);
        }
        Ok(Bytes(data))
    }

    fn write(&mut self, lba: u64, data: Bytes) -> Result<(), BlockError> {
        if self.info.read_only {
            return Err(BlockError::ReadOnly);
        }
        let sector = self.info.sector_size as usize;
        if sector == 0 || !data.0.len().is_multiple_of(sector) {
            return Err(BlockError::Invalid);
        }
        transfer(self.info, lba, (data.0.len() / sector) as u64)?;
        self.disks.write(self.disk, self.first + lba, &data.0)
    }

    fn flush(&mut self) -> Result<(), BlockError> {
        self.disks.flush(self.disk)
    }
}

/// What a connection can be made to: a disk whole, or one of Veda's
/// partitions on it.
struct Offer {
    /// The disk it is, or is on (its index in what the driver serves).
    disk: usize,
    /// It is served as `block/<id>`.
    id: String,
    /// Which of Veda's partitions it is; `None`: the disk whole.
    partition: Option<What<'static>>,
    /// Its first sector on the disk, and what `info` answers.
    first: u64,
    info: BlockInfo,
}

impl Offer {
    fn what(&self) -> What<'_> {
        self.partition.unwrap_or(What::Disk(&self.id))
    }
}

/// The keys of connections, which follow the listeners' (the offers'
/// indices).
const CONNECTIONS: u64 = 1 << 32;

/// Serves the disks `served` describes, which `disks` reads and writes:
/// registers each as `block/<id>`, and each partition an installed Veda
/// keeps on one as a service of its own ([`veda_partitions`]); takes
/// connections from the one user of each (anyone else's are closed, and
/// logged), and answers each request on a connection, checked, for the
/// disk or the partition it was made to. Returns once it has neither a
/// service registered nor a connection: at once if none could be
/// registered.
pub fn serve<D: Disks + ?Sized>(disks: &mut D, served: &[Served]) {
    let mut offers: Vec<Offer> = Vec::new();
    let mut listeners: BTreeMap<u64, Channel> = BTreeMap::new();
    let mut offer = |offer: Offer, description: &str| match crate::register(&service_name(&offer.id)) {
        Ok(listener) => {
            println!("{}", description);
            listeners.insert(offers.len() as u64, listener);
            offers.push(offer);
        }
        Err(e) => println!("cannot register {}: {:?}", service_name(&offer.id), e),
    };
    for (disk, s) in served.iter().enumerate() {
        let whole = Offer { disk, id: s.id.clone(), partition: None, first: 0, info: s.info.clone() };
        offer(whole, &format!("disk {} at {}", s.id, s.description));
        for p in veda_partitions(disks, disk, &s.info) {
            let description = format!(
                "partition {} of disk {}: Veda's {}, {} MiB",
                p.id,
                s.id,
                if p.what == What::Home { "home" } else { "models" },
                p.info.mib()
            );
            offer(Offer { disk, id: p.id, partition: Some(p.what), first: p.first, info: p.info }, &description);
        }
    }
    let mut connections: BTreeMap<u64, (Channel, usize)> = BTreeMap::new();
    let mut next = CONNECTIONS;
    while !listeners.is_empty() || !connections.is_empty() {
        let mut ws = WaitSet::new();
        for (&key, channel) in listeners.iter().chain(connections.iter().map(|(key, (channel, _))| (key, channel))) {
            ws.add(channel.raw(), signals::READABLE | signals::PEER_CLOSED, key);
        }
        let Ok(ready) = ws.wait(abi::DEADLINE_INFINITE) else { continue };
        for (key, observed) in ready {
            if let Some(listener) = listeners.get(&key) {
                let offered = &offers[key as usize];
                while let Some((channel, who)) = crate::accept_with_identity(listener) {
                    if may_use(&who, offered.what()) {
                        connections.insert(next, (channel, key as usize));
                        next += 1;
                    } else {
                        println!("{} (process {}) may not use {}", who.name, who.koid, service_name(&offered.id));
                    }
                }
                // The registry is gone: no more connections come.
                if observed & signals::PEER_CLOSED != 0 {
                    listeners.remove(&key);
                }
                continue;
            }
            let Some((channel, offered)) = connections.get(&key) else { continue };
            if observed & signals::READABLE != 0 {
                let offered = &offers[*offered];
                while let Ok(msg) = channel.read() {
                    let mut session =
                        Session { disks: &mut *disks, disk: offered.disk, first: offered.first, info: &offered.info };
                    match block::dispatch(&mut session, msg) {
                        Ok(reply) => {
                            let _ = reply.send(channel);
                        }
                        Err(e) => println!("bad request: {}", e),
                    }
                }
            } else if observed & signals::PEER_CLOSED != 0 {
                connections.remove(&key);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::block::Server;
    use super::*;
    use alloc::vec;

    /// Disks that answer every request, and remember what reached them.
    #[derive(Default)]
    struct Recorded {
        /// The disk, the sector and the bytes of each request.
        requests: Vec<(usize, u64, usize)>,
        /// Reads give a sector less than asked for.
        short: bool,
        /// What disk 0 holds, for the reads that find a partition table.
        image: Option<disks::memory::Memory>,
    }

    impl Disks for Recorded {
        fn read(&mut self, disk: usize, lba: u64, count: u32) -> Result<Vec<u8>, BlockError> {
            let len = count as usize * 512 - if self.short { 512 } else { 0 };
            self.requests.push((disk, lba, len));
            if let Some(image) = &mut self.image {
                let mut data = vec![0; len];
                image.read(lba, &mut data).map_err(|_| BlockError::OutOfRange)?;
                return Ok(data);
            }
            Ok(vec![7; len])
        }

        fn write(&mut self, disk: usize, lba: u64, data: &[u8]) -> Result<(), BlockError> {
            self.requests.push((disk, lba, data.len()));
            Ok(())
        }

        fn flush(&mut self, disk: usize) -> Result<(), BlockError> {
            self.requests.push((disk, 0, 0));
            Ok(())
        }
    }

    fn disk(sectors: u64, sector_size: u32, read_only: bool) -> BlockInfo {
        BlockInfo { sectors, sector_size, read_only, serial: String::from("veda-home"), model: String::new() }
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

    /// A disk of 64 MiB with a Windows partition, and a Veda installed
    /// beside it: its system, its home and its models.
    fn shared_disk() -> (disks::memory::Memory, [Guid; 2]) {
        use disks::gpt::{NewPartition, Table, protective_mbr};
        use disks::{Span, kinds};
        let sectors = 64 * 2048;
        let mut image = disks::memory::Memory::new(512, sectors);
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
        let info = disk(64 * 2048, 512, false);
        let mut disks = Recorded { image: Some(image), ..Recorded::default() };
        let found = veda_partitions(&mut disks, 0, &info);
        // Not the other system's partition, nor Veda's system partition,
        // which no service of a running Veda reads.
        assert_eq!(found.len(), 2);
        assert_eq!((found[0].what, found[0].first, found[0].info.sectors), (What::Home, 17 * 2048, 16 * 2048));
        assert_eq!((found[1].what, found[1].first, found[1].info.sectors), (What::Models, 33 * 2048, 24 * 2048));
        assert_eq!(found[0].id, partition_id(&home));
        assert_eq!(service_name(&found[1].id), partition_service(&format!("{models}")).unwrap());
        assert_eq!(found[0].info.sector_size, 512);
        // The table was read, and nothing written.
        assert!(disks.requests.iter().all(|&(disk, _, len)| disk == 0 && len > 0));
        // A connection to the home reaches the home's sectors, wherever on
        // the disk it asks.
        disks.requests.clear();
        let mut s = Session { disks: &mut disks, disk: 0, first: found[0].first, info: &found[0].info };
        assert_eq!(s.read(0, 8).map(|b| b.0.len()), Ok(4096));
        assert_eq!(s.write(16 * 2048 - 8, Bytes(vec![1; 4096])), Ok(()));
        // Its last sector is the home's last, not the disk's.
        assert_eq!(s.read(16 * 2048 - 1, 2), Err(BlockError::OutOfRange));
        assert_eq!(s.write(16 * 2048, Bytes(vec![1; 512])), Err(BlockError::OutOfRange));
        assert_eq!(s.read(u64::MAX, 1), Err(BlockError::OutOfRange));
        assert_eq!(disks.requests, [(0, 17 * 2048, 4096), (0, 33 * 2048 - 8, 4096)]);
    }

    #[test]
    fn a_disk_without_a_whole_table_has_no_partitions_to_serve() {
        let info = disk(64 * 2048, 512, false);
        // No table: a disk Veda has to itself, or another system's.
        let blank = disks::memory::Memory::new(512, 64 * 2048);
        let mut disks = Recorded { image: Some(blank), ..Recorded::default() };
        assert_eq!(veda_partitions(&mut disks, 0, &info), []);
        // A table of which both copies are damaged.
        let (mut image, _) = shared_disk();
        image.bytes[512 + 40] ^= 1;
        let last = image.bytes.len() - 512;
        image.bytes[last + 40] ^= 1;
        let mut disks = Recorded { image: Some(image), ..Recorded::default() };
        assert_eq!(veda_partitions(&mut disks, 0, &info), []);
        // A driver that fails its reads, and a disk of sectors no table is
        // read in.
        let mut disks = Recorded { short: true, ..Recorded::default() };
        assert_eq!(veda_partitions(&mut disks, 0, &info), []);
        let mut disks = Recorded::default();
        assert_eq!(veda_partitions(&mut disks, 0, &disk(100, 0, false)), []);
        assert_eq!(disks.requests, []);
        // What names no partition.
        assert_eq!(partition_service("veda-home"), None);
        assert_eq!(partition_service(""), None);
    }

    #[test]
    fn reads_reach_the_driver_checked() {
        let info = disk(100, 512, false);
        let mut disks = Recorded::default();
        let mut s = Session { disks: &mut disks, disk: 1, first: 0, info: &info };
        assert_eq!(s.read(10, 4).map(|b| b.0.len()), Ok(2048));
        assert_eq!(s.read(0, 0), Err(BlockError::Invalid));
        assert_eq!(s.read(0, MAX_TRANSFER / 512 + 1), Err(BlockError::Invalid));
        assert_eq!(s.read(0, u32::MAX), Err(BlockError::Invalid));
        assert_eq!(s.read(97, 4), Err(BlockError::OutOfRange));
        assert_eq!(s.read(u64::MAX - 1, 4), Err(BlockError::OutOfRange));
        assert_eq!(s.read(96, 4).map(|b| b.0.len()), Ok(2048));
        assert_eq!(disks.requests, [(1, 10, 2048), (1, 96, 2048)]);
    }

    #[test]
    fn writes_reach_the_driver_checked() {
        let info = disk(100, 4096, false);
        let mut disks = Recorded::default();
        let mut s = Session { disks: &mut disks, disk: 0, first: 0, info: &info };
        assert_eq!(s.write(3, Bytes(vec![1; 8192])), Ok(()));
        assert_eq!(s.write(3, Bytes(Vec::new())), Err(BlockError::Invalid));
        assert_eq!(s.write(3, Bytes(vec![1; 512])), Err(BlockError::Invalid));
        assert_eq!(s.write(0, Bytes(vec![1; MAX_TRANSFER as usize + 4096])), Err(BlockError::Invalid));
        assert_eq!(s.write(99, Bytes(vec![1; 8192])), Err(BlockError::OutOfRange));
        assert_eq!(s.flush(), Ok(()));
        assert_eq!(disks.requests, [(0, 3, 8192), (0, 0, 0)]);

        let info = disk(100, 512, true);
        let mut s = Session { disks: &mut disks, disk: 0, first: 0, info: &info };
        assert_eq!(s.write(0, Bytes(vec![1; 512])), Err(BlockError::ReadOnly));
        let info = disk(100, 0, false);
        let mut s = Session { disks: &mut disks, disk: 0, first: 0, info: &info };
        assert_eq!(s.write(0, Bytes(vec![1; 512])), Err(BlockError::Invalid));
        assert_eq!(s.read(0, 1), Err(BlockError::Invalid));
        assert_eq!(disks.requests.len(), 2);
    }

    #[test]
    fn a_driver_that_reads_too_little_fails_the_read() {
        let info = disk(100, 512, false);
        let mut disks = Recorded { short: true, ..Recorded::default() };
        let mut s = Session { disks: &mut disks, disk: 0, first: 0, info: &info };
        assert_eq!(s.read(0, 2), Err(BlockError::Io));
    }

    #[test]
    fn disks_are_named_by_what_they_say_fit_for_a_name() {
        assert_eq!(device_text(b"veda-home\0\0\0\0\0\0\0\0\0\0\0"), "veda-home");
        assert_eq!(device_text(b"  S4EVNF0M123456     "), "S4EVNF0M123456");
        // Nothing of a line of its own in the log, nor a name below
        // another's.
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
}
