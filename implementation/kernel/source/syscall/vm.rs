// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Memory objects and address-space management.

use abi::{
    Error, PagerRequest, RawHandle, Rights, cache_policy, dma_flags, inherit_flags, map_flags, resource_kind, vmo_flags,
};

use super::{SysResult, current_process, get_pager, get_resource, get_vmo, handle, insert, ok, target_process};
use crate::capability::KObject;
use crate::memory::PAGE_SIZE;
use crate::memory::aspace::{Inherit, Perms, Placement};
use crate::memory::pager::Pager;
use crate::memory::paging::Cache;
use crate::memory::user;
use crate::memory::vmo::{self, Vmo, VmoKind};
use crate::synchronization::bkl;

const VMO_RIGHTS: Rights =
    Rights(Rights::BASIC.0 | Rights::READ.0 | Rights::WRITE.0 | Rights::MAP.0 | Rights::EXECUTE.0 | Rights::GET_INFO.0);

/// Discardable memory is read and written by calls, never mapped.
const DISCARDABLE_RIGHTS: Rights = Rights(Rights::BASIC.0 | Rights::READ.0 | Rights::WRITE.0);

/// A pager's memory is written by the pager alone.
const PAGED_RIGHTS: Rights = Rights(Rights::BASIC.0 | Rights::READ.0 | Rights::MAP.0 | Rights::EXECUTE.0);

/// A pager's handle never travels to another process: a call of the process
/// that supplies the memory must not wait for it, which is the one that
/// made the pager.
const PAGER_RIGHTS: Rights =
    Rights(Rights::DUPLICATE.0 | Rights::GET_INFO.0 | Rights::WAIT.0 | Rights::READ.0 | Rights::WRITE.0);

/// Bytes a long operation (committing, reading or writing a VMO) handles
/// between two moments it lets the other CPUs into the kernel
/// ([`bkl::relax`]).
const STEP: usize = 256 * 1024;

/// Does `step` for each [`STEP`] of `len` bytes, with how many come before
/// it and how many it has, and lets the other CPUs in between.
fn in_steps(len: usize, mut step: impl FnMut(usize, usize) -> Result<(), Error>) -> SysResult {
    let mut done = 0;
    while done < len {
        let n = (len - done).min(STEP);
        step(done, n)?;
        done += n;
        if done < len {
            bkl::relax();
        }
    }
    ok(len)
}

pub fn vmo_create(size: usize, flags: usize) -> SysResult {
    if flags == vmo_flags::DISCARDABLE {
        let vmo = Vmo::new_discardable(size as u64).ok_or(Error::InvalidArgs)?;
        return ok(insert(KObject::Vmo(vmo), DISCARDABLE_RIGHTS)? as usize);
    }
    if flags & !(vmo_flags::COMMIT | vmo_flags::WRITE_COMBINING) != 0 {
        return Err(Error::InvalidArgs);
    }
    let cache = if flags & vmo_flags::WRITE_COMBINING != 0 { Cache::WriteCombining } else { Cache::WriteBack };
    let vmo = Vmo::new_anonymous(size as u64, cache).ok_or(Error::InvalidArgs)?.made_by(&current_process()?.made);
    if flags & vmo_flags::COMMIT != 0 {
        // No other CPU can reach the new VMO: the lock may be let go between
        // steps.
        for off in (0..vmo.size()).step_by(4096) {
            vmo.page(off, true).ok_or(Error::NoMemory)?;
            if (off + 4096).is_multiple_of(STEP as u64) {
                bkl::relax();
            }
        }
    }
    ok(insert(KObject::Vmo(vmo), VMO_RIGHTS)? as usize)
}

pub fn vmo_read(raw: RawHandle, offset: usize, buf: usize, len: usize) -> SysResult {
    let vmo = get_vmo(raw, Rights::READ)?;
    let at = |done: usize| offset.checked_add(done).map(|at| at as u64).ok_or(Error::OutOfRange);
    // The VMO stays referenced, and each step's user memory is checked as
    // it is copied.
    if matches!(vmo.kind(), VmoKind::Paged { .. } | VmoKind::Discardable(_)) {
        return in_steps(len, |done, n| vmo.read_to_user(at(done)?, (buf + done) as u64, n));
    }
    let mut tmp = user::buffer(len.min(STEP))?;
    in_steps(len, |done, n| {
        if !vmo.read(at(done)?, &mut tmp[..n]) {
            return Err(Error::OutOfRange);
        }
        user::copy_to_user((buf + done) as u64, &tmp[..n])
    })
}

pub fn vmo_write(raw: RawHandle, offset: usize, buf: usize, len: usize) -> SysResult {
    let vmo = get_vmo(raw, Rights::WRITE)?;
    let at = |done: usize| offset.checked_add(done).map(|at| at as u64).ok_or(Error::OutOfRange);
    if matches!(vmo.kind(), VmoKind::Discardable(_)) {
        return in_steps(len, |done, n| vmo.write_from_user(at(done)?, (buf + done) as u64, n));
    }
    // A buffer for each step: a thread that waits for the pages of the next
    // (a pager's) holds none.
    in_steps(len, |done, n| {
        let data = user::read_vec((buf + done) as u64, n, STEP)?;
        if vmo.write(at(done)?, &data) { Ok(()) } else { Err(Error::OutOfRange) }
    })
}

pub fn vmo_get_size(raw: RawHandle) -> SysResult {
    ok(get_vmo(raw, Rights::NONE)?.size() as usize)
}

pub fn vmo_create_slice(raw: RawHandle, offset: usize, size: usize) -> SysResult {
    let h = handle(raw, Rights::DUPLICATE)?;
    let KObject::Vmo(vmo) = &h.object else { return Err(Error::WrongType) };
    let slice = vmo.slice(offset as u64, size as u64)?;
    ok(insert(KObject::Vmo(slice), h.rights)? as usize)
}

pub fn vmo_set_size(raw: RawHandle, size: usize) -> SysResult {
    if !get_vmo(raw, Rights::WRITE)?.grow(size as u64) {
        return Err(Error::InvalidArgs);
    }
    ok(0)
}

pub fn vmo_create_physical(res: RawHandle, paddr: usize, size: usize, cache: usize) -> SysResult {
    let r = get_resource(res, Rights::NONE)?;
    if size == 0 || !r.permits(resource_kind::MMIO, paddr as u64, size as u64) {
        return Err(Error::AccessDenied);
    }
    // Devices' and the firmware's memory, never the kernel's RAM, nor the
    // registers the kernel keeps for itself.
    if crate::memory::phys::overlaps_ram(paddr as u64, size as u64) {
        crate::kwarn!("vmo: refused a physical VMO over RAM ({:#x}, {} bytes)", paddr, size);
        return Err(Error::AccessDenied);
    }
    if crate::memory::kvirt::is_kernels(paddr as u64, size as u64) {
        crate::kwarn!("vmo: refused a physical VMO over the kernel's registers ({:#x}, {} bytes)", paddr, size);
        return Err(Error::AccessDenied);
    }
    let cache = match cache {
        cache_policy::WRITE_BACK => Cache::WriteBack,
        cache_policy::WRITE_COMBINING => Cache::WriteCombining,
        cache_policy::UNCACHED => Cache::Uncached,
        _ => return Err(Error::InvalidArgs),
    };
    // The pages the range touches (the root resource permits any range).
    let span = (size as u64)
        .checked_add(paddr as u64 & 0xFFF)
        .and_then(crate::memory::checked_page_align_up)
        .filter(|&span| span <= crate::memory::vmo::MAX_VMO_SIZE)
        .ok_or(Error::InvalidArgs)?;
    let vmo = Vmo::new_physical(paddr as u64, span, cache);
    let rights = Rights(Rights::BASIC.0 | Rights::READ.0 | Rights::WRITE.0 | Rights::MAP.0 | Rights::GET_INFO.0);
    ok(insert(KObject::Vmo(vmo), rights)? as usize)
}

pub fn vmo_create_contiguous(res: RawHandle, size: usize, flags: usize) -> SysResult {
    if flags & !(dma_flags::BELOW_4G | dma_flags::WRITE_COMBINING) != 0 {
        return Err(Error::InvalidArgs);
    }
    let r = get_resource(res, Rights::NONE)?;
    if !r.permits(resource_kind::DMA, 0, 0) && !r.permits(resource_kind::DMA, r.base, 0) {
        return Err(Error::AccessDenied);
    }
    let limit = if flags & dma_flags::BELOW_4G != 0 { 1 << 32 } else { u64::MAX };
    let cache = if flags & dma_flags::WRITE_COMBINING != 0 { Cache::WriteCombining } else { Cache::WriteBack };
    let vmo = Vmo::new_contiguous(size as u64, limit, cache).ok_or(Error::NoMemory)?.made_by(&current_process()?.made);
    ok(insert(KObject::Vmo(vmo), VMO_RIGHTS)? as usize)
}

pub fn vmo_phys_addr(raw: RawHandle, offset: usize) -> SysResult {
    let vmo = get_vmo(raw, Rights::NONE)?;
    ok(vmo.phys_addr(offset as u64).ok_or(Error::NotSupported)? as usize)
}

/// The most pages one `vmo_pages` call reports.
const MAX_PAGES: usize = 1 << 20;

pub fn vmo_pages(res: RawHandle, raw: RawHandle, offset: usize, count: usize, out: usize) -> SysResult {
    let r = get_resource(res, Rights::NONE)?;
    if !r.permits(resource_kind::DMA, 0, 0) && !r.permits(resource_kind::DMA, r.base, 0) {
        return Err(Error::AccessDenied);
    }
    // A device reads and writes them.
    let vmo = get_vmo(raw, Rights(Rights::READ.0 | Rights::WRITE.0))?;
    if !offset.is_multiple_of(4096) || count > MAX_PAGES {
        return Err(Error::InvalidArgs);
    }
    if matches!(vmo.kind(), VmoKind::Discardable(_)) {
        return Err(Error::NotSupported);
    }
    // A device will reach these pages by their addresses: they must never
    // move, nor be copied on write.
    vmo.pin();
    let mut chunk = alloc::vec::Vec::with_capacity(count.min(512));
    let mut done = 0;
    while done < count {
        chunk.clear();
        for i in done..count.min(done + 512) {
            let at = (offset as u64).checked_add(i as u64 * 4096).ok_or(Error::OutOfRange)?;
            if at >= vmo.size() {
                return Err(Error::OutOfRange);
            }
            chunk.push(vmo.page_for_write(at).ok_or(Error::NoMemory)?);
        }
        let bytes: alloc::vec::Vec<u8> = chunk.iter().flat_map(|a| a.to_le_bytes()).collect();
        user::copy_to_user((out + done * 8) as u64, &bytes)?;
        done += chunk.len();
        if done < count {
            bkl::relax();
        }
    }
    ok(count)
}

pub fn pager_create(res: RawHandle) -> SysResult {
    let r = get_resource(res, Rights::NONE)?;
    if !r.permits(resource_kind::PAGER, 0, 0) {
        return Err(Error::AccessDenied);
    }
    let pager = Pager::new(current_process()?.koid);
    ok(insert(KObject::Pager(pager), PAGER_RIGHTS)? as usize)
}

pub fn pager_create_vmo(raw: RawHandle, size: usize, key: u64) -> SysResult {
    let pager = get_pager(raw, Rights::WRITE)?;
    let size = vmo::checked_size(size as u64).ok_or(Error::InvalidArgs)?;
    let memory = pager.create_memory(key, size / PAGE_SIZE)?;
    let h = insert(KObject::Vmo(Vmo::new_paged(memory.clone())), PAGED_RIGHTS)?;
    pager.admit(&memory);
    ok(h as usize)
}

pub fn pager_open_vmo(raw: RawHandle, key: u64) -> SysResult {
    let memory = get_pager(raw, Rights::READ)?.memory(key).ok_or(Error::NotFound)?;
    ok(insert(KObject::Vmo(Vmo::new_paged(memory)), PAGED_RIGHTS)? as usize)
}

pub fn pager_take(raw: RawHandle, out: usize, max: usize) -> SysResult {
    let pager = get_pager(raw, Rights::READ)?;
    if max > abi::PAGER_TAKE_MAX {
        return Err(Error::InvalidArgs);
    }
    // Before any is taken, which a bad pointer would lose.
    let out = user::UserRange::writable(out as u64, max * size_of::<PagerRequest>())?;
    let requests = pager.take(max);
    // SAFETY: viewing plain data as bytes.
    let bytes =
        unsafe { core::slice::from_raw_parts(requests.as_ptr() as *const u8, size_of_val(requests.as_slice())) };
    out.write(0, bytes)?;
    ok(requests.len())
}

/// The pages from `offset` to `offset + len` of the memory of `key`, the
/// last of which may end the memory short of a whole page.
fn paged_range(pager: &Pager, key: u64, offset: usize, len: usize) -> Result<core::ops::Range<u64>, Error> {
    let memory = pager.memory(key).ok_or(Error::NotFound)?;
    let end = offset.checked_add(len).ok_or(Error::OutOfRange)? as u64;
    let pages = offset as u64 / PAGE_SIZE..end.div_ceil(PAGE_SIZE);
    if pages.end > memory.pages() {
        return Err(Error::OutOfRange);
    }
    let whole = end.is_multiple_of(PAGE_SIZE) || pages.end == memory.pages();
    if len == 0 || !whole || !(offset as u64).is_multiple_of(PAGE_SIZE) {
        return Err(Error::InvalidArgs);
    }
    Ok(pages)
}

pub fn pager_supply(raw: RawHandle, key: u64, offset: usize, buf: usize, len: usize) -> SysResult {
    let pager = get_pager(raw, Rights::WRITE)?;
    let first = paged_range(&pager, key, offset, len)?.start;
    in_steps(len, |done, n| {
        // The bytes first, whose pages may have to be waited for. The memory
        // is looked up for each step, which so does not keep it in use.
        let from = user::UserRange::readable((buf + done) as u64, n)?;
        let memory = pager.memory(key).ok_or(Error::NotFound)?;
        for at in (0..n).step_by(PAGE_SIZE as usize) {
            memory.supply(first + (done + at) as u64 / PAGE_SIZE, |page| {
                let (data, rest) = page.split_at_mut((n - at).min(PAGE_SIZE as usize));
                rest.fill(0);
                from.read(at, data)
            })?;
        }
        Ok(())
    })
}

pub fn pager_fail(raw: RawHandle, key: u64, offset: usize, len: usize) -> SysResult {
    let pager = get_pager(raw, Rights::WRITE)?;
    let mut pages = paged_range(&pager, key, offset, len)?;
    while let Some(next) = pager.memory(key).and_then(|memory| memory.fail(pages.clone())) {
        pages.start = next;
        bkl::relax();
    }
    ok(0)
}

pub fn pager_update(raw: RawHandle, key: u64, offset: usize, buf: usize, len: usize) -> SysResult {
    let pager = get_pager(raw, Rights::WRITE)?;
    // Looked up for each step, which so does not keep the memory in use.
    let memory = || pager.memory(key).ok_or(Error::NotFound);
    let end = offset.checked_add(len).ok_or(Error::OutOfRange)? as u64;
    if end > memory()?.pages() * PAGE_SIZE {
        return Err(Error::OutOfRange);
    }
    if buf != 0 {
        return in_steps(len, |done, n| {
            let from = user::UserRange::readable((buf + done) as u64, n)?;
            let at = (offset + done) as u64;
            memory()?.update(at..at + n as u64, usize::MAX, |skipped, bytes| from.read(skipped, bytes)).map(|_| ())
        });
    }
    let mut at = offset as u64;
    loop {
        let next = memory()?.update(at..end, STEP / PAGE_SIZE as usize, |_, bytes| {
            bytes.fill(0);
            Ok(())
        })?;
        let Some(next) = next else { return ok(len) };
        at = next;
        bkl::relax();
    }
}

/// Refuses new executable memory to a process that gave it up.
fn executable_allowed(perms: Perms) -> Result<(), Error> {
    if perms.exec { super::task::allowed(abi::restrict::NO_EXECUTE) } else { Ok(()) }
}

pub fn vm_map(proc: RawHandle, vmo: RawHandle, offset: usize, len: usize, addr: usize, flags: usize) -> SysResult {
    let p = target_process(proc)?;
    let perms = Perms::from_map_flags(flags);
    executable_allowed(perms)?;
    // Where the page tables cannot give an access without reading (no
    // write-only or execute-only pages), that access takes the READ right.
    let mut needed = Rights::MAP;
    if perms.effective().read {
        needed = needed | Rights::READ;
    }
    if perms.write {
        needed = needed | Rights::WRITE;
    }
    if perms.exec {
        needed = needed | Rights::EXECUTE;
    }
    let h = handle(vmo, needed)?;
    let KObject::Vmo(vmo) = h.object else { return Err(Error::WrongType) };
    // What vm_protect may later grant: no more than the handle allows.
    let readable = h.rights.contains(Rights::READ);
    let max = Perms {
        read: readable,
        write: readable && h.rights.contains(Rights::WRITE),
        exec: readable && h.rights.contains(Rights::EXECUTE),
    };
    // A fork's copy has the VMO itself only if the handle could have given
    // it to another process.
    let transferable = h.rights.contains(Rights::TRANSFER);
    let shared = flags & map_flags::SHARED != 0;
    if shared && !transferable {
        return Err(Error::AccessDenied);
    }
    let aspace = p.aspace().ok_or(Error::BadState)?;
    let at = aspace.map(
        vmo,
        offset as u64,
        len as u64,
        addr as u64,
        Placement::from_map_flags(flags),
        perms,
        max,
        Inherit::mapped(shared, transferable),
        flags & map_flags::COMMIT != 0,
    )?;
    ok(at as usize)
}

pub fn vm_allocate(proc: RawHandle, len: usize, addr: usize, flags: usize) -> SysResult {
    let p = target_process(proc)?;
    executable_allowed(Perms::from_map_flags(flags))?;
    let aspace = p.aspace().ok_or(Error::BadState)?;
    let at = aspace.allocate(
        len as u64,
        addr as u64,
        Placement::from_map_flags(flags),
        Perms::from_map_flags(flags),
        flags & map_flags::COMMIT != 0,
    )?;
    ok(at as usize)
}

pub fn vm_decommit(proc: RawHandle, addr: usize, len: usize) -> SysResult {
    let p = target_process(proc)?;
    p.aspace().ok_or(Error::BadState)?.decommit(addr as u64, len as u64)?;
    ok(0)
}

/// `vm_barrier()`: the processors running the caller's threads go through
/// a full memory barrier before it returns (see `abi::nr::VM_BARRIER`).
pub fn vm_barrier() -> SysResult {
    target_process(abi::INVALID_HANDLE)?.aspace().ok_or(Error::BadState)?.barrier();
    ok(0)
}

pub fn vm_unmap(proc: RawHandle, addr: usize, len: usize) -> SysResult {
    let p = target_process(proc)?;
    p.aspace().ok_or(Error::BadState)?.unmap(addr as u64, len as u64)?;
    ok(0)
}

pub fn vm_protect(proc: RawHandle, addr: usize, len: usize, flags: usize) -> SysResult {
    let p = target_process(proc)?;
    executable_allowed(Perms::from_map_flags(flags))?;
    p.aspace().ok_or(Error::BadState)?.protect(addr as u64, len as u64, Perms::from_map_flags(flags))?;
    ok(0)
}

/// `vm_inherit(process, addr, len, set, clear)`: what a process
/// `process_fork` makes has of a range (see `abi::nr::VM_INHERIT`).
pub fn vm_inherit(proc: RawHandle, addr: usize, len: usize, set: usize, clear: usize) -> SysResult {
    let known = inherit_flags::OMIT | inherit_flags::ZERO;
    if (set | clear) & !known != 0 || set & clear != 0 {
        return Err(Error::InvalidArgs);
    }
    let p = target_process(proc)?;
    p.aspace().ok_or(Error::BadState)?.inherit(addr as u64, len as u64, set, clear)?;
    ok(0)
}
