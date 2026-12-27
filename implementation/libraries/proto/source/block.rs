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
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;

use abi::{Error, signals};
use disks::kinds::Kind;
use disks::{DiskError, Guid, Sectors};
use ipc::{Bytes, Encoder, WaitSet, enumeration, message, protocol};
use runtime::object::{Channel, Vmo};
use runtime::println;

use crate::init::ClientIdentity;
use crate::pci::DmaBuffer;

mod requests;

pub use requests::MOST_REQUESTS;
use requests::{Requests, Target};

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

/// Largest transfer of one `read_into` or `write_from`, in bytes, and the
/// largest buffer a connection has for them.
pub const MAX_BUFFERED: u32 = 128 * 1024;
pub const MAX_BUFFER: u32 = 4 * 1024 * 1024;

/// The service name of the disk with serial number `serial`.
pub fn service_name(serial: &str) -> String {
    format!("block/{serial}")
}

protocol! {
    /// A disk.
    ///
    /// A connection may send requests before those it sent are answered:
    /// the disk works on several at once, and they are answered in the
    /// order they are done in, each with its own transaction id. Of
    /// requests under way at once to the same sectors, no order is said. A
    /// `flush` makes durable the writes that were answered before it was
    /// sent. If it fails, they are written again before the next one.
    ///
    /// Of a connection, [`MOST_REQUESTS`] are taken in at a time. More wait
    /// in its channel, which holds only so many: one that sends without
    /// reading its answers is closed when they no longer fit.
    pub mod block = "block" {
        1 => fn info() -> BlockInfo;
        /// Reads `count` sectors starting at sector `lba` (at most
        /// `MAX_TRANSFER` bytes).
        2 => fn read(lba: u64, count: u32) -> Result<Bytes, BlockError>;
        /// Writes whole sectors starting at sector `lba`.
        3 => fn write(lba: u64, data: Bytes) -> Result<(), BlockError>;
        /// Makes previous writes durable.
        4 => fn flush() -> Result<(), BlockError>;
        /// Memory the connection shares with the driver, for `read_into`
        /// and `write_from`, which need not send what they read and write:
        /// `bytes` of it, whole pages, at most [`MAX_BUFFER`], or less if
        /// the driver has no more to give (its size says). A connection has
        /// one: asked for again, another takes its place, once nothing is
        /// under way (`Invalid`).
        5 => fn buffer(bytes: u32) -> Result<Vmo, BlockError>;
        /// Reads `count` sectors starting at sector `lba` (at most
        /// [`MAX_BUFFERED`] bytes) into the shared memory from its byte
        /// `at` on (a multiple of 4096).
        6 => fn read_into(lba: u64, count: u32, at: u32) -> Result<(), BlockError>;
        /// Writes `count` sectors starting at sector `lba` with what is in
        /// the shared memory from its byte `at` on, as `read_into` has
        /// them. The memory stays as it is until this is answered.
        7 => fn write_from(lba: u64, count: u32, at: u32) -> Result<(), BlockError>;
        /// Nothing is kept any more in the `count` sectors from sector
        /// `lba` on, however many: the disk may put them to other use, as
        /// flash memory that is told so lasts longer and writes faster.
        /// What they read as is not said until they are written again. A
        /// disk that has no use for it does nothing.
        8 => fn discard(lba: u64, count: u64) -> Result<(), BlockError>;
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
    pub limits: Limits,
    /// Where it is and what it is, for the log (`00:04.0: 64 MiB`).
    pub description: String,
}

/// How much one command of a disk may be for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The most bytes it reads or writes: whole pages, one at least.
    pub transfer: u32,
    /// The most sectors it discards; 0 if the disk has no use for that.
    pub discard: u32,
}

/// Memory that disks read and write themselves.
pub trait Memory {
    /// Its size in bytes.
    fn size(&self) -> usize;
    /// Copies the bytes at `at` into `out`.
    fn read(&self, at: usize, out: &mut [u8]) -> Result<(), Error>;
    /// Copies `data` to `at`.
    fn write(&mut self, at: usize, data: &[u8]) -> Result<(), Error>;
    /// A handle to it for a client, which may map it to read and write it.
    fn share(&self) -> Result<Vmo, Error>;
}

impl Memory for DmaBuffer {
    fn size(&self) -> usize {
        self.len()
    }

    fn read(&self, at: usize, out: &mut [u8]) -> Result<(), Error> {
        DmaBuffer::read(self, at, out)
    }

    fn write(&mut self, at: usize, data: &[u8]) -> Result<(), Error> {
        DmaBuffer::write(self, at, data)
    }

    fn share(&self) -> Result<Vmo, Error> {
        DmaBuffer::share(self)
    }
}

/// What a disk is told to do. [`serve`] has checked it: all of its sectors
/// are on the disk, and no more of them than its [`Limits`] say, and
/// nothing is written to a read-only one.
#[derive(Debug)]
pub enum Command<M> {
    Transfer(Transfer<M>),
    /// Makes durable what was written by commands that had ended when this
    /// one was begun.
    Flush,
    /// Nothing is kept any more in `count` sectors from sector `lba` on.
    Discard {
        lba: u64,
        count: u32,
    },
}

/// Sectors a disk reads into memory, or writes from it.
#[derive(Debug)]
pub struct Transfer<M> {
    /// Whether they are written; else they are read.
    pub write: bool,
    pub lba: u64,
    pub count: u32,
    /// The memory, and from where in it on: a whole number of pages.
    pub memory: Rc<M>,
    pub at: usize,
}

/// What a driver does for the disks it serves. It works on several commands
/// at once, and says of each how it ended.
pub trait Disks {
    type Memory: Memory;

    /// `bytes` of memory for its disks, whole pages, all zero. `None` if
    /// there is not as much.
    fn memory(&mut self, bytes: usize) -> Option<Self::Memory>;

    /// Whether another command may be begun now.
    fn has_room(&self) -> bool;

    /// Begins `command` on disk `disk` (its index in what [`serve`] was
    /// given). How it ended is told by `id`, which others may have too, once
    /// for each: also of one that cannot be begun, which failed. It keeps
    /// the command's memory until then.
    fn begin(&mut self, id: u64, disk: usize, command: Command<Self::Memory>);

    /// Waits until a command may have ended or something in `others` is
    /// ready, but not past `until`: what is ready, as [`WaitSet::wait`] says
    /// it. The key `u64::MAX` is the driver's own there.
    fn wait(&mut self, others: &mut WaitSet, until: u64) -> Vec<(u64, u32)>;

    /// The commands that ended since this was last asked, and how.
    fn ended(&mut self) -> Vec<(u64, Result<(), BlockError>)>;

    /// How often its disks were reset since it started. What they had
    /// written to their caches alone may be gone since.
    fn resets(&self) -> u64;
}

/// How many bytes `count` sectors from sector `lba` of the disk `info`
/// describes are, if one request may have them: at least one sector and at
/// most `most` bytes (else `Invalid`), all of them on the disk (else
/// `OutOfRange`).
fn sectors_within(info: &BlockInfo, lba: u64, count: u64, most: u32) -> Result<usize, BlockError> {
    let bytes = count
        .checked_mul(info.sector_size.into())
        .filter(|&bytes| bytes > 0 && bytes <= most.into())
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

/// A disk a driver serves, as the partition table's reader reads it: before
/// anything else is asked of the disks.
struct Reader<'a, D: Disks + ?Sized> {
    disks: &'a mut D,
    disk: usize,
    served: &'a Served,
    /// What it is read into.
    memory: Rc<D::Memory>,
}

impl<D: Disks + ?Sized> Reader<'_, D> {
    /// Reads `count` sectors from sector `lba` on into the memory.
    fn fetch(&mut self, lba: u64, count: u32) -> Result<(), BlockError> {
        let transfer = Transfer { write: false, lba, count, memory: Rc::clone(&self.memory), at: 0 };
        self.disks.begin(0, self.disk, Command::Transfer(transfer));
        loop {
            if let Some((_, result)) = self.disks.ended().pop() {
                return result;
            }
            self.disks.wait(&mut WaitSet::new(), abi::DEADLINE_INFINITE);
        }
    }
}

impl<D: Disks + ?Sized> Sectors for Reader<'_, D> {
    fn sector_size(&self) -> u32 {
        self.served.info.sector_size
    }

    fn sectors(&self) -> u64 {
        self.served.info.sectors
    }

    fn read(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), DiskError> {
        let size = self.sector_size() as usize;
        let most = (self.served.limits.transfer.min(MAX_TRANSFER) as usize / size).max(1);
        for (i, chunk) in buf.chunks_mut(most * size).enumerate() {
            let (lba, count) = (lba + (i * most) as u64, chunk.len() / size);
            sectors_within(&self.served.info, lba, count as u64, MAX_TRANSFER).map_err(|_| DiskError::OutOfRange)?;
            self.fetch(lba, count as u32).map_err(|_| DiskError::Io)?;
            self.memory.read(0, chunk).map_err(|_| DiskError::Io)?;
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

/// The partitions an installed Veda keeps on disk `disk`, which `served`
/// describes, as its partition table names them: its homes and its models.
/// None of a disk without a table, nor of one whose table is not whole
/// (`disks::gpt::Table::open`): partitions that overlap or leave the disk
/// are nobody's to write.
pub fn veda_partitions<D: Disks + ?Sized>(disks: &mut D, disk: usize, served: &Served) -> Vec<Partition> {
    let Some(memory) = disks.memory(MAX_TRANSFER as usize).map(Rc::new) else { return Vec::new() };
    let Ok(table) = disks::gpt::Table::open(&mut Reader { disks, disk, served, memory }) else { return Vec::new() };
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
            let info = BlockInfo { sectors: p.span.sectors(), serial: id.clone(), ..served.info.clone() };
            Some(Partition { id, what, first: p.span.first, info })
        })
        .collect()
}

/// What a connection can be made to: a disk whole, or one of Veda's
/// partitions on it.
struct Offer {
    /// It is served as `block/<id>`.
    id: String,
    /// Which of Veda's partitions it is; `None`: the disk whole.
    partition: Option<What<'static>>,
    target: Target,
}

impl Offer {
    fn what(&self) -> What<'_> {
        self.partition.unwrap_or(What::Disk(&self.id))
    }
}

/// The keys of connections, which follow the listeners' (the offers'
/// indices).
const CONNECTIONS: u64 = 1 << 32;

/// The most connections there are at once: each may have memory of the
/// driver's. More than its few clients make.
const MOST_CONNECTIONS: usize = 64;

/// How long an answer the kernel had no memory for waits before it is sent
/// again.
const PAUSE_NS: u64 = 1_000_000;

/// How many `read`s and `write`s are under way at once, each with
/// [`MAX_TRANSFER`] bytes of the driver's memory. Their clients send one at
/// a time.
const AREAS: usize = 8;

/// Serves the disks `served` describes, which `disks` reads and writes:
/// registers each as `block/<id>`, and each partition an installed Veda
/// keeps on one as a service of its own ([`veda_partitions`]); takes
/// connections from the one user of each (anyone else's are closed, and
/// logged), and has the disks do what each asks, checked, on the disk or
/// the partition it was made to. Requests are taken in while others are
/// under way, and each is answered when it is done, or when there is memory
/// for the answer again: a client goes by its answers, and what the file
/// system does with a disk that stops giving them is to give it up, until
/// the system starts again. Returns once it has neither a service registered
/// nor a connection: at once if none could be registered.
pub fn serve<D: Disks + ?Sized>(disks: &mut D, served: &[Served]) {
    let areas: Vec<D::Memory> = (0..AREAS).map_while(|_| disks.memory(MAX_TRANSFER as usize)).collect();
    if areas.is_empty() {
        println!("no memory for what the disks read and write");
        return;
    }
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
        let whole = Target { disk, first: 0, info: s.info.clone(), limits: s.limits };
        offer(
            Offer { id: s.id.clone(), partition: None, target: whole },
            &format!("disk {} at {}", s.id, s.description),
        );
        for p in veda_partitions(disks, disk, s) {
            let description = format!(
                "partition {} of disk {}: Veda's {}, {} MiB",
                p.id,
                s.id,
                if p.what == What::Home { "home" } else { "models" },
                p.info.mib()
            );
            let target = Target { disk, first: p.first, info: p.info, limits: s.limits };
            offer(Offer { id: p.id, partition: Some(p.what), target }, &description);
        }
    }
    let mut requests = Requests::new(areas);
    let mut channels: BTreeMap<u64, Channel> = BTreeMap::new();
    let mut next = CONNECTIONS;
    // Answers the kernel had no memory for.
    let mut unsent: Vec<(u64, Encoder)> = Vec::new();
    // What is under way is waited for even when nobody is left: the disks
    // may still write to memory of this process's.
    while !listeners.is_empty() || !channels.is_empty() || requests.is_under_way() {
        requests.begin(disks);
        for (key, mut answer) in core::mem::take(&mut unsent).into_iter().chain(requests.answers()) {
            let Some(channel) = channels.get(&key) else { continue };
            // What a write that fails takes with it.
            let handles = core::mem::take(&mut answer.handles);
            let whole = handles.is_empty();
            match channel.write(&answer.bytes, handles) {
                Ok(()) => {}
                Err(Error::NoMemory) if whole => unsent.push((key, answer)),
                Err(e) => {
                    // Its client went, or reads no answers. One that misses
                    // some without knowing could not go by the others.
                    if e != Error::PeerClosed {
                        println!("a client is not answered, and its connection closed: {}", e);
                    }
                    channels.remove(&key);
                    requests.close(key);
                }
            }
        }
        let mut ws = WaitSet::new();
        for (&key, listener) in &listeners {
            ws.add(listener.raw(), signals::READABLE | signals::PEER_CLOSED, key);
        }
        for (&key, channel) in &channels {
            let readable = if requests.takes_more(key) { signals::READABLE } else { 0 };
            ws.add(channel.raw(), readable | signals::PEER_CLOSED, key);
        }
        let until =
            if unsent.is_empty() { abi::DEADLINE_INFINITE } else { runtime::time::now_ns().saturating_add(PAUSE_NS) };
        let ready = disks.wait(&mut ws, until);
        for (id, result) in disks.ended() {
            requests.ended(id, result, disks.resets());
        }
        for (key, observed) in ready {
            if let Some(listener) = listeners.get(&key) {
                let offered = &offers[key as usize];
                for (channel, who) in crate::accept_waiting(listener) {
                    if !may_use(&who, offered.what()) {
                        println!("{} (process {}) may not use {}", who.name, who.koid, service_name(&offered.id));
                    } else if channels.len() == MOST_CONNECTIONS {
                        println!("{} (process {}) is not connected: too many are", who.name, who.koid);
                    } else {
                        channels.insert(next, channel);
                        requests.open(next, offered.target.clone(), disks.resets());
                        next += 1;
                    }
                }
                // The registry is gone: no more connections come.
                if observed & signals::PEER_CLOSED != 0 {
                    listeners.remove(&key);
                }
                continue;
            }
            let Some(channel) = channels.get(&key) else { continue };
            if observed & signals::PEER_CLOSED != 0 {
                channels.remove(&key);
                requests.close(key);
                continue;
            }
            // Others have their turn after so many, though what is answered
            // at once does not count as taken in.
            for _ in 0..MOST_REQUESTS {
                if !requests.takes_more(key) {
                    break;
                }
                let Ok(msg) = channel.read() else { break };
                if let Err(e) = requests.take_in(key, msg, disks) {
                    println!("bad request: {}", e);
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/libraries/proto/block/tests.rs"]
mod tests;
