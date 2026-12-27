// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The requests of the connections to a driver's disks, from when they are
//! taken in to when they are answered.
//!
//! A request is checked, as it is taken in, against the disk or partition
//! its connection is to: what may not be is answered at once, and no disk
//! hears of it. The others have their turn in the order they came in. Each
//! is given to its disk as one command or several, none larger than the
//! disk takes, and is answered when the last of them has ended. The disk
//! ends them in any order, so the answers too come in any order, each with
//! the transaction id of its request.
//!
//! Nothing here sends, waits or asks the time. [`super::serve`] does, and
//! says here what came of it, so all of this is tested without a disk.

use alloc::collections::{BTreeMap, VecDeque};
use alloc::rc::Rc;
use alloc::vec::Vec;

use abi::PAGE_SIZE;
use ipc::{Bytes, Encode, Encoder, FLAG_RESPONSE, Header, IpcError, Message};
use runtime::object::Vmo;

use super::{
    BlockError, BlockInfo, Command, Disks, Limits, MAX_BUFFER, MAX_BUFFERED, MAX_TRANSFER, Memory, Transfer, block,
    sectors_within,
};

/// The most requests of one connection that are taken in and not answered
/// yet. What it sends beyond them stays in its channel, which the kernel
/// bounds: so neither what its requests take of the driver's memory nor how
/// long others wait behind them grows with how much it sends.
pub const MOST_REQUESTS: usize = 64;

/// What a connection is to: a disk, or a partition of one.
#[derive(Debug, Clone)]
pub struct Target {
    /// The disk (its index in what the driver serves), and the first of its
    /// sectors the connection reaches.
    pub disk: usize,
    pub first: u64,
    /// What `info` answers: how many sectors there are from there on.
    pub info: BlockInfo,
    pub limits: Limits,
}

/// A connection, all but its channel.
struct Connection<M> {
    target: Target,
    /// The memory it shares with the disk.
    buffer: Option<Rc<M>>,
    /// How many of its requests are taken in and not answered yet.
    taken: usize,
    /// The resets of the disks it knows of ([`Disks::resets`]): those before
    /// it was opened, and those a flush that failed has told it of.
    resets: u64,
}

/// A request's method, of those a disk has to do something for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Read,
    Write,
    Flush,
    ReadInto,
    WriteFrom,
    Discard,
}

/// What a request has its disk do.
struct Job<M> {
    kind: Kind,
    /// Its sectors on the disk, and the most of them that one command is
    /// for. A flush, which is for none, has one, for its one command.
    lba: u64,
    count: u64,
    most: u64,
    /// The memory it reads into or writes from, and from where in it on.
    /// `read` and `write` have none of their own: each gets one of the
    /// driver's areas ([`Requests::areas`]) when its turn comes.
    memory: Option<Rc<M>>,
    at: usize,
    /// What `write` writes, until it is in that area.
    data: Vec<u8>,
}

/// A request that is taken in and not answered yet.
struct Request<M> {
    /// The connection it came on, and the header of its message, which its
    /// answer repeats.
    connection: u64,
    header: Header,
    disk: usize,
    sector_size: usize,
    job: Job<M>,
    /// For how many of its sectors a command was begun, and how many of
    /// these commands have not ended.
    begun: u64,
    under_way: usize,
    /// The first error of its commands. No more are begun after one.
    result: Result<(), BlockError>,
}

impl<M: Memory> Request<M> {
    /// Its next command, which is counted as begun.
    fn next_command(&mut self) -> Command<M> {
        let job = &self.job;
        let (lba, count) = (job.lba + self.begun, job.most.min(job.count - self.begun));
        let at = job.at + self.begun as usize * self.sector_size;
        // One command is for no more sectors than `most`, a u32.
        let sectors = count as u32;
        let command = match &job.memory {
            Some(memory) => {
                let write = matches!(job.kind, Kind::Write | Kind::WriteFrom);
                Command::Transfer(Transfer { write, lba, count: sectors, memory: Rc::clone(memory), at })
            }
            None if job.kind == Kind::Discard => Command::Discard { lba, count: sectors },
            None => Command::Flush,
        };
        self.begun += count;
        self.under_way += 1;
        command
    }

    /// Its answer, now that nothing of it is under way.
    fn answer(self) -> Encoder {
        let mut answer = Encoder::with_header(self.header.ordinal, self.header.txid, FLAG_RESPONSE);
        if self.job.kind == Kind::Read {
            self.result.and_then(|()| self.bytes_read()).encode(&mut answer);
        } else {
            self.result.encode(&mut answer);
        }
        answer
    }

    fn bytes_read(&self) -> Result<Bytes, BlockError> {
        let memory = self.job.memory.as_ref().ok_or(BlockError::Io)?;
        let mut bytes = alloc::vec![0; self.job.count as usize * self.sector_size];
        memory.read(self.job.at, &mut bytes).map_err(|_| BlockError::Io)?;
        Ok(Bytes(bytes))
    }
}

/// The connections to a driver's disks, and their requests.
pub struct Requests<M> {
    /// By the keys [`Requests::open`] was given, none of which is used again.
    connections: BTreeMap<u64, Connection<M>>,
    /// By numbers of their own, none of which is used again: the disks know
    /// their commands by them.
    requests: BTreeMap<u64, Request<M>>,
    next: u64,
    /// Those that have commands to be begun, in the order of their turns.
    waiting: VecDeque<u64>,
    /// How many commands have been begun and have not ended.
    under_way: usize,
    /// Memory for `read` and `write`, whose bytes are in their messages:
    /// [`MAX_TRANSFER`] bytes each. One is free while nothing else has it.
    areas: Vec<Rc<M>>,
    /// Answers that have not been sent.
    answers: Vec<(u64, Encoder)>,
}

impl<M: Memory> Requests<M> {
    pub fn new(areas: Vec<M>) -> Requests<M> {
        Requests {
            connections: BTreeMap::new(),
            requests: BTreeMap::new(),
            next: 0,
            waiting: VecDeque::new(),
            under_way: 0,
            areas: areas.into_iter().map(Rc::new).collect(),
            answers: Vec::new(),
        }
    }

    /// A connection to `target` was made. `resets` is how often the disks
    /// have been reset.
    pub fn open(&mut self, key: u64, target: Target, resets: u64) {
        self.connections.insert(key, Connection { target, buffer: None, taken: 0, resets });
    }

    /// Connection `key` is closed: nothing more is begun for it. What is
    /// under way stays until it has ended, and with it the memory the disk
    /// reads or writes, however long that takes.
    pub fn close(&mut self, key: u64) {
        self.connections.remove(&key);
        self.requests.retain(|_, request| {
            if request.connection == key {
                request.result = Err(BlockError::Io);
            }
            request.connection != key || request.under_way > 0
        });
        let requests = &self.requests;
        self.waiting.retain(|id| requests.contains_key(id));
    }

    /// Whether connection `key` may have another request taken in.
    pub fn takes_more(&self, key: u64) -> bool {
        self.connections.get(&key).is_some_and(|c| c.taken < MOST_REQUESTS)
    }

    /// Whether a command is under way.
    pub fn is_under_way(&self) -> bool {
        self.under_way > 0
    }

    /// The answers since it was last asked, each with its connection's key.
    pub fn answers(&mut self) -> Vec<(u64, Encoder)> {
        core::mem::take(&mut self.answers)
    }

    /// Takes in `msg`, which came on connection `key`. Fails for one that is
    /// too short to be a request, and cannot be answered.
    pub fn take_in<D>(&mut self, key: u64, mut msg: Message, disks: &mut D) -> Result<(), IpcError>
    where
        D: Disks<Memory = M> + ?Sized,
    {
        let Some(connection) = self.connections.get_mut(&key) else { return Ok(()) };
        let mut intake = Intake { connection, disks, job: None };
        let answer = block::dispatch_from(&mut intake, &mut msg)?;
        let Some(job) = intake.job else {
            self.answers.push((key, answer));
            return Ok(());
        };
        connection.taken += 1;
        let request = Request {
            connection: key,
            header: Header::parse(&msg.bytes)?,
            disk: connection.target.disk,
            sector_size: connection.target.info.sector_size as usize,
            job,
            begun: 0,
            under_way: 0,
            result: Ok(()),
        };
        self.requests.insert(self.next, request);
        self.waiting.push_back(self.next);
        self.next += 1;
        Ok(())
    }

    /// Begins the commands whose turn it is, as many as the disks have room
    /// for.
    pub fn begin<D: Disks<Memory = M> + ?Sized>(&mut self, disks: &mut D) {
        while disks.has_room()
            && let Some(&id) = self.waiting.front()
        {
            // Nothing more is begun for one that failed.
            let Some(request) = self.requests.get_mut(&id).filter(|r| r.result.is_ok()) else {
                self.waiting.pop_front();
                continue;
            };
            let job = &mut request.job;
            let ready = match job.kind {
                // What the disks had in their caches may be gone since they
                // were reset, and with it writes that were answered. A flush
                // cannot say of those that they will last: it fails, and its
                // client writes them again.
                Kind::Flush => {
                    let told = self.connections.get(&request.connection).map(|c| c.resets);
                    if told == Some(disks.resets()) { Ok(()) } else { Err(BlockError::Io) }
                }
                Kind::Read | Kind::Write if job.memory.is_none() => {
                    match self.areas.iter_mut().find(|area| Rc::strong_count(area) == 1) {
                        Some(area) => {
                            let data = core::mem::take(&mut job.data);
                            let filled = Rc::get_mut(area).is_some_and(|memory| memory.write(0, &data).is_ok());
                            job.memory = Some(Rc::clone(area));
                            if filled { Ok(()) } else { Err(BlockError::Io) }
                        }
                        // One is free when a request that has it is answered.
                        None if self.under_way > 0 => return,
                        // None ever will be: a disk that was given up has
                        // them all.
                        None => Err(BlockError::Io),
                    }
                }
                _ => Ok(()),
            };
            if ready.is_err() {
                request.result = ready;
                self.waiting.pop_front();
                self.finish(id, disks.resets());
                continue;
            }
            let command = request.next_command();
            // A discard may be for any number of sectors. One command of it
            // is under way at a time, and between them others have their
            // turn.
            if request.begun == request.job.count || request.job.kind == Kind::Discard {
                self.waiting.pop_front();
            }
            self.under_way += 1;
            disks.begin(id, request.disk, command);
        }
    }

    /// A command of request `id` has ended with `result`. `resets` is how
    /// often the disks have been reset.
    pub fn ended(&mut self, id: u64, result: Result<(), BlockError>, resets: u64) {
        let Some(request) = self.requests.get_mut(&id).filter(|r| r.under_way > 0) else { return };
        self.under_way -= 1;
        request.under_way -= 1;
        request.result = request.result.and(result);
        if request.under_way > 0 {
            return;
        }
        if request.result.is_ok() && request.begun < request.job.count {
            if request.job.kind == Kind::Discard {
                self.waiting.push_back(id);
            }
            return;
        }
        self.finish(id, resets);
    }

    /// Request `id` is done with: its answer, unless its connection closed.
    fn finish(&mut self, id: u64, resets: u64) {
        let Some(request) = self.requests.remove(&id) else { return };
        let Some(connection) = self.connections.get_mut(&request.connection) else { return };
        connection.taken -= 1;
        if request.job.kind == Kind::Flush && request.result.is_err() {
            connection.resets = resets;
        }
        self.answers.push((request.connection, request.answer()));
    }
}

/// Takes a request in: answers it, or finds what its disk has to do for it
/// first (then what its method returns is no answer, and is not sent).
struct Intake<'a, D: Disks + ?Sized> {
    connection: &'a mut Connection<D::Memory>,
    disks: &'a mut D,
    job: Option<Job<D::Memory>>,
}

impl<D: Disks + ?Sized> Intake<'_, D> {
    /// `count` sectors from sector `lba` on are to be read or written, at
    /// most `most` bytes, in `memory` from its byte `at` on.
    fn transfer(
        &mut self,
        kind: Kind,
        lba: u64,
        count: u64,
        most: u32,
        memory: Option<Rc<D::Memory>>,
        at: usize,
    ) -> Result<(), BlockError> {
        let Target { first, info, limits, .. } = &self.connection.target;
        let bytes = sectors_within(info, lba, count, most)?;
        if memory.as_ref().is_some_and(|m| at.checked_add(bytes).is_none_or(|end| end > m.size())) {
            return Err(BlockError::Invalid);
        }
        let most = u64::from(limits.transfer / info.sector_size).max(1);
        self.job = Some(Job { kind, lba: first + lba, count, most, memory, at, data: Vec::new() });
        Ok(())
    }

    /// The same with the memory the connection shares.
    fn transfer_shared(&mut self, kind: Kind, lba: u64, count: u32, at: u32) -> Result<(), BlockError> {
        let at = at as usize;
        let Some(buffer) = self.connection.buffer.clone().filter(|_| at.is_multiple_of(PAGE_SIZE)) else {
            return Err(BlockError::Invalid);
        };
        self.transfer(kind, lba, count.into(), MAX_BUFFERED, Some(buffer), at)
    }

    fn check_writable(&self) -> Result<(), BlockError> {
        if self.connection.target.info.read_only { Err(BlockError::ReadOnly) } else { Ok(()) }
    }
}

impl<D: Disks + ?Sized> block::Server for Intake<'_, D> {
    fn info(&mut self) -> BlockInfo {
        self.connection.target.info.clone()
    }

    fn read(&mut self, lba: u64, count: u32) -> Result<Bytes, BlockError> {
        self.transfer(Kind::Read, lba, count.into(), MAX_TRANSFER, None, 0)?;
        Ok(Bytes(Vec::new()))
    }

    fn write(&mut self, lba: u64, data: Bytes) -> Result<(), BlockError> {
        self.check_writable()?;
        let sector = self.connection.target.info.sector_size as usize;
        if sector == 0 || !data.0.len().is_multiple_of(sector) {
            return Err(BlockError::Invalid);
        }
        self.transfer(Kind::Write, lba, (data.0.len() / sector) as u64, MAX_TRANSFER, None, 0)?;
        if let Some(job) = &mut self.job {
            job.data = data.0;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), BlockError> {
        self.job = Some(Job { kind: Kind::Flush, lba: 0, count: 1, most: 1, memory: None, at: 0, data: Vec::new() });
        Ok(())
    }

    fn buffer(&mut self, bytes: u32) -> Result<Vmo, BlockError> {
        let mut bytes = bytes as usize;
        if bytes == 0 || bytes > MAX_BUFFER as usize || !bytes.is_multiple_of(PAGE_SIZE) || self.connection.taken > 0 {
            return Err(BlockError::Invalid);
        }
        // The one it had goes first: there may be no room for both.
        self.connection.buffer = None;
        let memory = loop {
            match self.disks.memory(bytes) {
                Some(memory) => break memory,
                None if bytes == PAGE_SIZE => return Err(BlockError::Io),
                None => bytes = (bytes / 2).next_multiple_of(PAGE_SIZE),
            }
        };
        let theirs = memory.share().map_err(|_| BlockError::Io)?;
        self.connection.buffer = Some(Rc::new(memory));
        Ok(theirs)
    }

    fn read_into(&mut self, lba: u64, count: u32, at: u32) -> Result<(), BlockError> {
        self.transfer_shared(Kind::ReadInto, lba, count, at)
    }

    fn write_from(&mut self, lba: u64, count: u32, at: u32) -> Result<(), BlockError> {
        self.check_writable()?;
        self.transfer_shared(Kind::WriteFrom, lba, count, at)
    }

    fn discard(&mut self, lba: u64, count: u64) -> Result<(), BlockError> {
        self.check_writable()?;
        let Target { first, info, limits, .. } = &self.connection.target;
        if lba.checked_add(count).is_none_or(|end| end > info.sectors) {
            return Err(BlockError::OutOfRange);
        }
        if count > 0 && limits.discard > 0 {
            let (lba, most) = (first + lba, limits.discard.into());
            self.job = Some(Job { kind: Kind::Discard, lba, count, most, memory: None, at: 0, data: Vec::new() });
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../../../../verification/unit/libraries/proto/block/requests/tests.rs"]
mod tests;
