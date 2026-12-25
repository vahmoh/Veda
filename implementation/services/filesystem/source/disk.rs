// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The home disk, as its driver serves it.
//!
//! It is the home partition of an installed Veda, which its boot
//! configuration names (`home=`, documentation/INSTALLING.md), or else the
//! disk with the serial number `proto::block::HOME_DISK`, which a development
//! machine gives Veda whole.
//!
//! What it reads and writes is in memory that the service shares with the
//! driver. While the service starts, it waits for each answer
//! ([`HomeDisk`]). From then on it never does ([`Tasks`]): the disk works on
//! several tasks of a volume at once, and says of each when it is done.
//!
//! Every request has a deadline, so that a driver that stops answering fails
//! what needs the disk, and not the service. The disk is given up then: what
//! it was asked may still be done, and would undo what is written later.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::Cell;

use abi::map_flags::{READ, WRITE};
use ipc::{Decode, IpcError};
use proto::block::{self, BlockError, block as protocol};
use proto::fs::FsError;
use runtime::object::Channel;
use runtime::println;
use runtime::vm::Mapping;

use filesystem::home::BLOCK;
use filesystem::slots::{Disk, MIN_SECTORS, SECTOR};
use filesystem::volume::{TASK, TASKS, Task, Volume};

/// How long to wait for the home disk's driver at boot: longer if Veda is
/// installed, as there is a home disk then, and nothing is kept without it.
const ATTACH_TIMEOUT_NS: u64 = 10_000_000_000;
const INSTALLED_TIMEOUT_NS: u64 = 30_000_000_000;
/// How long the disk may take over one request. Its driver takes a minute at
/// most, to start a drive again that does not answer, and says then that a
/// request failed. So a request without an answer after this never gets one.
const DISK_TIMEOUT_NS: u64 = 120_000_000_000;
/// Sectors of a block, and bytes of the largest task.
const SECTORS: u64 = (BLOCK / SECTOR) as u64;
const SLOT: usize = TASK * BLOCK;
/// The numbers of the tasks' requests: apart from those of the requests that
/// were waited for.
const FIRST_REQUEST: u32 = 1 << 31;

/// The home disk while the service starts.
pub struct HomeDisk {
    client: protocol::Client,
    pub sectors: u64,
    memory: Mapping,
    /// It did not answer once. It may use the memory still, so nothing more
    /// is asked of it.
    is_lost: Cell<bool>,
}

fn io(error: impl core::fmt::Display) -> FsError {
    println!("home disk: {}", error);
    FsError::Io
}

impl HomeDisk {
    /// Makes a request, and waits until it is done.
    fn ask(
        &self,
        request: impl FnOnce(&protocol::Client) -> Result<Result<(), BlockError>, IpcError>,
    ) -> Result<(), FsError> {
        if self.is_lost.get() {
            return Err(FsError::Io);
        }
        let answer = request(&self.client);
        self.is_lost.set(answer.is_err());
        answer.map_err(io)?.map_err(io)
    }
}

impl Disk for HomeDisk {
    fn read(&self, lba: u64, count: usize) -> Result<Vec<u8>, FsError> {
        self.ask(|client| client.read_into(lba, count as u32, 0))?;
        // SAFETY: the driver uses the memory only while it is asked for
        // something, which is over.
        let memory = unsafe { self.memory.as_slice() };
        memory.get(..count * SECTOR).map(Vec::from).ok_or(FsError::Invalid)
    }

    fn write(&self, lba: u64, data: Vec<u8>) -> Result<(), FsError> {
        // SAFETY: as in `read`. (Once it is lost, nobody reads it.)
        let memory = unsafe { self.memory.as_mut_slice() };
        memory.get_mut(..data.len()).ok_or(FsError::Invalid)?.copy_from_slice(&data);
        self.ask(|client| client.write_from(lba, (data.len() / SECTOR) as u32, 0))
    }

    fn flush(&self) -> Result<(), FsError> {
        self.ask(protocol::Client::flush)
    }
}

/// Connects to the home disk (the service `partition`, if an installation
/// named its home partition), waiting for its driver. `None` if there is no
/// usable home disk.
pub fn connect(partition: Option<&str>) -> Option<HomeDisk> {
    let name = partition.map_or_else(|| block::service_name(block::HOME_DISK), String::from);
    let patience = if partition.is_some() { INSTALLED_TIMEOUT_NS } else { ATTACH_TIMEOUT_NS };
    let start = runtime::time::now_ns();
    loop {
        let names = proto::with_registry(|registry| registry.list()).ok().and_then(Result::ok).unwrap_or_default();
        if names.contains(&name) {
            break;
        }
        if runtime::time::now_ns() - start > patience {
            return None;
        }
        runtime::time::sleep(runtime::time::Duration::from_millis(20));
    }
    let client = protocol::Client::new(proto::connect(&name).ok()?);
    client.set_timeout(DISK_TIMEOUT_NS);
    let info = client.info().ok()?;
    if info.read_only || info.sector_size != SECTOR as u32 || info.sectors < MIN_SECTORS {
        let read_only = if info.read_only { ", read-only" } else { "" };
        println!("home disk unusable ({} sectors of {} bytes{})", info.sectors, info.sector_size, read_only);
        return None;
    }
    let memory = client.buffer((TASKS * SLOT) as u32).ok()?.ok()?;
    let slots = memory.size().ok()? / SLOT;
    if slots == 0 {
        println!("home disk unusable (its driver shares no memory)");
        return None;
    }
    let memory = Mapping::new(memory, slots.min(TASKS) * SLOT, READ | WRITE).ok()?;
    Some(HomeDisk { client, sectors: info.sectors, memory, is_lost: Cell::new(false) })
}

/// A request under way.
struct Sent {
    /// The volume's number for the task.
    task: u64,
    /// Where its blocks are in the shared memory, if it has any.
    slot: Option<usize>,
    /// Bytes that it reads.
    bytes: usize,
    /// The disk is given up if it is not answered until then.
    until: u64,
}

/// The home disk at work for a volume.
pub struct Tasks {
    /// Which of the volumes.
    pub volume: usize,
    /// `None` once the driver is gone.
    channel: Option<Channel>,
    memory: Mapping,
    /// The parts of the memory that no request uses.
    free: Vec<usize>,
    sent: BTreeMap<u32, Sent>,
    next: u32,
}

impl Tasks {
    /// Goes on with a disk without waiting for it.
    pub fn new(disk: HomeDisk, volume: usize) -> Tasks {
        let HomeDisk { client, memory, is_lost, .. } = disk;
        let channel = (!is_lost.get()).then(|| client.into_channel());
        let free = (0..memory.len() / SLOT).rev().collect();
        Tasks { volume, channel, memory, free, sent: BTreeMap::new(), next: FIRST_REQUEST }
    }

    /// What to listen to.
    pub fn channel(&self) -> Option<&Channel> {
        self.channel.as_ref()
    }

    /// When the disk is given up, if it does not answer.
    pub fn deadline(&self) -> u64 {
        self.sent.values().map(|sent| sent.until).min().unwrap_or(u64::MAX)
    }

    /// The memory of a slot.
    fn slot(&mut self, slot: usize) -> &mut [u8] {
        // SAFETY: the driver uses the memory of a slot only while a request
        // for it is under way, when this is not called.
        let memory = unsafe { self.memory.as_mut_slice() };
        &mut memory[slot * SLOT..][..SLOT]
    }

    /// Gives the disk what the volume wants done, as much as it takes, or
    /// gives it up if it does not answer. Whether something ended at once.
    pub fn give(&mut self, volume: &mut Volume, now: u64) -> bool {
        let mut has_ended = self.deadline() <= now;
        if has_ended {
            self.lose(volume, abi::Error::TimedOut, now);
        }
        // (Without a driver every task ends, and needs no memory.)
        while self.channel.is_none() || !self.free.is_empty() {
            let Some((task, what)) = volume.next_task(now) else { break };
            if let Err(error) = self.send(volume, task, what, now) {
                volume.done(task, Err(error), now);
                has_ended = true;
            }
        }
        has_ended
    }

    fn send(&mut self, volume: &Volume, task: u64, what: Task, now: u64) -> Result<(), FsError> {
        if self.channel.is_none() {
            return Err(FsError::Io);
        }
        let id = self.next;
        self.next = self.next.checked_add(1).unwrap_or(FIRST_REQUEST);
        let slot = match &what {
            Task::Read(..) | Task::Write(..) => self.free.pop(),
            Task::Flush | Task::Discard(..) => None,
        };
        let at = slot.unwrap_or(0) * SLOT;
        let mut bytes = 0;
        let request = match what {
            Task::Read(first, count) => {
                bytes = count * BLOCK;
                protocol::request::read_into(id, first * SECTORS, count as u32 * SECTORS as u32, at as u32)
            }
            Task::Write(first, pages) => {
                let memory = &mut self.slot(slot.unwrap_or(0))[..pages.len() * BLOCK];
                for (to, page) in memory.chunks_mut(BLOCK).zip(&pages) {
                    to.copy_from_slice(&page[..]);
                }
                volume.hide(first, memory);
                protocol::request::write_from(id, first * SECTORS, pages.len() as u32 * SECTORS as u32, at as u32)
            }
            Task::Flush => protocol::request::flush(id),
            Task::Discard(first, count) => protocol::request::discard(id, first * SECTORS, count * SECTORS),
        };
        let sent = self.channel.as_ref().map(|channel| request.send(channel));
        if let Some(Err(error)) = sent {
            self.free.extend(slot);
            return Err(io(error));
        }
        self.sent.insert(id, Sent { task, slot, bytes, until: now.saturating_add(DISK_TIMEOUT_NS) });
        Ok(())
    }

    /// Takes in what the disk has done.
    pub fn hear(&mut self, volume: &mut Volume, now: u64) {
        while let Some(channel) = &self.channel {
            let mut answer = match channel.read() {
                Ok(answer) => answer,
                Err(abi::Error::ShouldWait) => return,
                Err(error) => return self.lose(volume, error, now),
            };
            let Ok((header, mut body)) = ipc::open(&mut answer) else { continue };
            let Some(Sent { task, slot, bytes, .. }) = self.sent.remove(&header.txid) else { continue };
            let done = if header.flags & ipc::FLAG_ERROR != 0 {
                Err(io("its driver refuses a request"))
            } else {
                Result::<(), BlockError>::decode(&mut body).map_err(io).and_then(|done| done.map_err(io))
            };
            let read = &self.slot(slot.unwrap_or(0))[..bytes];
            volume.done(task, done.map(|()| read), now);
            self.free.extend(slot);
        }
    }

    /// The driver is gone: nothing is written or read any more.
    fn lose(&mut self, volume: &mut Volume, error: abi::Error, now: u64) {
        println!("the home disk is gone: {}", error);
        self.channel = None;
        for sent in core::mem::take(&mut self.sent).into_values() {
            volume.done(sent.task, Err(FsError::Io), now);
        }
    }
}
