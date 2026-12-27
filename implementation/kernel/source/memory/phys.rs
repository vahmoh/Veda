// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Physical page frame allocator.
//!
//! A bitmap with one bit per 4 KiB frame (1 = in use) covering all RAM. A
//! rolling search hint makes single-frame allocation fast in the common case;
//! contiguous allocations (DMA buffers, large kernel objects) look for the
//! lowest run, a word of the bitmap at a time (`frames`).
//!
//! It also remembers where the RAM is that the kernel owns (free RAM, its
//! own image, the boot data, the loader's memory it takes back): physical
//! VMOs, which drivers map devices' memory with, may not reach it.
//!
//! Memory that user space asks for (its VMOs' pages, DMA buffers, the
//! kernel buffers that carry its data) leaves a reserve of frames free for
//! the kernel's own needs (its heap, page tables, stacks): a process that
//! takes all the memory it can is refused more, and a page fault it cannot
//! be given ends it, before the kernel itself runs short, which would
//! stop the system. The system's own processes ([`abi::memory_class`]) go
//! on meanwhile, with half of the reserve: a disk's driver that could not
//! send its answers, or a service that could not wait for its clients,
//! would fail everyone for the sake of the one that took it all.
//!
//! The frames of a large object that is gone are freed a step at a time
//! ([`super::freeing`]). Until then they are free memory to user space, in
//! what is reported and in what it is given: an allocation for it that
//! finds too few frames free frees some of those first. The kernel's own
//! allocations take what is free already: the reserve is there for them.
//!
//! So are the frames of discardable pages ([`super::discardable`]), which
//! are taken back next, the oldest first, for user space's allocations and
//! to keep the reserve whole for the kernel's. They leave few frames free,
//! and those apart from each other: where no run of free frames is long
//! enough, the pages that keep the lowest from being one are taken back,
//! whatever their age.

use bootinfo::{MemoryKind, MemoryRegion};
use kernel::memory::frames;

use super::{PAGE_SIZE, discardable, freeing, phys_to_virt};
use crate::synchronization::SpinLock;

struct Bitmap {
    words: &'static mut [u64],
    /// Of the frames in use, those with a discardable page: a bit for each
    /// frame, as in `words`.
    discardable: &'static mut [u64],
    frames: u64,
    free: u64,
    total_usable: u64,
    hint: usize,
}

static ALLOCATOR: SpinLock<Option<Bitmap>> = SpinLock::new(None);

/// The kernel's RAM, as ranges of physical addresses (adjacent regions
/// merged); past the last slot, the last range grows to cover the rest (more
/// is taken for RAM, never less).
static RAM: SpinLock<([(u64, u64); 64], usize)> = SpinLock::new(([(0, 0); 64], 0));

/// The kinds of the memory map's regions that are the kernel's RAM.
fn is_kernel_ram(kind: MemoryKind) -> bool {
    matches!(
        kind,
        MemoryKind::Usable
            | MemoryKind::LoaderReclaimable
            | MemoryKind::Kernel
            | MemoryKind::Initrd
            | MemoryKind::BootData
            | MemoryKind::FirmwareVariables
            | MemoryKind::FirmwareLeftovers
    )
}

/// Whether `[base, base + size)` reaches the kernel's RAM.
pub fn overlaps_ram(base: u64, size: u64) -> bool {
    let end = base.saturating_add(size);
    let ram = RAM.lock();
    ram.0[..ram.1].iter().any(|&(s, e)| base < e && s < end)
}

fn remember_ram(map: &[MemoryRegion]) {
    let mut regions: [(u64, u64); 256] = [(0, 0); 256];
    let mut n = 0;
    for r in map.iter().filter(|r| is_kernel_ram(r.kind)) {
        if n == regions.len() {
            // Even more regions: the last takes them in.
            regions[n - 1].1 = regions[n - 1].1.max(r.end());
            continue;
        }
        regions[n] = (r.base, r.end());
        n += 1;
    }
    regions[..n].sort_unstable();
    let mut ram = RAM.lock();
    let (slots, used) = &mut *ram;
    for &(s, e) in &regions[..n] {
        match *used {
            u if u > 0 && s <= slots[u - 1].1 => slots[u - 1].1 = slots[u - 1].1.max(e),
            u if u < slots.len() => {
                slots[u] = (s, e);
                *used += 1;
            }
            u => slots[u - 1].1 = slots[u - 1].1.max(e),
        }
    }
}

/// Physical memory below this address is never handed out: the
/// architecture's.
const LOW_RESERVED: u64 = crate::architecture::memory::RESERVED_BELOW;

impl Bitmap {
    fn set(&mut self, frame: u64, used: bool) {
        let (w, b) = ((frame / 64) as usize, frame % 64);
        let was = self.words[w] & (1 << b) != 0;
        if used && !was {
            self.words[w] |= 1 << b;
            self.free -= 1;
        } else if !used && was {
            self.words[w] &= !(1 << b);
            self.discardable[w] &= !(1 << b);
            self.free += 1;
        }
    }

    fn is_used(&self, frame: u64) -> bool {
        self.words[(frame / 64) as usize] & (1 << (frame % 64)) != 0
    }

    fn alloc_one(&mut self) -> Option<u64> {
        let n = self.words.len();
        for i in 0..n {
            let w = (self.hint + i) % n;
            if self.words[w] != u64::MAX {
                let bit = (!self.words[w]).trailing_zeros() as u64;
                let frame = w as u64 * 64 + bit;
                if frame >= self.frames {
                    continue;
                }
                self.set(frame, true);
                self.hint = w;
                return Some(frame);
            }
        }
        None
    }

    fn alloc_run(&mut self, count: u64, align: u64, max_frame: u64) -> Option<u64> {
        let start = frames::find_run(|w| self.words[w], count, align, self.frames.min(max_frame))?;
        for f in start..start + count {
            self.set(f, true);
        }
        Some(start)
    }

    /// The first frame of the lowest such run once the discardable pages in
    /// it are taken back.
    fn run_to_clear(&self, count: u64, align: u64, max_frame: u64) -> Option<u64> {
        let word = |w: usize| self.words[w] & !self.discardable[w];
        frames::find_run(word, count, align, self.frames.min(max_frame))
    }
}

/// Initialises the allocator from the boot memory map. Only `Usable` RAM is
/// made available now; boot-time regions are reclaimed later.
pub fn init(map: &[MemoryRegion]) {
    remember_ram(map);
    let top = map
        .iter()
        .filter(|r| {
            matches!(
                r.kind,
                MemoryKind::Usable
                    | MemoryKind::LoaderReclaimable
                    | MemoryKind::BootData
                    | MemoryKind::AcpiReclaimable
                    | MemoryKind::FirmwareLeftovers
            )
        })
        .map(|r| r.end())
        .max()
        .unwrap_or(0);
    let frames = top / PAGE_SIZE;
    let words = frames.div_ceil(64) as usize;
    let bytes = (2 * words * 8) as u64;

    // Place the two bitmaps in the first usable region large enough to hold
    // them.
    let region = map
        .iter()
        .find(|r| r.kind == MemoryKind::Usable && r.base >= LOW_RESERVED && r.pages * PAGE_SIZE >= bytes)
        .expect("no usable memory region can hold the frame bitmaps");
    let bitmap_phys = region.base;
    // SAFETY: the region is usable RAM, mapped by the direct map, and not yet
    // handed out to anyone.
    let bitmaps = unsafe { core::slice::from_raw_parts_mut(phys_to_virt(bitmap_phys) as *mut u64, 2 * words) };
    let (words, discardable) = bitmaps.split_at_mut(words);
    words.fill(u64::MAX);
    discardable.fill(0);

    let mut bm = Bitmap { words, discardable, frames, free: 0, total_usable: 0, hint: 0 };
    for r in map.iter().filter(|r| r.kind == MemoryKind::Usable) {
        for f in r.base / PAGE_SIZE..r.end() / PAGE_SIZE {
            if f * PAGE_SIZE >= LOW_RESERVED {
                bm.set(f, false);
                bm.total_usable += 1;
            }
        }
    }
    for f in bitmap_phys / PAGE_SIZE..(bitmap_phys + bytes).div_ceil(PAGE_SIZE) {
        bm.set(f, true);
    }
    *ALLOCATOR.lock() = Some(bm);
}

/// Returns boot-time memory of `kind` to the allocator: wiped, if a
/// password may be in it.
pub fn reclaim(map: &[MemoryRegion], kind: MemoryKind) -> u64 {
    if kind == MemoryKind::FirmwareLeftovers {
        for r in map.iter().filter(|r| r.kind == kind && r.end() > LOW_RESERVED) {
            let start = r.base.max(LOW_RESERVED);
            zero_frames(start, (r.end() - start) / PAGE_SIZE);
        }
    }
    let mut guard = ALLOCATOR.lock();
    let bm = guard.as_mut().expect("frame allocator not initialised");
    let mut n = 0;
    for r in map.iter().filter(|r| r.kind == kind) {
        for f in r.base / PAGE_SIZE..r.end() / PAGE_SIZE {
            if f * PAGE_SIZE >= LOW_RESERVED && f < bm.frames && bm.is_used(f) {
                bm.set(f, false);
                bm.total_usable += 1;
                n += 1;
            }
        }
    }
    n * PAGE_SIZE
}

impl Bitmap {
    /// Frames that allocations for user space leave free: 1/64 of RAM, at
    /// least 8 MiB and at most 64 MiB.
    fn reserve(&self) -> u64 {
        (self.total_usable / 64).clamp(2048, 16384)
    }

    /// Whether user space may still have `frames` more frames, of those
    /// that are free now.
    fn user_may_take(&self, frames: u64) -> bool {
        self.free.saturating_sub(frames) >= self.reserve()
    }

    /// Whether the system's own processes may, of what user space may not:
    /// they are given half of the reserve.
    fn system_may_take(&self, frames: u64) -> bool {
        self.free.saturating_sub(frames) >= self.reserve() / 2
    }

    /// The frames that are free, and those that would be if they were
    /// wanted: those that wait to be freed, and the discardable pages'.
    fn free_if_wanted(&self) -> u64 {
        self.free + freeing::waiting() + discardable::held()
    }

    /// Whether user space might have `frames` more frames, were all of those
    /// free.
    fn user_might_take(&self, frames: u64) -> bool {
        self.free_if_wanted().saturating_sub(frames) >= self.reserve()
    }

    /// Whether the system's own processes might.
    fn system_might_take(&self, frames: u64) -> bool {
        self.free_if_wanted().saturating_sub(frames) >= self.reserve() / 2
    }
}

/// Allocates one frame (contents undefined), for the kernel itself: its
/// heap may be asking, so nothing here touches that.
pub fn alloc() -> Option<u64> {
    {
        let mut guard = ALLOCATOR.lock();
        let bm = guard.as_mut()?;
        if bm.free > bm.reserve() || discardable::held() == 0 {
            return bm.alloc_one().map(|f| f * PAGE_SIZE);
        }
    }
    // The reserve stays whole while there are pages to take back.
    discardable::take_back(freeing::STEP as u64);
    ALLOCATOR.lock().as_mut()?.alloc_one().map(|f| f * PAGE_SIZE)
}

/// Frees some of the frames that are free if they are wanted, for user
/// space: `false` if there are none left.
fn free_some() -> bool {
    freeing::step() || discardable::take_back(freeing::STEP as u64)
}

/// Whether it is for one of the system's own processes that memory is
/// asked for: the calling one's.
fn for_the_system() -> bool {
    let thread = crate::scheduler::try_current();
    let process = thread.as_ref().and_then(|t| t.process.as_ref());
    process.is_some_and(|p| usize::from(p.memory_class()) == abi::memory_class::SYSTEM)
}

/// Whether the calling process may still have `bytes` of memory: false once
/// that would reach into the kernel's reserve (for one of the system's own,
/// into the half of it that is the kernel's alone). For memory taken on user
/// space's behalf from the kernel's heap (buffers for its data, the stacks
/// of its threads), which has no tier of its own. The heap takes frames that
/// are free already, so as many of those that wait or can be taken back are
/// freed first as it takes, if they are enough.
pub fn user_may_use(bytes: u64) -> bool {
    let frames = bytes.div_ceil(PAGE_SIZE);
    type Asked = fn(&Bitmap, u64) -> bool;
    let may_use = |may: Asked, might: Asked| {
        loop {
            let (may, might) = match ALLOCATOR.lock().as_ref() {
                Some(bm) => (may(bm, frames), might(bm, frames)),
                None => (false, false),
            };
            if may || !might || !free_some() {
                return may;
            }
        }
    };
    may_use(Bitmap::user_may_take, Bitmap::user_might_take)
        || for_the_system() && may_use(Bitmap::system_may_take, Bitmap::system_might_take)
}

/// Allocates one zero-filled frame for user space's memory (a VMO's page),
/// outside the kernel's reserve ([`alloc_user`]).
pub fn alloc_user_zeroed() -> Option<u64> {
    let frame = alloc_user()?;
    zero_frames(frame, 1);
    Some(frame)
}

/// Allocates one frame for user space's memory that its caller fills whole
/// (a copy of another frame), outside the kernel's reserve (for one of the
/// system's own processes, outside the half of it that is the kernel's
/// alone).
pub fn alloc_user() -> Option<u64> {
    loop {
        {
            let mut guard = ALLOCATOR.lock();
            let bm = guard.as_mut()?;
            if bm.user_may_take(1) {
                return Some(bm.alloc_one()? * PAGE_SIZE);
            }
        }
        // Too few frames are free: some that wait are freed, or discardable
        // pages are taken back.
        if !free_some() {
            break;
        }
    }
    if !for_the_system() {
        return None;
    }
    let mut guard = ALLOCATOR.lock();
    let bm = guard.as_mut().filter(|bm| bm.system_may_take(1))?;
    Some(bm.alloc_one()? * PAGE_SIZE)
}

/// `frame`, which was allocated for user space's memory, holds a
/// discardable page until it is freed.
pub fn mark_discardable(frame: u64) {
    if let Some(bm) = ALLOCATOR.lock().as_mut() {
        let f = frame / PAGE_SIZE;
        debug_assert!(bm.is_used(f));
        bm.discardable[(f / 64) as usize] |= 1 << (f % 64);
    }
}

/// How many frames the allocator covers: every frame of RAM is below
/// `frame_count() * PAGE_SIZE`.
pub fn frame_count() -> u64 {
    ALLOCATOR.lock().as_ref().map_or(0, |bm| bm.frames)
}

/// Allocates one zero-filled frame.
pub fn alloc_zeroed() -> Option<u64> {
    let p = alloc()?;
    zero_frames(p, 1);
    Some(p)
}

/// Allocates `count` physically contiguous, zeroed frames aligned to
/// `align` bytes, entirely below `max_addr`.
pub fn alloc_contiguous(count: u64, align: u64, max_addr: u64) -> Option<u64> {
    let f = contiguous(count, align, max_addr, For::Kernel)?;
    zero_frames(f, count);
    Some(f)
}

/// Allocates `count` physically contiguous frames (contents undefined)
/// aligned to `align` bytes for the kernel's heap: `None` where memory has
/// no such run, though more may be free ([`super::pieces`]).
pub fn alloc_run(count: u64, align: u64) -> Option<u64> {
    contiguous(count, align, u64::MAX, For::Heap)
}

/// Like [`alloc_contiguous`], for user space's memory (a DMA buffer):
/// outside the kernel's reserve.
pub fn alloc_user_contiguous(count: u64, align: u64, max_addr: u64) -> Option<u64> {
    let f = contiguous(count, align, max_addr, For::User)?;
    zero_frames(f, count);
    Some(f)
}

/// What contiguous frames are for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum For {
    /// The kernel's own tables, which nothing but a run will do for.
    Kernel,
    /// The kernel's heap, which can do with single frames.
    Heap,
    /// User space's memory, outside the kernel's reserve.
    User,
}

fn contiguous(count: u64, align: u64, max_addr: u64, purpose: For) -> Option<u64> {
    let user = purpose == For::User;
    let (align, limit) = ((align / PAGE_SIZE).max(1), max_addr / PAGE_SIZE);
    // How many of the oldest discardable pages go before the next search:
    // twice as many each time, so that the searches stay few.
    let mut oldest = freeing::STEP as u64;
    loop {
        let run = {
            let mut guard = ALLOCATOR.lock();
            let bm = guard.as_mut()?;
            let enough = !user || bm.user_may_take(count);
            if enough && let Some(f) = bm.alloc_run(count, align, limit) {
                return Some(f * PAGE_SIZE);
            }
            if user && !bm.user_might_take(count) {
                return None;
            }
            if enough { bm.run_to_clear(count, align, limit) } else { None }
        };
        // No such run, or too few frames, for user space: there may be once
        // some of the frames that wait are freed.
        if user && freeing::step() {
            continue;
        }
        // Then once discardable pages go: those in the way of a run, or the
        // oldest, with which goes what is kept of them, where that is in
        // the way of every run. The heap is not worth all of them.
        let taken = match run {
            Some(first) => discardable::take_run(first, count),
            None if purpose == For::Heap => false,
            None => {
                oldest *= 2;
                discardable::take_back(oldest / 2)
            }
        };
        if !taken {
            return None;
        }
    }
}

pub fn free(phys: u64) {
    free_contiguous(phys, 1);
}

pub fn free_contiguous(phys: u64, count: u64) {
    let mut guard = ALLOCATOR.lock();
    let bm = guard.as_mut().expect("frame allocator not initialised");
    for f in phys / PAGE_SIZE..phys / PAGE_SIZE + count {
        debug_assert!(bm.is_used(f), "double free of frame {:#x}", f * PAGE_SIZE);
        bm.set(f, false);
    }
}

/// Fills frames with zeroes through the direct map.
pub fn zero_frames(phys: u64, count: u64) {
    crate::architecture::memory::zero(phys_to_virt(phys), count * PAGE_SIZE);
}

/// (total usable bytes, free bytes): the frames that wait to be freed and
/// those of discardable pages are free.
pub fn stats() -> (u64, u64) {
    match ALLOCATOR.lock().as_ref() {
        Some(bm) => (bm.total_usable * PAGE_SIZE, bm.free_if_wanted() * PAGE_SIZE),
        None => (0, 0),
    }
}

/// Bytes of memory user space may still take: what is free, waits to be
/// freed or can be taken back, beyond the kernel's reserve, which no process
/// is given.
pub fn available_to_user() -> u64 {
    ALLOCATOR.lock().as_ref().map_or(0, |bm| bm.free_if_wanted().saturating_sub(bm.reserve()) * PAGE_SIZE)
}
