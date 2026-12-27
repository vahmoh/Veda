// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Advisory locks on files, which the VFS arbitrates between processes
//! (`file::lock`, `file::test_lock`), as Linux keeps them (its
//! `fs/locks.c`):
//!
//! * **`flock`'s**, on a whole file, held by an open file (an open file
//!   description), shared or exclusive. An open file holds one at most, and
//!   changing its kind takes the old one away first, as on Linux: a change
//!   refused leaves none.
//! * **Locks on bytes**, held by a process (POSIX's record locks,
//!   `fcntl`'s) or by an open file (Linux's OFD locks), which are in each
//!   other's way but not in `flock`'s. One owner's locks never overlap: a
//!   new one replaces what the owner held of its bytes, and merges with the
//!   owner's locks of its kind that it touches.
//!
//! A shared lock is in the way of other owners' exclusive ones, and an
//! exclusive one of all theirs. A request that a lock is in the way of
//! fails, or waits: waiting requests are granted, in the order they came,
//! once nothing is in their way, and a process's request that would wait
//! for ever fails with `Deadlock`, as Linux finds that
//! ([`MAX_DEADLOCK_HOPS`]). What becomes of waiting requests is told as
//! [`Notice`]s, which the VFS writes on their channels.
//!
//! A process owns locks by a secret only it has ([`Owners`]), drawn for the
//! connection that speaks for it (`vfs::lock_owner`): its locks go as that
//! connection closes ([`Locks::release`]), as a process's do as it ends.

use alloc::collections::BTreeMap;
use alloc::vec::Vec;

use proto::fs::{FsError, LOCK_END, LOCK_OWNER_SIZE};

use crate::same;

/// A file, by its file system's number and its inode (`Stat::device` and
/// `Stat::inode`), which no other file has while the system runs.
pub type FileId = (u64, u64);

/// Who holds a lock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Owner {
    /// An open file (an open file description), by the VFS's number for
    /// it: `flock`'s locks, and OFD locks.
    Open(u64),
    /// A process, by the VFS's number for the connection that speaks for
    /// it ([`Owners`]): POSIX's record locks.
    Process(u64),
}

/// A lock's kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Others may hold shared locks there too.
    Shared,
    /// No one else may hold a lock there.
    Exclusive,
}

impl Kind {
    /// Whether a lock of this kind and one of `other`'s, of two owners, are
    /// in each other's way.
    fn conflicts(self, other: Kind) -> bool {
        self == Kind::Exclusive || other == Kind::Exclusive
    }
}

/// A lock on bytes of a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Lock {
    pub owner: Owner,
    pub kind: Kind,
    /// Its first byte and its last, both held ([`LOCK_END`] at most).
    pub start: u64,
    pub end: u64,
}

impl Lock {
    /// Whether it holds any of the bytes `start..=end`.
    fn overlaps(&self, start: u64, end: u64) -> bool {
        self.start <= end && start <= self.end
    }
}

/// What a request asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Request {
    /// `flock`'s lock on the whole file, rather than one on bytes (`start`
    /// and `end` then count for nothing).
    pub whole: bool,
    /// The lock to hold; none to take away what the owner holds there.
    pub kind: Option<Kind>,
    /// The first byte and the last ([`LOCK_END`] at most).
    pub start: u64,
    pub end: u64,
}

/// What became of a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// Done: the lock asked for is held, or what was asked to go is gone.
    Done,
    /// It waits, as the waiter of this number, until it is granted or fails
    /// ([`Notice`]).
    Waiting(u64),
}

/// What became of a waiting request: granted (saying whether its owner
/// holds locks on the file's bytes now), or failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Notice {
    pub waiter: u64,
    pub result: Result<bool, FsError>,
}

/// The most locks the VFS holds, on all files together, which keeps what
/// they take of its memory small...
pub const MAX_LOCKS: usize = 1 << 16;
/// ... and on one file.
pub const MAX_FILE_LOCKS: usize = 4096;

/// How many waits deep a process's request is followed, looking for one for
/// a lock of the process asking: eleven, as far as Linux follows them (its
/// `MAX_DEADLK_ITERATIONS`, and one more).
pub const MAX_DEADLOCK_HOPS: usize = 11;

/// One file's locks.
#[derive(Default)]
struct FileLocks {
    /// `flock`'s: the open files that hold one, and its kind.
    whole: Vec<(u64, Kind)>,
    /// Locks on bytes: each owner's together, by their first bytes, owners
    /// in the order they came, as Linux lists them (which `F_GETLK` shows).
    bytes: Vec<Lock>,
}

impl FileLocks {
    fn len(&self) -> usize {
        self.whole.len() + self.bytes.len()
    }
}

/// A request that waits.
#[derive(Debug, Clone, Copy)]
struct Waiter {
    id: u64,
    file: FileId,
    owner: Owner,
    request: Request,
    /// The owner of the lock in its way, when it was last looked at.
    blocked_by: Owner,
}

impl Waiter {
    /// Whether its wait is followed in looking for deadlocks: a process's,
    /// for a lock on bytes (as Linux follows waits).
    fn followed(&self) -> bool {
        matches!(self.owner, Owner::Process(_)) && !self.request.whole
    }
}

/// The locks the VFS holds, and the requests that wait for one.
pub struct Locks {
    files: BTreeMap<FileId, FileLocks>,
    /// In the order they came.
    waiters: Vec<Waiter>,
    /// The number of the next waiter.
    next: u64,
    /// The locks held, on every file.
    count: usize,
    /// What became of waiting requests, not yet told.
    notices: Vec<Notice>,
}

impl Default for Locks {
    fn default() -> Locks {
        Locks::new()
    }
}

impl Locks {
    pub const fn new() -> Locks {
        Locks { files: BTreeMap::new(), waiters: Vec::new(), next: 1, count: 0, notices: Vec::new() }
    }

    /// Carries out `owner`'s `request` on `file`: holds the lock asked for,
    /// or takes away what the owner holds there. A lock in the way fails it
    /// with `Busy`, or, with `wait`, has it wait; a process's request that
    /// would wait for ever fails with `Deadlock` ([`Locks::deadlocked`]).
    /// `Invalid` for bytes that end before they start or past
    /// [`LOCK_END`], or for `flock`'s lock asked for by a process;
    /// `TooMany` for more locks than [`MAX_LOCKS`] in all or
    /// [`MAX_FILE_LOCKS`] on the file.
    pub fn lock(&mut self, file: FileId, owner: Owner, request: Request, wait: bool) -> Result<Outcome, FsError> {
        if request.whole {
            return self.lock_whole(file, owner, request, wait);
        }
        if request.start > request.end || request.end > LOCK_END {
            return Err(FsError::Invalid);
        }
        let Some(kind) = request.kind else {
            self.set_bytes(file, owner, None, request.start, request.end)?;
            self.settle(file);
            return Ok(Outcome::Done);
        };
        if let Some(holder) = self.bytes_in_the_way(file, owner, kind, request.start, request.end) {
            if !wait {
                return Err(FsError::Busy);
            }
            if matches!(owner, Owner::Process(_)) && self.deadlocked(owner, holder.owner) {
                return Err(FsError::Deadlock);
            }
            return Ok(Outcome::Waiting(self.wait(file, owner, request, holder.owner)));
        }
        self.set_bytes(file, owner, Some(kind), request.start, request.end)?;
        self.settle(file);
        Ok(Outcome::Done)
    }

    /// [`Locks::lock`] for `flock`'s lock.
    fn lock_whole(&mut self, file: FileId, owner: Owner, request: Request, wait: bool) -> Result<Outcome, FsError> {
        let Owner::Open(open) = owner else { return Err(FsError::Invalid) };
        // One of the kind asked for stays as it is; one of the other kind
        // goes first, whether the new one is granted or not, as on Linux.
        let mut changed = false;
        if let Some(locks) = self.files.get_mut(&file)
            && let Some(i) = locks.whole.iter().position(|&(o, _)| o == open)
        {
            if Some(locks.whole[i].1) == request.kind {
                return Ok(Outcome::Done);
            }
            locks.whole.remove(i);
            self.count -= 1;
            changed = true;
        }
        let outcome = match request.kind {
            None => Ok(Outcome::Done),
            Some(kind) => match self.whole_in_the_way(file, owner, kind) {
                Some(holder) if wait => Ok(Outcome::Waiting(self.wait(file, owner, request, holder))),
                Some(_) => Err(FsError::Busy),
                None => self.put_whole(file, open, kind).map(|()| {
                    changed = true;
                    Outcome::Done
                }),
            },
        };
        if changed {
            self.settle(file);
        }
        outcome
    }

    /// The first lock on `file`'s bytes in the way of one of `kind`'s on
    /// `start..=end` for `owner`, in the order Linux keeps them (each
    /// owner's together, by their first bytes, owners in the order they
    /// came): `F_GETLK`'s answer. For no kind (Linux's `F_OFD_GETLK` of
    /// `F_UNLCK`), the first of `owner`'s own among those bytes.
    pub fn test(&self, file: FileId, owner: Owner, kind: Option<Kind>, start: u64, end: u64) -> Option<Lock> {
        match kind {
            Some(kind) => self.bytes_in_the_way(file, owner, kind, start, end),
            None => self.files.get(&file)?.bytes.iter().find(|l| l.owner == owner && l.overlaps(start, end)).copied(),
        }
    }

    /// Whether `owner` holds locks on `file`'s bytes.
    pub fn holds(&self, file: FileId, owner: Owner) -> bool {
        self.files.get(&file).is_some_and(|locks| locks.bytes.iter().any(|l| l.owner == owner))
    }

    /// Waiter `waiter` gave up (its channel closed): it waits no more.
    pub fn cancel(&mut self, waiter: u64) {
        self.waiters.retain(|w| w.id != waiter);
    }

    /// `owner` is no more (an open file's last connection closed, or the
    /// connection that speaks for a process): its locks go from every file,
    /// and its waiting requests fail (`BadFd`).
    pub fn release(&mut self, owner: Owner) {
        let mut changed = Vec::new();
        for (file, locks) in self.files.iter_mut() {
            let before = locks.len();
            locks.bytes.retain(|l| l.owner != owner);
            locks.whole.retain(|&(o, _)| Owner::Open(o) != owner);
            if locks.len() < before {
                self.count -= before - locks.len();
                changed.push(*file);
            }
        }
        self.fail_waiters(|w| w.owner == owner);
        for file in changed {
            self.settle(file);
        }
    }

    /// `file` is open no more: its locks go, and its waiting requests fail
    /// (`BadFd`).
    pub fn forget(&mut self, file: FileId) {
        if let Some(locks) = self.files.remove(&file) {
            self.count -= locks.len();
        }
        self.fail_waiters(|w| w.file == file);
    }

    /// What became of waiting requests since this was last asked.
    pub fn notices(&mut self) -> Vec<Notice> {
        core::mem::take(&mut self.notices)
    }

    /// Fails the waiting requests `gone` picks (`BadFd`).
    fn fail_waiters(&mut self, gone: impl Fn(&Waiter) -> bool) {
        let (failed, kept): (Vec<Waiter>, Vec<Waiter>) = core::mem::take(&mut self.waiters).into_iter().partition(gone);
        self.waiters = kept;
        self.notices.extend(failed.into_iter().map(|w| Notice { waiter: w.id, result: Err(FsError::BadFd) }));
    }

    /// Has `owner`'s `request` on `file` wait, its way barred by a lock of
    /// `blocked_by`'s; returns its waiter's number.
    fn wait(&mut self, file: FileId, owner: Owner, request: Request, blocked_by: Owner) -> u64 {
        let id = self.next;
        self.next += 1;
        self.waiters.push(Waiter { id, file, owner, request, blocked_by });
        id
    }

    /// The first lock on `file`'s bytes that is in the way of one of
    /// `kind`'s on `start..=end` for `owner`.
    fn bytes_in_the_way(&self, file: FileId, owner: Owner, kind: Kind, start: u64, end: u64) -> Option<Lock> {
        let locks = self.files.get(&file)?;
        locks.bytes.iter().find(|l| l.owner != owner && l.overlaps(start, end) && l.kind.conflicts(kind)).copied()
    }

    /// The open file whose `flock` lock on `file` is in the way of one of
    /// `kind`'s for `owner`.
    fn whole_in_the_way(&self, file: FileId, owner: Owner, kind: Kind) -> Option<Owner> {
        let locks = self.files.get(&file)?;
        locks.whole.iter().find(|&&(o, k)| Owner::Open(o) != owner && k.conflicts(kind)).map(|&(o, _)| Owner::Open(o))
    }

    /// Gives open file `open` `flock`'s lock of `kind` on `file`, in place
    /// of the one it holds.
    fn put_whole(&mut self, file: FileId, open: u64, kind: Kind) -> Result<(), FsError> {
        let full = self.count >= MAX_LOCKS;
        let locks = self.files.entry(file).or_default();
        if let Some(mine) = locks.whole.iter_mut().find(|(o, _)| *o == open) {
            mine.1 = kind;
            return Ok(());
        }
        if full || locks.len() >= MAX_FILE_LOCKS {
            self.tidy(file);
            return Err(FsError::TooMany);
        }
        locks.whole.push((open, kind));
        self.count += 1;
        Ok(())
    }

    /// Makes `owner`'s locks on `file`'s bytes `start..=end` one of
    /// `kind`'s, or none: what it held of them goes, what it held beside
    /// them stays, and its locks of one kind that touch merge.
    fn set_bytes(
        &mut self,
        file: FileId,
        owner: Owner,
        kind: Option<Kind>,
        start: u64,
        end: u64,
    ) -> Result<(), FsError> {
        let empty = FileLocks::default();
        let locks = self.files.get(&file).unwrap_or(&empty);
        // The owner's locks, together: where, and how many.
        let at = locks.bytes.iter().position(|l| l.owner == owner).unwrap_or(locks.bytes.len());
        let len = locks.bytes[at..].iter().take_while(|l| l.owner == owner).count();
        let mut mine = Vec::with_capacity(len + 2);
        for l in &locks.bytes[at..at + len] {
            if !l.overlaps(start, end) {
                mine.push(*l);
                continue;
            }
            if l.start < start {
                mine.push(Lock { end: start - 1, ..*l });
            }
            if l.end > end {
                mine.push(Lock { start: end + 1, ..*l });
            }
        }
        if let Some(kind) = kind {
            mine.push(Lock { owner, kind, start, end });
        }
        mine.sort_by_key(|l| l.start);
        let mut merged: Vec<Lock> = Vec::with_capacity(mine.len());
        for l in mine {
            match merged.last_mut() {
                // No lock ends past LOCK_END: one more is still a number.
                Some(last) if last.kind == l.kind && last.end + 1 >= l.start => last.end = last.end.max(l.end),
                _ => merged.push(l),
            }
        }
        let grows = merged.len() > len;
        if grows && (self.count + merged.len() - len > MAX_LOCKS || locks.len() + merged.len() - len > MAX_FILE_LOCKS) {
            return Err(FsError::TooMany);
        }
        if len == 0 && merged.is_empty() {
            return Ok(());
        }
        self.count = self.count + merged.len() - len;
        let locks = self.files.entry(file).or_default();
        locks.bytes.splice(at..at + len, merged);
        Ok(())
    }

    /// Grants the requests that wait on `file` that nothing is in the way
    /// of now, in the order they came, and fails a process's that would
    /// wait for ever, as Linux's waiters, woken, try again.
    fn settle(&mut self, file: FileId) {
        let mut i = 0;
        while let Some(&w) = self.waiters.get(i) {
            if w.file != file {
                i += 1;
                continue;
            }
            let holder = match w.request {
                Request { kind: None, .. } => None,
                Request { whole: true, kind: Some(kind), .. } => self.whole_in_the_way(file, w.owner, kind),
                Request { kind: Some(kind), start, end, .. } => {
                    self.bytes_in_the_way(file, w.owner, kind, start, end).map(|l| l.owner)
                }
            };
            match holder {
                None => {
                    self.waiters.remove(i);
                    let result = self.grant(&w);
                    self.notices.push(Notice { waiter: w.id, result });
                    // What its owner holds now may let those before it go.
                    i = 0;
                }
                Some(holder) => {
                    self.waiters[i].blocked_by = holder;
                    if w.followed() && self.deadlocked(w.owner, holder) {
                        self.waiters.remove(i);
                        self.notices.push(Notice { waiter: w.id, result: Err(FsError::Deadlock) });
                    } else {
                        i += 1;
                    }
                }
            }
        }
        self.tidy(file);
    }

    /// Holds the lock waiter `w` asked for, nothing being in its way;
    /// whether its owner holds locks on the file's bytes now.
    fn grant(&mut self, w: &Waiter) -> Result<bool, FsError> {
        match (w.request.kind, w.owner) {
            (Some(kind), Owner::Open(open)) if w.request.whole => self.put_whole(w.file, open, kind)?,
            (Some(kind), _) if !w.request.whole => {
                self.set_bytes(w.file, w.owner, Some(kind), w.request.start, w.request.end)?
            }
            _ => return Err(FsError::Invalid),
        }
        Ok(self.holds(w.file, w.owner))
    }

    /// Whether `caller`, a process, waiting for a lock of `holder`'s would
    /// wait for ever, as Linux finds that: `holder` waits for a lock the
    /// caller holds, or for one of an owner that waits for one the caller
    /// holds, and so on, [`MAX_DEADLOCK_HOPS`] deep. Of each process, its
    /// last request to wait (for a lock on bytes) is followed; open files'
    /// waits are not, as they belong to no process.
    fn deadlocked(&self, caller: Owner, holder: Owner) -> bool {
        let mut holder = holder;
        for _ in 0..MAX_DEADLOCK_HOPS {
            let Some(w) = self.waiters.iter().rev().find(|w| w.owner == holder && w.followed()) else { return false };
            holder = w.blocked_by;
            if holder == caller {
                return true;
            }
        }
        false
    }

    /// Forgets `file`'s locks if it has none left.
    fn tidy(&mut self, file: FileId) {
        if self.files.get(&file).is_some_and(|locks| locks.len() == 0) {
            self.files.remove(&file);
        }
    }
}

/// The processes that own locks: each by the connection that speaks for
/// it, the secret that names it (`vfs::lock_owner`), drawn from the
/// kernel's random generator, and the kernel object id it gave. Secrets are
/// compared in constant time: no answer tells how near a guess came.
#[derive(Default)]
pub struct Owners {
    owners: Vec<OwnerEntry>,
}

struct OwnerEntry {
    conn: u64,
    secret: [u8; LOCK_OWNER_SIZE],
    koid: u64,
}

impl Owners {
    pub const fn new() -> Owners {
        Owners { owners: Vec::new() }
    }

    /// The secret of connection `conn`'s process, if it has one.
    pub fn secret(&self, conn: u64) -> Option<[u8; LOCK_OWNER_SIZE]> {
        self.owners.iter().find(|o| o.conn == conn).map(|o| o.secret)
    }

    /// Names connection `conn`'s process, of kernel object id `koid`, by
    /// `secret` (random bytes the caller drew), unless it is named already.
    pub fn add(&mut self, conn: u64, koid: u64, secret: [u8; LOCK_OWNER_SIZE]) {
        if self.secret(conn).is_none() {
            self.owners.push(OwnerEntry { conn, secret, koid });
        }
    }

    /// The connection of the process whose secret is `secret`.
    pub fn find(&self, secret: &[u8]) -> Option<u64> {
        self.owners.iter().find(|o| same(&o.secret, secret)).map(|o| o.conn)
    }

    /// The kernel object id connection `conn`'s process gave.
    pub fn koid(&self, conn: u64) -> Option<u64> {
        self.owners.iter().find(|o| o.conn == conn).map(|o| o.koid)
    }

    /// Connection `conn` closed: its secret names no one any more.
    pub fn remove(&mut self, conn: u64) {
        self.owners.retain(|o| o.conn != conn);
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/filesystem/locks/tests.rs"]
mod tests;
