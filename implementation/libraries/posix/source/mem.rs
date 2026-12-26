// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Memory: `mmap` and friends.
//!
//! Memory files (`memfd_create`) map as [`crate::memfd`] says, and so do
//! shared memory objects (`/dev/shm`, files of the VFS's whose bytes are
//! memory): a shared mapping of one is its memory itself, which the VFS
//! hands out (`file::memory`), shared with every process that maps it.
//!
//! Private anonymous memory is the kernel's private memory (`vm_allocate`):
//! its pages are freed as soon as they are unmapped, parts of mappings
//! included, or dropped with `MADV_DONTNEED`. Other mappings get a VMO of
//! their own, which the mapping keeps alive (the handle is closed at once).
//! Either way `munmap` and `mprotect` are plain kernel calls on address
//! ranges. A mapping takes the place of others (`MAP_FIXED`) in one step of
//! the kernel's (`map_flags::REPLACE`): no other thread's memory can come
//! in between, and none finds nothing there. A process `fork` makes has a
//! copy of a private mapping (the kernel's, copy-on-write) and the memory
//! of a shared one itself, which the kernel is told of each
//! (`map_flags::SHARED`), but for what `madvise` keeps from it or wipes for
//! it, which the kernel keeps account of too (`vm_inherit`).
//!
//! A mapping that does not write a file is the file's pages as the VFS
//! gives them out (`file::pages`), shared by everyone who maps them: the
//! system image's own, as programs run from them, or memory that shows what
//! is written into the file, as a shared mapping's must. `mprotect` cannot
//! make them writable, private or not (`EACCES`). A private mapping that
//! writes, or reaches past the file's last page, is a copy of the file's
//! bytes: changes are never written back, so shared writable file mappings
//! are refused.

use abi::{Error, Rights, map_flags};
use runtime::object::Vmo;
use runtime::sync::{Mutex, MutexGuard};
use runtime::vm;

use crate::error::{self, SysResult};
use crate::fd::{self, Object};
use crate::file::VfsFile;
use crate::linux::errno::*;
use crate::linux::mman::*;

const PAGE: usize = abi::PAGE_SIZE;

/// The kernel's mapping flags for POSIX protections.
pub(crate) fn map_prot(prot: u32) -> usize {
    let mut f = 0;
    if prot & PROT_READ != 0 {
        f |= map_flags::READ;
    }
    // Pages that can be written or executed can be read, as on Linux.
    if prot & PROT_WRITE != 0 {
        f |= map_flags::READ | map_flags::WRITE;
    }
    if prot & PROT_EXEC != 0 {
        f |= map_flags::READ | map_flags::EXECUTE;
    }
    f
}

/// What `mmap` is asked to map, ready: whatever can be refused is by now,
/// and the bytes of a file are read, if the mapping is a copy of them. So
/// what it takes the place of (`MAP_FIXED`) is there until the mapping is,
/// whole.
pub struct Mapping {
    /// `None` for new private memory.
    memory: Option<Memory>,
    addr: usize,
    len: usize,
    /// The kernel's flags for its protection and its place.
    flags: usize,
}

/// Held while the memory of a mapping has a handle as well, and while `fork`
/// copies the process: a copy made meanwhile would share the memory of a
/// private mapping, which the handle could have given to anyone.
static MAPPED: Mutex<()> = Mutex::new(());

/// Holds off the mappings that are being made ([`MAPPED`]).
pub(crate) fn hold() -> MutexGuard<'static, ()> {
    MAPPED.lock()
}

impl Mapping {
    /// What the arguments of `mmap` say.
    pub fn new(addr: usize, len: usize, prot: u32, flags: u32, fd: i32, offset: i64) -> Result<Mapping, isize> {
        if len == 0
            || offset < 0
            || !(offset as usize).is_multiple_of(PAGE)
            || prot & !(PROT_READ | PROT_WRITE | PROT_EXEC) != 0
        {
            return Err(EINVAL);
        }
        let len = len.checked_next_multiple_of(PAGE).ok_or(ENOMEM)?;
        let private = match flags & MAP_TYPE {
            MAP_PRIVATE => true,
            MAP_SHARED | MAP_SHARED_VALIDATE => false,
            _ => return Err(EINVAL),
        };
        // Where it goes. (`MAP_FIXED_NOREPLACE` counts if both are given.)
        let place = match flags & (MAP_FIXED | MAP_FIXED_NOREPLACE) {
            0 => 0,
            MAP_FIXED => map_flags::REPLACE,
            _ => map_flags::FIXED,
        };
        if place != 0 && !addr.is_multiple_of(PAGE) {
            return Err(EINVAL);
        }
        let commit = if flags & MAP_POPULATE != 0 { map_flags::COMMIT } else { 0 };
        let memory = match (flags & MAP_ANONYMOUS != 0, private) {
            (true, true) => None,
            (true, false) => Some(Memory { shared: true, ..Memory::own(Vmo::create(len).map_err(map_error)?) }),
            (false, _) => Some(Memory::of_descriptor(fd, offset as u64, len, prot, private)?),
        };
        Ok(Mapping { memory, addr: addr & !(PAGE - 1), len, flags: map_prot(prot) | place | commit })
    }

    /// Maps it: where that is.
    ///
    /// # Safety
    /// With `MAP_FIXED`, what is mapped there goes: nothing may use it.
    pub unsafe fn map(self) -> SysResult {
        let Some(Memory { vmo, offset, shared }) = self.memory else {
            return vm::allocate(None, self.len, self.addr, self.flags).map_err(map_error);
        };
        let kind = if shared { map_flags::SHARED } else { 0 };
        let held = MAPPED.lock();
        let mapped = vm::map(None, &vmo, offset, self.len, self.addr, self.flags | kind);
        drop(vmo);
        drop(held);
        mapped.map_err(map_error)
    }
}

/// `mmap`.
///
/// # Safety
/// As [`Mapping::map`].
pub unsafe fn mmap(addr: usize, len: usize, prot: u32, flags: u32, fd: i32, offset: i64) -> SysResult {
    let mapping = Mapping::new(addr, len, prot, flags, fd, offset)?;
    // SAFETY: per the caller.
    unsafe { mapping.map() }
}

/// The `errno` for a mapping that cannot be made.
pub(crate) fn map_error(e: Error) -> isize {
    match e {
        Error::AlreadyExists => EEXIST,
        Error::NoMemory | Error::OutOfRange => ENOMEM,
        e => error::kernel(e),
    }
}

/// The memory of a mapping that is not the kernel's private memory: a VMO's,
/// from an offset on.
pub(crate) struct Memory {
    pub vmo: Vmo,
    pub offset: usize,
    /// A process that `fork` makes has the memory itself, even where nothing
    /// else reaches it, as `MAP_SHARED` has it.
    pub shared: bool,
}

impl Memory {
    /// All of a VMO, which is the mapping's own.
    pub fn own(vmo: Vmo) -> Memory {
        Memory { vmo, offset: 0, shared: false }
    }

    /// `len` bytes of what a descriptor is of, from `offset` on.
    fn of_descriptor(fd: i32, offset: u64, len: usize, prot: u32, private: bool) -> Result<Memory, isize> {
        let desc = fd::get(fd)?;
        if !desc.readable() {
            return Err(EACCES);
        }
        let file = match &desc.object {
            Object::File(file) => file,
            Object::Memfd(file) => return file.mapping(offset, len, prot, !private, desc.writable()),
            _ => return Err(ENODEV),
        };
        let writes = prot & PROT_WRITE != 0;
        if !private {
            let end = offset.checked_add(len as u64).ok_or(ENOMEM)?;
            if let Some(vmo) = file.memory(end)? {
                if writes && !desc.writable() {
                    return Err(EACCES);
                }
                return Ok(Memory { vmo, offset: offset as usize, shared: true });
            }
            // Other files' changes are never written back: a shared mapping
            // of one can only be read.
            if writes {
                return Err(ENODEV);
            }
        }
        Memory::of_file(file, offset, len, writes, private)
    }

    /// `len` bytes of `file` from `offset` on: its pages, if the mapping
    /// does not write them and, where it is private, the file has them all
    /// (what lies past them may be memory the program means to write, once
    /// `mprotect` lets it); otherwise a copy of them. A shared mapping is a
    /// copy only of what never changes: a file whose pages cannot be had is
    /// not mapped shared, which would then show what the file no longer has.
    /// It is mapped through a handle that cannot write: the kernel then
    /// refuses to make it writable later (`mprotect`), as its changes would
    /// never reach the file.
    fn of_file(file: &VfsFile, offset: u64, len: usize, writes: bool, private: bool) -> Result<Memory, isize> {
        let has_all = || {
            let end = file.stat().ok()?.size.checked_next_multiple_of(PAGE as u64)?;
            Some(offset.checked_add(len as u64)? <= end)
        };
        if !writes && (!private || has_all() == Some(true)) {
            match file.pages(offset, len) {
                Ok(Some(pages)) => return Ok(Memory::own(pages)),
                Ok(None) => {}
                Err(_) if private => {}
                Err(e) => return Err(e),
            }
        }
        let vmo = Vmo::create(len).map_err(map_error)?;
        file.read_into(&vmo, len, offset)?;
        if private {
            return Ok(Memory::own(vmo));
        }
        let rights = vmo.0.basic_info().map_err(error::kernel)?.rights & !Rights::WRITE.0;
        let read_only = Vmo::from_handle(vmo.0.duplicate(Some(Rights(rights))).map_err(error::kernel)?);
        Ok(Memory { shared: true, ..Memory::own(read_only) })
    }
}

pub fn munmap(addr: usize, len: usize) -> SysResult {
    if !addr.is_multiple_of(PAGE) || len == 0 {
        return Err(EINVAL);
    }
    match vm::unmap(None, addr, len) {
        // Nothing mapped there is fine.
        Ok(()) | Err(Error::NotFound) => Ok(0),
        Err(e) => Err(error::kernel(e)),
    }
}

pub fn mprotect(addr: usize, len: usize, prot: u32) -> SysResult {
    if !addr.is_multiple_of(PAGE) || prot & !(PROT_READ | PROT_WRITE | PROT_EXEC) != 0 {
        return Err(EINVAL);
    }
    if len == 0 {
        return Ok(0);
    }
    vm::protect(None, addr, len, map_prot(prot)).map(|_| 0).map_err(|e| match e {
        Error::NotFound | Error::OutOfRange => ENOMEM,
        Error::AccessDenied => EACCES,
        e => error::kernel(e),
    })
}

/// `membarrier`: the commands that order the memory accesses of this
/// process's threads, which the kernel's barrier on the processors running
/// them carries out (`vm_barrier`): `MEMBARRIER_CMD_PRIVATE_EXPEDITED`, as
/// the dynamic linker has it give every thread a library's thread-local
/// storage, its registration (which it does not need here), and the query
/// of what is had. The others, for memory other processes share, for the
/// instruction caches (`SYNC_CORE`) or restartable sequences, are not had
/// (`EINVAL`, as Linux says of commands it has not).
pub fn membarrier(cmd: u32, flags: u32) -> SysResult {
    use crate::linux::membarrier::{PRIVATE_EXPEDITED, QUERY, REGISTER_PRIVATE_EXPEDITED};
    match (cmd, flags) {
        (QUERY, 0) => Ok((PRIVATE_EXPEDITED | REGISTER_PRIVATE_EXPEDITED) as usize),
        (REGISTER_PRIVATE_EXPEDITED, 0) => Ok(0),
        (PRIVATE_EXPEDITED, 0) => vm::barrier().map(|()| 0).map_err(error::kernel),
        _ => Err(EINVAL),
    }
}

/// `madvise`. Dropping pages (`MADV_DONTNEED`, `MADV_FREE`) frees them at
/// once in private anonymous memory, which reads as zeros afterwards; other
/// memory has nowhere to take its contents back from, so the advice is
/// refused there (`EINVAL`, as on Linux where it cannot apply). What a copy
/// `fork` makes has of the range is the kernel's to say (`vm_inherit`):
/// nothing (`MADV_DONTFORK`, until `MADV_DOFORK`), or zeros
/// (`MADV_WIPEONFORK`, until `MADV_KEEPONFORK`), which a generator of random
/// numbers counts on to reseed in the copy, for private anonymous memory
/// alone (`EINVAL` otherwise, as on Linux). Advice for a range that is not
/// mapped throughout is `ENOMEM`, and changes nothing. Other advice is
/// taken as given.
pub fn madvise(addr: usize, len: usize, advice: u32) -> SysResult {
    use abi::inherit_flags::{OMIT, ZERO};
    if !addr.is_multiple_of(PAGE) {
        return Err(EINVAL);
    }
    let len = len.checked_next_multiple_of(PAGE).ok_or(EINVAL)?;
    if len == 0 {
        return Ok(0);
    }
    let done = |r: Result<(), Error>| {
        r.map(|()| 0).map_err(|e| match e {
            Error::NotFound => ENOMEM,
            Error::NotSupported => EINVAL,
            e => error::kernel(e),
        })
    };
    match advice {
        MADV_DONTNEED | MADV_FREE => done(vm::decommit(None, addr, len)),
        MADV_DONTFORK => done(vm::inherit(None, addr, len, OMIT, 0)),
        MADV_DOFORK => done(vm::inherit(None, addr, len, 0, OMIT)),
        MADV_WIPEONFORK => done(vm::inherit(None, addr, len, ZERO, 0)),
        MADV_KEEPONFORK => done(vm::inherit(None, addr, len, 0, ZERO)),
        MADV_REMOVE => Err(EINVAL),
        _ => Ok(0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protections() {
        assert_eq!(map_prot(0), 0);
        assert_eq!(map_prot(PROT_READ), map_flags::READ);
        assert_eq!(map_prot(PROT_WRITE), map_flags::READ | map_flags::WRITE);
        assert_eq!(map_prot(PROT_EXEC), map_flags::READ | map_flags::EXECUTE);
    }
}
