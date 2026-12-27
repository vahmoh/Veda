// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! `/dev/shm`: shared memory objects, the memory POSIX programs share by
//! name (`shm_open`; `sem_open` keeps a semaphore in one).
//!
//! An object is memory with a size, which a program opens as a file of the
//! VFS: what the file reads and writes is the memory, and a mapping of the
//! file maps the memory itself ([`Shm::memory`]), so that every process
//! that maps it shares it. The memory is the service's ([`Memory`], a VMO
//! there); here the objects are named, sized and counted.
//!
//! * **Names.** `/dev/shm` is one directory, of objects alone. An object
//!   may have several names ([`Shm::link`]), as a file on Linux has hard
//!   links: the C library's `sem_open` makes a semaphore under a name of
//!   its own, then links it to the one it is opened by, so that no program
//!   sees it half made.
//! * **Lifetime.** An object lives while it has a name or something has it
//!   open ([`Shm::hold`]), as a file does; the processes that map its
//!   memory keep the memory itself.
//! * **Size.** In bytes, as a file's (`ftruncate`, writes past the end):
//!   its memory grows with it, and never shrinks, so what an object no
//!   longer holds is cleared, and reads as zeros if it grows again. A
//!   mapping may reach past the end, into memory that reads as zeros, as a
//!   memory file's does.

use alloc::collections::BTreeMap;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::ops::Bound;

use proto::fs::{DirEntry, FsError, Stat, device, open_flags};

/// Names an object, never again another while the system runs: its inode
/// number.
pub type Id = u64;

/// The directory's inode number; the objects' follow it.
pub const DIR: Id = 1;

/// The most objects at once, and the most names: each object holds memory,
/// and a handle of the service's. Past them, as past its size, there is no
/// room (`NoSpace`), as on a file system out of inodes.
pub const MAX_OBJECTS: usize = 8192;

/// The largest an object grows, in bytes: as large as a file.
pub const MAX_SIZE: u64 = 1 << 31;

/// The most bytes cleared in one write to the memory.
const CLEAR_STEP: usize = 64 * 1024;

/// The memory of an object, which the service provides.
pub trait Memory {
    /// Makes it hold at least `len` bytes (it never shrinks).
    fn reserve(&mut self, len: u64) -> Result<(), FsError>;
    /// Reads `buf.len()` bytes at `offset`, within what it holds.
    fn read(&self, offset: u64, buf: &mut [u8]) -> Result<(), FsError>;
    /// Writes `data` at `offset`, within what it holds.
    fn write(&mut self, offset: u64, data: &[u8]) -> Result<(), FsError>;
}

/// A shared memory object.
struct Object<M> {
    memory: M,
    /// Its size, in bytes: its memory holds at least as much.
    size: u64,
    /// Nanoseconds since the Unix epoch.
    modified: u64,
    /// How many names it has in the directory.
    names: usize,
    /// How many open files have it.
    open: usize,
}

/// The directory of shared memory objects.
pub struct Shm<M> {
    names: BTreeMap<String, Id>,
    objects: BTreeMap<Id, Object<M>>,
    next: Id,
    /// The directory's modification time.
    modified: u64,
    /// The time now, in nanoseconds since the Unix epoch.
    clock: fn() -> u64,
}

impl<M: Memory> Shm<M> {
    /// An empty directory.
    pub fn new(clock: fn() -> u64) -> Shm<M> {
        Shm { names: BTreeMap::new(), objects: BTreeMap::new(), next: DIR + 1, modified: clock(), clock }
    }

    /// What a path inside the directory (its components after `/dev/shm`)
    /// names: the directory itself (`None`), or an object.
    pub fn find(&self, comps: &[&str]) -> Result<Option<Id>, FsError> {
        match comps {
            [] => Ok(None),
            [name] => self.names.get(*name).map(|&id| Some(id)).ok_or(FsError::NotFound),
            [name, ..] if self.names.contains_key(*name) => Err(FsError::NotDir),
            _ => Err(FsError::NotFound),
        }
    }

    /// The name of the object a path names, or would: `IsDir` for the
    /// directory, and what [`Shm::find`] says of a path below an object.
    fn name<'p>(&self, comps: &[&'p str]) -> Result<&'p str, FsError> {
        match comps {
            [] => Err(FsError::IsDir),
            [name] => Ok(name),
            _ => Err(self.find(comps).err().unwrap_or(FsError::NotFound)),
        }
    }

    fn object(&self, id: Id) -> Result<&Object<M>, FsError> {
        self.objects.get(&id).ok_or(FsError::BadFd)
    }

    fn object_mut(&mut self, id: Id) -> Result<&mut Object<M>, FsError> {
        self.objects.get_mut(&id).ok_or(FsError::BadFd)
    }

    /// What there is to know of the directory (`None`) or an object.
    pub fn stat(&self, id: Option<Id>) -> Result<Stat, FsError> {
        let (size, modified, inode) = match id {
            None => (self.names.len() as u64, self.modified, DIR),
            Some(id) => {
                let o = self.object(id)?;
                (o.size, o.modified, id)
            }
        };
        let is_dir = id.is_none();
        let (mode, links) = (Stat::usual_mode(is_dir, false, false), 1);
        Ok(Stat { size, is_dir, modified, inode, device: device::SHM, mode, links, ..Stat::default() })
    }

    /// The directory's entries whose names come after `after` in the order
    /// of their bytes, in that order.
    pub fn entries_after<'a>(&'a self, after: &str) -> impl Iterator<Item = DirEntry> + 'a {
        let names = self.names.range::<str, _>((Bound::Excluded(after), Bound::Unbounded));
        names.filter_map(|(name, &id)| {
            let o = self.objects.get(&id)?;
            Some(DirEntry {
                name: name.clone(),
                size: o.size,
                modified: o.modified,
                inode: id,
                mode: Stat::usual_mode(false, false, false),
                links: 1,
                ..DirEntry::default()
            })
        })
    }

    /// Finds or makes (`open_flags::CREATE`, with memory from `memory`) the
    /// object at `comps` for opening with `flags`, emptying it if they ask
    /// (`TRUNCATE`). What opens it then [holds](Shm::hold) it.
    pub fn open(
        &mut self,
        comps: &[&str],
        flags: u32,
        memory: impl FnOnce() -> Result<M, FsError>,
    ) -> Result<Id, FsError> {
        let name = self.name(comps)?;
        let id = match self.names.get(name) {
            Some(_) if flags & open_flags::CREATE != 0 && flags & open_flags::EXCLUSIVE != 0 => {
                return Err(FsError::Exists);
            }
            Some(&id) => id,
            None if flags & open_flags::CREATE != 0 => self.create(name, memory()?)?,
            None => return Err(FsError::NotFound),
        };
        if flags & open_flags::TRUNCATE != 0 {
            self.truncate(id, 0)?;
        }
        Ok(id)
    }

    /// Makes an object named `name`, empty, of `memory`.
    fn create(&mut self, name: &str, memory: M) -> Result<Id, FsError> {
        if self.objects.len() >= MAX_OBJECTS || self.names.len() >= MAX_OBJECTS {
            return Err(FsError::NoSpace);
        }
        let id = self.next;
        self.next += 1;
        let now = (self.clock)();
        self.objects.insert(id, Object { memory, size: 0, modified: now, names: 1, open: 0 });
        self.names.insert(name.to_string(), id);
        self.modified = now;
        Ok(id)
    }

    /// Something opened object `id`.
    pub fn hold(&mut self, id: Id) {
        if let Some(o) = self.objects.get_mut(&id) {
            o.open += 1;
        }
    }

    /// Something that had object `id` open closed it: an object with no
    /// name goes with the last.
    pub fn release(&mut self, id: Id) {
        if let Some(o) = self.objects.get_mut(&id) {
            o.open = o.open.saturating_sub(1);
            self.forget_if_unused(id);
        }
    }

    /// Lets object `id` go if it has no name and nothing has it open.
    fn forget_if_unused(&mut self, id: Id) {
        if self.objects.get(&id).is_some_and(|o| o.names == 0 && o.open == 0) {
            self.objects.remove(&id);
        }
    }

    /// Takes away the name `comps`: the object goes with its last name,
    /// once nothing has it open. The directory itself stays (`Denied`).
    pub fn unlink(&mut self, comps: &[&str]) -> Result<(), FsError> {
        let name = match self.name(comps) {
            Err(FsError::IsDir) => return Err(FsError::Denied),
            name => name?,
        };
        let id = self.names.remove(name).ok_or(FsError::NotFound)?;
        if let Some(o) = self.objects.get_mut(&id) {
            o.names -= 1;
        }
        self.forget_if_unused(id);
        self.modified = (self.clock)();
        Ok(())
    }

    /// Gives the object at `from` the name `to` as well (`Exists` if `to`
    /// is taken).
    pub fn link(&mut self, from: &[&str], to: &[&str]) -> Result<(), FsError> {
        let id = self.find(from)?.ok_or(FsError::IsDir)?;
        let name = self.name(to)?;
        if self.names.contains_key(name) {
            return Err(FsError::Exists);
        }
        if self.names.len() >= MAX_OBJECTS {
            return Err(FsError::NoSpace);
        }
        self.names.insert(name.to_string(), id);
        self.object_mut(id)?.names += 1;
        self.modified = (self.clock)();
        Ok(())
    }

    /// Moves the name `from` to `to`. If `to` is taken, the move fails with
    /// `Exists` unless `replace` is set: then `to` names the object `from`
    /// did, and the one it named loses that name. Two names of one object
    /// stay as they are, as POSIX's `rename` has it.
    pub fn rename(&mut self, from: &[&str], to: &[&str], replace: bool) -> Result<(), FsError> {
        // The directory itself stays where it is.
        let id = self.find(from)?.ok_or(FsError::Denied)?;
        let from = self.name(from)?;
        let to = match self.name(to) {
            Err(FsError::IsDir) => return Err(FsError::Denied),
            to => to?,
        };
        match self.names.get(to).copied() {
            Some(old) if old == id => return Ok(()),
            Some(_) if !replace => return Err(FsError::Exists),
            Some(old) => {
                self.names.remove(to);
                if let Some(o) = self.objects.get_mut(&old) {
                    o.names -= 1;
                }
                self.forget_if_unused(old);
            }
            None => {}
        }
        self.names.remove(from);
        self.names.insert(to.to_string(), id);
        self.modified = (self.clock)();
        Ok(())
    }

    /// Reads up to `len` bytes of object `id` at `offset` (none past its
    /// end).
    pub fn read(&self, id: Id, offset: u64, len: usize) -> Result<Vec<u8>, FsError> {
        let o = self.object(id)?;
        let n = o.size.saturating_sub(offset).min(len as u64) as usize;
        let mut buf = vec![0; n];
        if n > 0 {
            o.memory.read(offset, &mut buf)?;
        }
        Ok(buf)
    }

    /// Writes `data` into object `id` at `offset` (at its end with
    /// `append`), growing it as needed; returns where the data went.
    pub fn write(&mut self, id: Id, offset: u64, append: bool, data: &[u8]) -> Result<u64, FsError> {
        let now = (self.clock)();
        let o = self.object_mut(id)?;
        let at = if append { o.size } else { offset };
        let end = at.checked_add(data.len() as u64).filter(|&end| end <= MAX_SIZE).ok_or(FsError::NoSpace)?;
        if !data.is_empty() {
            o.memory.reserve(end)?;
            o.memory.write(at, data)?;
            o.size = o.size.max(end);
        }
        o.modified = now;
        Ok(at)
    }

    /// Makes object `id` `len` bytes long: what it loses is cleared, what
    /// it gains reads as zeros.
    pub fn truncate(&mut self, id: Id, len: u64) -> Result<(), FsError> {
        if len > MAX_SIZE {
            return Err(FsError::NoSpace);
        }
        let now = (self.clock)();
        let o = self.object_mut(id)?;
        if len < o.size {
            let zeros = vec![0u8; (o.size - len).min(CLEAR_STEP as u64) as usize];
            let mut at = len;
            while at < o.size {
                let n = (o.size - at).min(zeros.len() as u64) as usize;
                o.memory.write(at, &zeros[..n])?;
                at += n as u64;
            }
        } else {
            o.memory.reserve(len)?;
        }
        o.size = len;
        o.modified = now;
        Ok(())
    }

    /// The size of object `id`, in bytes.
    pub fn size(&self, id: Id) -> Result<u64, FsError> {
        Ok(self.object(id)?.size)
    }

    /// The memory of object `id`, made to hold at least `len` bytes (past
    /// its size, which stays, it reads as zeros): to map.
    pub fn memory(&mut self, id: Id, len: u64) -> Result<&M, FsError> {
        if len > MAX_SIZE {
            return Err(FsError::NoSpace);
        }
        let o = self.object_mut(id)?;
        o.memory.reserve(len)?;
        Ok(&o.memory)
    }

    /// Sets the modification time of object `id` (nanoseconds since the
    /// Unix epoch; 0: now).
    pub fn set_modified(&mut self, id: Id, modified: u64) -> Result<(), FsError> {
        let now = (self.clock)();
        self.object_mut(id)?.modified = if modified == 0 { now } else { modified };
        Ok(())
    }

    /// The bytes of every object.
    pub fn bytes(&self) -> u64 {
        self.objects.values().map(|o| o.size).sum()
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/filesystem/shared_memory/tests.rs"]
mod tests;
