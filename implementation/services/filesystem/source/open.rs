// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Open files that have connections of their own (`file`).

use alloc::rc::Rc;
use alloc::vec::Vec;
use core::cell::RefCell;

use ipc::Bytes;
use proto::fs::{
    Attributes, FsError, LOCK_END, LockHolder, LockOutcome, LockRange, Stat, file, lock_kind, open_flags, seek,
};
use runtime::object::{Channel, Vmo};

use filesystem::home::{Attempt, Stop};
use filesystem::locks::{self, Outcome, Owner};

use crate::{Connection, Fs, Run, Target};

/// An open file description, which every connection duplicated from the
/// first shares.
pub struct Description {
    /// Its number, which its locks know it by (`Owner::Open`).
    id: u64,
    target: Target,
    flags: u32,
    offset: u64,
    /// The program that opened it, which its connections count against: the
    /// first as its own, the others as duplicates.
    owner: u64,
    /// What is known of the file may be changed through it: not if a
    /// confined connection opened it in a place that it only reads.
    may_touch: bool,
    /// The request that uses the offset, and those that wait to. Two at once
    /// would begin at the same place.
    user: Option<u64>,
    waiting: Vec<u64>,
}

impl Description {
    pub fn new(id: u64, target: Target, flags: u32, owner: u64, may_touch: bool) -> Description {
        Description { id, target, flags, offset: 0, owner, may_touch, user: None, waiting: Vec::new() }
    }
}

/// A connection to an open file.
pub struct Opened {
    description: Rc<RefCell<Description>>,
    /// It was duplicated from another (`file::duplicate`), and counts as such
    /// against the program that opened the file.
    is_duplicate: bool,
}

impl Opened {
    pub fn new(description: Description) -> Opened {
        Opened { description: Rc::new(RefCell::new(description)), is_duplicate: false }
    }

    /// A request is done, or given up: others may use the offset, if it did.
    pub fn end_of_request(&self, id: u64, woken: &mut Vec<u64>) {
        let mut description = self.description.borrow_mut();
        if description.user == Some(id) {
            description.user = None;
            woken.append(&mut description.waiting);
        }
    }

    /// The connection closed. The last one closes the file, and its locks go.
    pub fn close(self, fs: &mut Fs) {
        let description = self.description.borrow();
        if self.is_duplicate {
            fs.connections.release_duplicate(description.owner);
        } else {
            fs.connections.release(description.owner);
        }
        if Rc::strong_count(&self.description) == 1 {
            fs.locks.release(Owner::Open(description.id));
            fs.release(description.target);
        }
    }
}

/// One request of a connection.
pub struct Session<'a> {
    pub fs: &'a mut Fs,
    pub run: &'a mut Run,
    /// The connection's number.
    pub id: u64,
    pub file: &'a mut Opened,
    pub new_files: &'a mut Vec<Connection<Opened>>,
}

/// The kind of lock `kind` (`lock_kind`) is: none for `NONE`.
fn lock_kind(kind: u32) -> Result<Option<locks::Kind>, FsError> {
    match kind {
        lock_kind::NONE => Ok(None),
        lock_kind::SHARED => Ok(Some(locks::Kind::Shared)),
        lock_kind::EXCLUSIVE => Ok(Some(locks::Kind::Exclusive)),
        _ => Err(FsError::Invalid),
    }
}

/// `lock_kind`'s number for `kind`.
fn lock_kind_number(kind: locks::Kind) -> u32 {
    match kind {
        locks::Kind::Shared => lock_kind::SHARED,
        locks::Kind::Exclusive => lock_kind::EXCLUSIVE,
    }
}

impl Session<'_> {
    /// Attempts a request: what it answers, or that it has to wait.
    fn answer<T>(&mut self, work: impl FnOnce(&mut Self) -> Attempt<T>) -> Result<T, FsError> {
        let done = work(self);
        self.run.answer(done)
    }

    fn target(&self) -> Target {
        self.file.description.borrow().target
    }

    /// Refuses what the file was not opened for (`open_flags`).
    fn check(&self, flag: u32) -> Result<(), FsError> {
        if self.file.description.borrow().flags & flag != 0 { Ok(()) } else { Err(FsError::BadFd) }
    }

    /// The offset, which is this request's until it is done.
    fn take_offset(&mut self) -> Attempt<u64> {
        let mut description = self.file.description.borrow_mut();
        if description.user.is_some_and(|user| user != self.id) {
            let id = self.id;
            if !description.waiting.contains(&id) {
                description.waiting.push(id);
            }
            return Err(Stop::Wait);
        }
        description.user = Some(self.id);
        Ok(description.offset)
    }

    /// Moves the offset: not a device's, which has none.
    fn set_offset(&mut self, offset: u64) {
        let mut description = self.file.description.borrow_mut();
        if !matches!(description.target, Target::Dev(_)) {
            description.offset = offset;
        }
    }

    /// Writes at `offset`, or at the end in append mode: where that was.
    fn write_from(&mut self, offset: u64, bytes: &[u8]) -> Attempt<u64> {
        let appends = self.check(open_flags::APPEND).is_ok();
        self.fs.write(self.target(), offset, appends, bytes)
    }

    /// The owner that a request for a lock names: this open file (no
    /// secret), or the process that has the secret (`Denied` for no one's).
    fn lock_owner(&self, secret: &[u8]) -> Result<Owner, FsError> {
        if secret.is_empty() {
            return Ok(Owner::Open(self.file.description.borrow().id));
        }
        self.fs.owners.find(secret).map(Owner::Process).ok_or(FsError::Denied)
    }
}

impl file::Server for Session<'_> {
    fn read(&mut self, len: u32) -> Result<Bytes, FsError> {
        self.check(open_flags::READ)?;
        self.answer(|me| {
            let offset = me.take_offset()?;
            let bytes = me.fs.read(me.target(), offset, len)?;
            me.set_offset(offset + bytes.len() as u64);
            Ok(Bytes(bytes))
        })
    }

    fn write(&mut self, data: Bytes) -> Result<u32, FsError> {
        self.check(open_flags::WRITE)?;
        self.answer(|me| {
            let offset = me.take_offset()?;
            let at = me.write_from(offset, &data.0)?;
            me.set_offset(at + data.0.len() as u64);
            Ok(data.0.len() as u32)
        })
    }

    fn read_at(&mut self, offset: u64, len: u32) -> Result<Bytes, FsError> {
        self.check(open_flags::READ)?;
        self.answer(|me| me.fs.read(me.target(), offset, len).map(Bytes))
    }

    fn write_at(&mut self, offset: u64, data: Bytes) -> Result<u32, FsError> {
        self.check(open_flags::WRITE)?;
        self.answer(|me| me.write_from(offset, &data.0).map(|_| data.0.len() as u32))
    }

    fn seek(&mut self, offset: i64, whence: u32) -> Result<u64, FsError> {
        self.answer(|me| {
            if matches!(me.target(), Target::Dev(_)) {
                return Ok(0);
            }
            let base = match whence {
                seek::SET => 0,
                seek::CURRENT => me.take_offset()?,
                seek::END => me.fs.stat(me.target())?.size,
                _ => return Err(FsError::Invalid.into()),
            };
            let new = base.checked_add_signed(offset).filter(|new| *new <= i64::MAX as u64).ok_or(FsError::Invalid)?;
            me.take_offset()?;
            me.set_offset(new);
            Ok(new)
        })
    }

    fn stat(&mut self) -> Result<Stat, FsError> {
        self.answer(|me| me.fs.stat(me.target()))
    }

    fn truncate(&mut self, len: u64) -> Result<(), FsError> {
        self.check(open_flags::WRITE)?;
        self.answer(|me| me.fs.resize(me.target(), len))
    }

    fn grow(&mut self, len: u64) -> Result<(), FsError> {
        self.check(open_flags::WRITE)?;
        self.answer(|me| {
            let is_shorter = me.fs.stat(me.target())?.size < len;
            if is_shorter { me.fs.resize(me.target(), len) } else { Ok(()) }
        })
    }

    fn duplicate(&mut self) -> Result<Channel, FsError> {
        // Counted against the program that opened the file, whoever asks: a
        // file's connection says nothing of who holds it.
        let owner = self.file.description.borrow().owner;
        self.fs.connections.admit_duplicate(owner)?;
        let Ok((ours, theirs)) = Channel::create() else {
            self.fs.connections.release_duplicate(owner);
            return Err(FsError::NoSpace);
        };
        let file = Opened { description: self.file.description.clone(), is_duplicate: true };
        self.new_files.push(Connection::new(ours, file));
        Ok(theirs)
    }

    fn flags(&mut self) -> u32 {
        self.file.description.borrow().flags
    }

    fn set_append(&mut self, append: bool) -> Result<(), FsError> {
        let mut description = self.file.description.borrow_mut();
        if append {
            description.flags |= open_flags::APPEND;
        } else {
            description.flags &= !open_flags::APPEND;
        }
        Ok(())
    }

    fn set_modified(&mut self, modified: u64) -> Result<(), FsError> {
        let may_touch = self.file.description.borrow().may_touch;
        self.answer(|me| match me.target() {
            Target::Memory(id) => Ok(me.fs.shm.set_modified(id, modified)?),
            Target::Dev(_) => Ok(()),
            _ if !may_touch => Err(FsError::Denied.into()),
            Target::System(_) => Err(FsError::ReadOnly.into()),
            Target::File(node) => me.fs.files.set_modified(node, modified),
        })
    }

    fn set_attributes(&mut self, changes: Attributes) -> Result<(), FsError> {
        let may_touch = self.file.description.borrow().may_touch;
        self.answer(|me| match me.target() {
            // They have none that could change.
            Target::Memory(_) | Target::Dev(_) => Ok(()),
            _ if !may_touch => Err(FsError::Denied.into()),
            Target::System(_) => Err(FsError::ReadOnly.into()),
            Target::File(node) => me.fs.files.set_attributes(node, changes),
        })
    }

    fn pages(&mut self, offset: u64, len: u64) -> Result<Vmo, FsError> {
        self.check(open_flags::READ)?;
        self.answer(|me| {
            let end = offset.checked_add(len).ok_or(FsError::Invalid)?;
            if len == 0 || !offset.is_multiple_of(abi::PAGE_SIZE as u64) {
                return Err(FsError::Invalid.into());
            }
            let memory = match me.target() {
                // (A slice past the end of the file's last page fails.)
                Target::System(id) => me.fs.image.pages_of(me.fs.image.files.contents(id)?).ok_or(FsError::Invalid)?,
                Target::File(node) => me.fs.map(node, end)?,
                Target::Dev(_) | Target::Memory(_) => return Err(FsError::Invalid.into()),
            };
            Ok(memory.slice(offset as usize, len as usize).map_err(|_| FsError::Invalid)?)
        })
    }

    fn memory(&mut self, len: u64) -> Result<Vmo, FsError> {
        self.check(open_flags::READ)?;
        let Target::Memory(id) = self.target() else { return Err(FsError::Invalid) };
        let may_write = self.check(open_flags::WRITE).is_ok();
        self.fs.shm.memory(id, len)?.handle(may_write)
    }

    fn lock(&mut self, owner: Bytes, whole: bool, lock: LockRange, wait: bool) -> Result<LockOutcome, FsError> {
        let owner = self.lock_owner(&owner.0)?;
        let kind = lock_kind(lock.kind)?;
        // A lock on bytes needs the access its kind does, as POSIX has it: a
        // shared one, to read; an exclusive one, to write.
        match kind {
            Some(locks::Kind::Shared) if !whole => self.check(open_flags::READ)?,
            Some(locks::Kind::Exclusive) if !whole => self.check(open_flags::WRITE)?,
            _ => {}
        }
        let (file, program) = (self.target().id(), self.file.description.borrow().owner);
        let request = locks::Request { whole, kind, start: lock.start, end: lock.end };
        let waiting = match self.fs.locks.lock(file, owner, request, wait)? {
            Outcome::Done => None,
            Outcome::Waiting(waiter) => Some(self.fs.lock_wait(waiter, program)?),
        };
        Ok(LockOutcome { waiting, held: self.fs.locks.holds(file, owner) })
    }

    fn test_lock(&mut self, owner: Bytes, lock: LockRange) -> Result<Option<LockHolder>, FsError> {
        let owner = self.lock_owner(&owner.0)?;
        let kind = lock_kind(lock.kind)?;
        if lock.start > lock.end || lock.end > LOCK_END {
            return Err(FsError::Invalid);
        }
        let found = self.fs.locks.test(self.target().id(), owner, kind, lock.start, lock.end);
        Ok(found.map(|lock| LockHolder {
            lock: LockRange { kind: lock_kind_number(lock.kind), start: lock.start, end: lock.end },
            process: match lock.owner {
                Owner::Process(connection) => Some(self.fs.owners.koid(connection).unwrap_or(0)),
                Owner::Open(_) => None,
            },
        }))
    }
}
