// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The heap's small and medium allocations: blocks of one region of memory,
//! which a TLSF (two-level segregated fit) allocator hands out.
//!
//! TLSF gives O(1) allocation and deallocation with low fragmentation:
//! free blocks are kept in 2D-indexed segregated lists (first level = power
//! of two, second level = 32 linear subdivisions), with bitmaps to find a
//! suitable non-empty list in constant time. Adjacent free blocks are merged
//! immediately using boundary information.
//!
//! The allocator manages one contiguous region that can grow at its end
//! (`Tlsf::grow`); it is not thread-safe by itself (wrap it in a lock).
//!
//! Block layout (all blocks 16-byte aligned):
//!
//! ```text
//! +-----------------+------------------+---------------------------------+
//! | prev_phys (8 B) | size|flags (8 B) | payload (size bytes)            |
//! +-----------------+------------------+---------------------------------+
//!                                       free blocks keep their free-list
//!                                       links in the first 16 payload bytes
//! ```
//!
//! The region ends with a zero-size "sentinel" block that is always in use,
//! so the last real block never needs a bounds check when merging.
//!
//! Free blocks know two more things about their memory, for the program
//! that owns it:
//!
//! * **Zeroed**: the payload past the free-list links is all zeros, as
//!   fresh memory from the system is (whoever [grows](Tlsf::grow) the region
//!   says whether it is) and as memory given back to the system reads
//!   afterwards. A [zeroed allocation](Tlsf::alloc_zeroed) clears only what
//!   is not known to be zero: nothing at all for fresh memory, whose pages
//!   the system then need not provide until they are used.
//! * **Idle**: the block has stayed free, and unchanged, since the last
//!   pass of [`Tlsf::release_idle`]. That pass offers the whole pages of
//!   blocks that are idle for a whole interval back to the system, so
//!   memory freed and soon reused (a buffer allocated again and again) is
//!   never given back and faulted in again.
//!
//! [`Tlsf::free`] checks, cheaply, that what it is given is a block in use
//! (catching double frees and most wild pointers) before it changes
//! anything, and [`Tlsf::check`] verifies every invariant, for tests.

use core::ptr::{null_mut, write_bytes};

const ALIGN: usize = 16;
const HEADER: usize = 16;
const MIN_PAYLOAD: usize = 16;
/// The free-list links at the start of a free block's payload.
const LINKS: usize = 16;
const SL_BITS: u32 = 5;
const SL_COUNT: usize = 1 << SL_BITS;
const FL_SHIFT: u32 = SL_BITS + 4; // sizes below 2^9 use first level 0, linearly
const FL_COUNT: usize = 40;
const SMALL_LIMIT: usize = 1 << FL_SHIFT;

/// The block is free (in a free list).
const FREE: usize = 1;
/// A free block whose payload past its links is all zeros.
const ZEROED: usize = 2;
/// A free block that has not changed since the last pass of
/// `release_idle`.
const IDLE: usize = 4;
/// The bits of `size_flags` that are flags (block sizes are multiples of
/// `ALIGN`).
const FLAGS: usize = ALIGN - 1;
const SIZE_MASK: usize = !FLAGS;

#[repr(C)]
struct Block {
    prev_phys: *mut Block,
    size_flags: usize,
    // Valid only while free:
    next_free: *mut Block,
    prev_free: *mut Block,
}

impl Block {
    #[inline]
    fn size(&self) -> usize {
        self.size_flags & SIZE_MASK
    }

    #[inline]
    fn is_free(&self) -> bool {
        self.size_flags & FREE != 0
    }

    #[inline]
    fn is_zeroed(&self) -> bool {
        self.size_flags & ZEROED != 0
    }

    #[inline]
    unsafe fn payload(b: *mut Block) -> *mut u8 {
        // SAFETY: the payload follows the header.
        unsafe { (b as *mut u8).add(HEADER) }
    }

    #[inline]
    unsafe fn next_phys(b: *mut Block) -> *mut Block {
        // SAFETY: blocks tile the region; the sentinel terminates it.
        unsafe { (b as *mut u8).add(HEADER + (*b).size()) as *mut Block }
    }
}

/// The address just past block `b` (its next block's), unless its size
/// overflows the address space.
///
/// # Safety
/// `b` must be a readable header.
#[inline]
unsafe fn end_of(b: *mut Block) -> Option<usize> {
    // SAFETY: per the caller.
    (b as usize).checked_add(HEADER)?.checked_add(unsafe { (*b).size() })
}

/// Maps a size to its (first level, second level) list.
#[inline]
fn mapping(size: usize) -> (usize, usize) {
    if size < SMALL_LIMIT {
        (0, size / (SMALL_LIMIT / SL_COUNT))
    } else {
        let fl = usize::BITS - 1 - size.leading_zeros();
        let sl = (size >> (fl - SL_BITS)) & (SL_COUNT - 1);
        ((fl - FL_SHIFT + 1) as usize, sl)
    }
}

/// Rounds `size` up so that any block in the selected list is big enough;
/// `None` if that overflows (no block can be that big).
#[inline]
fn round_for_search(size: usize) -> Option<usize> {
    if size >= SMALL_LIMIT {
        let fl = usize::BITS - 1 - size.leading_zeros();
        size.checked_add((1usize << (fl - SL_BITS)) - 1)
    } else {
        Some(size)
    }
}

/// A TLSF allocator over one region of memory.
pub struct Tlsf {
    fl_bitmap: u64,
    sl_bitmap: [u32; FL_COUNT],
    lists: [[*mut Block; SL_COUNT]; FL_COUNT],
    /// The first block of the managed region (null if empty).
    first: *mut Block,
    /// The sentinel block at the end of the managed region (null if empty).
    sentinel: *mut Block,
    /// Bytes handed out (payload sizes of used blocks).
    used: usize,
    /// Total bytes of region managed.
    total: usize,
}

// SAFETY: the raw pointers refer to memory owned by the allocator; callers
// serialise access with a lock.
unsafe impl Send for Tlsf {}

/// Error returned when no block can satisfy a request; the caller should
/// [`Tlsf::grow`] the region and retry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutOfMemory;

impl core::fmt::Display for OutOfMemory {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("no free block is large enough")
    }
}

/// Error returned by [`Tlsf::free`] for a pointer that is not an allocation
/// in use: one freed already, or one the allocator never handed out. Nothing
/// was changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidFree;

impl core::fmt::Display for InvalidFree {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("not an allocation in use (freed twice, or never allocated)")
    }
}

impl Default for Tlsf {
    fn default() -> Self {
        Self::new()
    }
}

impl Tlsf {
    /// An allocator with no memory yet ([`Tlsf::grow`] gives it some).
    pub const fn new() -> Tlsf {
        Tlsf {
            fl_bitmap: 0,
            sl_bitmap: [0; FL_COUNT],
            lists: [[null_mut(); SL_COUNT]; FL_COUNT],
            first: null_mut(),
            sentinel: null_mut(),
            used: 0,
            total: 0,
        }
    }

    /// Bytes handed out: the payload sizes of the blocks in use.
    pub fn used_bytes(&self) -> usize {
        self.used
    }

    /// Bytes of memory managed (what [`Tlsf::grow`] was given).
    pub fn total_bytes(&self) -> usize {
        self.total
    }

    unsafe fn insert(&mut self, b: *mut Block) {
        // SAFETY: `b` is a valid free block not in any list.
        unsafe {
            let (fl, sl) = mapping((*b).size());
            let head = self.lists[fl][sl];
            (*b).next_free = head;
            (*b).prev_free = null_mut();
            if !head.is_null() {
                (*head).prev_free = b;
            }
            self.lists[fl][sl] = b;
            self.fl_bitmap |= 1 << fl;
            self.sl_bitmap[fl] |= 1 << sl;
        }
    }

    unsafe fn remove(&mut self, b: *mut Block) {
        // SAFETY: `b` is a valid free block in the list for its size.
        unsafe {
            let (fl, sl) = mapping((*b).size());
            let (prev, next) = ((*b).prev_free, (*b).next_free);
            if !next.is_null() {
                (*next).prev_free = prev;
            }
            if prev.is_null() {
                self.lists[fl][sl] = next;
                if next.is_null() {
                    self.sl_bitmap[fl] &= !(1 << sl);
                    if self.sl_bitmap[fl] == 0 {
                        self.fl_bitmap &= !(1 << fl);
                    }
                }
            } else {
                (*prev).next_free = next;
            }
        }
    }

    /// Finds a free block of at least `size` bytes and removes it from its list.
    fn find(&mut self, size: usize) -> Option<*mut Block> {
        if let Some(b) = round_for_search(size).and_then(|rounded| self.find_good_fit(rounded)) {
            return Some(b);
        }
        // The rounded search skips the list `size` itself maps to, which may
        // still hold a block that is large enough: scan it (first fit).
        let (fl, sl) = mapping(size);
        if fl >= FL_COUNT {
            return None;
        }
        let mut b = self.lists[fl][sl];
        while !b.is_null() {
            // SAFETY: list entries are valid free blocks.
            unsafe {
                if (*b).size() >= size {
                    self.remove(b);
                    return Some(b);
                }
                b = (*b).next_free;
            }
        }
        None
    }

    /// Constant-time search for a block of at least `rounded` bytes, a size
    /// [`round_for_search`] made: any block in the list it maps to fits.
    fn find_good_fit(&mut self, rounded: usize) -> Option<*mut Block> {
        let (mut fl, sl) = mapping(rounded);
        if fl >= FL_COUNT {
            return None;
        }
        let mut sl_map = self.sl_bitmap[fl] & (!0u32 << sl);
        if sl_map == 0 {
            let fl_map = self.fl_bitmap & (!0u64).checked_shl(fl as u32 + 1).unwrap_or(0);
            if fl_map == 0 {
                return None;
            }
            fl = fl_map.trailing_zeros() as usize;
            sl_map = self.sl_bitmap[fl];
        }
        let sl = sl_map.trailing_zeros() as usize;
        let b = self.lists[fl][sl];
        // SAFETY: bitmaps only mark non-empty lists.
        unsafe { self.remove(b) };
        Some(b)
    }

    /// Cuts the end off the block `b` (in use, in no list) so that it keeps
    /// `size` bytes, if the rest can be a block of its own, which becomes
    /// free: zeroed if `zeroed` (its payload was part of a zeroed one's).
    unsafe fn split(&mut self, b: *mut Block, size: usize, zeroed: bool) {
        // SAFETY: `b` is a valid block not in any free list.
        unsafe {
            let total = (*b).size();
            if total >= size + HEADER + MIN_PAYLOAD {
                let rest = (Block::payload(b)).add(size) as *mut Block;
                (*rest).prev_phys = b;
                (*rest).size_flags = (total - size - HEADER) | FREE | if zeroed { ZEROED } else { 0 };
                (*b).size_flags = size | ((*b).size_flags & FLAGS);
                let after = Block::next_phys(rest);
                (*after).prev_phys = rest;
                self.merge_and_insert(rest);
            }
        }
    }

    /// Merges a free block (in no list, not idle) with free physical
    /// neighbours and inserts it. The result is zeroed if every part was:
    /// the headers and links that end up inside its payload are cleared.
    unsafe fn merge_and_insert(&mut self, mut b: *mut Block) {
        // SAFETY: neighbours are valid blocks (the sentinel bounds the end),
        // and the bytes cleared are headers and links that become payload.
        unsafe {
            let mut zeroed = (*b).is_zeroed();
            let next = Block::next_phys(b);
            if (*next).is_free() {
                self.remove(next);
                zeroed &= (*next).is_zeroed();
                (*b).size_flags = ((*b).size() + HEADER + (*next).size()) | FREE;
                (*Block::next_phys(b)).prev_phys = b;
                if zeroed {
                    write_bytes(next as *mut u8, 0, HEADER + LINKS);
                }
            }
            let prev = (*b).prev_phys;
            if !prev.is_null() && (*prev).is_free() {
                self.remove(prev);
                zeroed &= (*prev).is_zeroed();
                (*prev).size_flags = ((*prev).size() + HEADER + (*b).size()) | FREE;
                (*Block::next_phys(prev)).prev_phys = prev;
                if zeroed {
                    write_bytes(b as *mut u8, 0, HEADER + LINKS);
                }
                b = prev;
            }
            (*b).size_flags = (*b).size() | FREE | if zeroed { ZEROED } else { 0 };
            self.insert(b);
        }
    }

    /// Adds `[start, start + len)` to the region. The first call establishes
    /// the region; later calls must pass memory that starts exactly where the
    /// previous region ended (`end_of_region`). `zeroed`: the memory reads
    /// as zeros (fresh pages from the system), so zeroed allocations from
    /// it need not clear it.
    ///
    /// # Safety
    /// The memory must be valid, writable and unused for the allocator's
    /// life, and all zeros if `zeroed`.
    pub unsafe fn grow(&mut self, start: *mut u8, len: usize, zeroed: bool) {
        let start_addr = start as usize;
        assert!(start_addr.is_multiple_of(ALIGN) && len >= 2 * HEADER + MIN_PAYLOAD && len.is_multiple_of(ALIGN));
        let zeroed = if zeroed { ZEROED } else { 0 };
        // SAFETY: the caller hands us exclusive memory.
        unsafe {
            let block = if self.sentinel.is_null() {
                let b = start as *mut Block;
                (*b).prev_phys = null_mut();
                (*b).size_flags = (len - 2 * HEADER) | FREE | zeroed;
                self.first = b;
                b
            } else {
                // The old sentinel becomes the header of the new free block,
                // whose payload is all new memory.
                assert_eq!(self.sentinel as usize + HEADER, start_addr, "TLSF regions must be contiguous");
                let b = self.sentinel;
                (*b).size_flags = (len - HEADER) | FREE | zeroed;
                b
            };
            let sentinel = Block::next_phys(block);
            (*sentinel).prev_phys = block;
            (*sentinel).size_flags = 0; // used, size 0
            self.sentinel = sentinel;
            self.total += len;
            self.merge_and_insert(block);
        }
    }

    /// Address just past the end of the managed region.
    pub fn end_of_region(&self) -> *mut u8 {
        if self.sentinel.is_null() { null_mut() } else { (self.sentinel as usize + HEADER) as *mut u8 }
    }

    /// Allocates `size` bytes aligned to `align` (a power of two).
    pub fn alloc(&mut self, size: usize, align: usize) -> Result<*mut u8, OutOfMemory> {
        self.allocate(size, align, false)
    }

    /// Allocates `size` bytes aligned to `align` (a power of two), all
    /// zeros. Only what is not known to be zero is cleared (see the
    /// module's documentation).
    pub fn alloc_zeroed(&mut self, size: usize, align: usize) -> Result<*mut u8, OutOfMemory> {
        self.allocate(size, align, true)
    }

    fn allocate(&mut self, size: usize, align: usize, zero: bool) -> Result<*mut u8, OutOfMemory> {
        if !align.is_power_of_two() {
            return Err(OutOfMemory);
        }
        let asked = size;
        let size = size.max(MIN_PAYLOAD).checked_next_multiple_of(ALIGN).ok_or(OutOfMemory)?;
        if align <= ALIGN {
            let b = self.find(size).ok_or(OutOfMemory)?;
            // SAFETY: `b` is a free block of at least `size` bytes, taken
            // out of its list.
            unsafe {
                let zeroed = (*b).is_zeroed();
                (*b).size_flags = (*b).size();
                self.split(b, size, zeroed);
                self.used += (*b).size();
                let p = Block::payload(b);
                if zero {
                    // A zeroed block's payload is zero but for its links.
                    write_bytes(p, 0, if zeroed { LINKS.min(asked) } else { asked });
                }
                return Ok(p);
            }
        }
        // Over-allocate so an aligned payload with room for a leading free
        // block fits inside.
        let padded = size.checked_add(align).and_then(|s| s.checked_add(HEADER + MIN_PAYLOAD)).ok_or(OutOfMemory)?;
        let b = self.find(padded).ok_or(OutOfMemory)?;
        // SAFETY: as above; all pointers stay inside `b`, which `padded`
        // leaves room for.
        unsafe {
            let zeroed = (*b).is_zeroed();
            let payload = Block::payload(b) as usize;
            let mut aligned = payload.next_multiple_of(align);
            if aligned != payload && aligned - payload < HEADER + MIN_PAYLOAD {
                aligned += align;
            }
            // Bytes at the start of the payload to clear for a zeroed
            // allocation.
            let mut dirty = asked;
            let blk = if aligned != payload {
                // Carve the leading gap into its own free block (still
                // zeroed if `b` was: nothing past its links changed).
                let gap = aligned - payload; // >= HEADER + MIN_PAYLOAD
                let nb = (aligned - HEADER) as *mut Block;
                (*nb).prev_phys = b;
                (*nb).size_flags = (*b).size() - gap;
                (*b).size_flags = (gap - HEADER) | FREE | if zeroed { ZEROED } else { 0 };
                (*Block::next_phys(nb)).prev_phys = nb;
                self.insert(b);
                // The new block's payload was past `b`'s links.
                if zeroed {
                    dirty = 0;
                }
                nb
            } else {
                (*b).size_flags = (*b).size();
                if zeroed {
                    dirty = LINKS.min(asked);
                }
                b
            };
            self.split(blk, size, zeroed);
            self.used += (*blk).size();
            let p = Block::payload(blk);
            if zero {
                write_bytes(p, 0, dirty);
            }
            Ok(p)
        }
    }

    /// The block in use whose payload is at `p`, if `p` is one: checked
    /// without reading outside the region, by the block's flags and its
    /// neighbours' links. This catches a double free (the block is free, or
    /// was, and kept its header) and most wild pointers.
    fn used_block(&self, p: *mut u8) -> Option<*mut Block> {
        let addr = p as usize;
        if self.first.is_null() || addr < self.first as usize + HEADER {
            return None;
        }
        let b = (addr - HEADER) as *mut Block;
        // SAFETY: `is_block` reads nothing outside the region; then `b` is a
        // block's header.
        unsafe { (self.is_block(b) && (*b).size_flags & FLAGS == 0).then_some(b) }
    }

    /// Frees a pointer returned by [`Tlsf::alloc`] or [`Tlsf::alloc_zeroed`].
    /// A pointer that is not an allocation in use (freed already, or never
    /// allocated) is refused before anything changes.
    ///
    /// # Safety
    /// `p` must come from this allocator; a pointer into the region that it
    /// did not hand out may pass the checks.
    pub unsafe fn free(&mut self, p: *mut u8) -> Result<(), InvalidFree> {
        let b = self.used_block(p).ok_or(InvalidFree)?;
        // SAFETY: `b` is a block in use.
        unsafe {
            self.used -= (*b).size();
            (*b).size_flags = (*b).size() | FREE;
            self.merge_and_insert(b);
        }
        Ok(())
    }

    /// Attempts to resize an allocation in place. Returns `true` on success,
    /// `false` if it cannot (or `p` is not an allocation in use).
    ///
    /// # Safety
    /// `p` must be a live allocation from this allocator.
    pub unsafe fn resize_in_place(&mut self, p: *mut u8, new_size: usize) -> bool {
        let Some(new_size) = new_size.max(MIN_PAYLOAD).checked_next_multiple_of(ALIGN) else { return false };
        let Some(b) = self.used_block(p) else { return false };
        // SAFETY: `b` is a block in use; its neighbours are valid blocks.
        unsafe {
            let cur = (*b).size();
            if new_size <= cur {
                self.used -= cur;
                self.split(b, new_size, false);
                self.used += (*b).size();
                return true;
            }
            let next = Block::next_phys(b);
            if (*next).is_free() && cur + HEADER + (*next).size() >= new_size {
                self.remove(next);
                self.used -= cur;
                (*b).size_flags = cur + HEADER + (*next).size();
                (*Block::next_phys(b)).prev_phys = b;
                self.split(b, new_size, false);
                self.used += (*b).size();
                return true;
            }
            false
        }
    }

    /// Usable size of an allocation.
    ///
    /// # Safety
    /// `p` must be a live allocation from this allocator.
    pub unsafe fn usable_size(p: *mut u8) -> usize {
        // SAFETY: guaranteed by the caller.
        unsafe { (*(p.sub(HEADER) as *mut Block)).size() }
    }

    /// Offers back the memory of free blocks of at least `min` bytes that
    /// have stayed free, unchanged, since the previous call: a block is
    /// marked idle by one call and offered by the next if nothing touched it
    /// in between. `release(start, len)` is given the `granule`-aligned part
    /// (a power of two: a page) of such a block's payload past its links;
    /// when it returns `true` the memory reads as zeros from then on (the
    /// system took its pages back), so the rest of the payload is cleared
    /// too and the block becomes zeroed: it is neither offered again nor
    /// cleared by a zeroed allocation.
    pub fn release_idle(&mut self, granule: usize, min: usize, mut release: impl FnMut(*mut u8, usize) -> bool) {
        let (first_fl, _) = mapping(min);
        for fl in first_fl..FL_COUNT {
            if self.fl_bitmap & (1 << fl) == 0 {
                continue;
            }
            for sl in 0..SL_COUNT {
                let mut b = self.lists[fl][sl];
                while !b.is_null() {
                    // SAFETY: list entries are valid free blocks; only their
                    // flags and unused payload change here.
                    unsafe {
                        let next = (*b).next_free;
                        let (size, flags) = ((*b).size(), (*b).size_flags);
                        if size >= min && flags & ZEROED == 0 {
                            if flags & IDLE == 0 {
                                (*b).size_flags |= IDLE;
                            } else {
                                let start = Block::payload(b) as usize + LINKS;
                                let end = Block::payload(b) as usize + size;
                                let (from, to) = (start.next_multiple_of(granule), end & !(granule - 1));
                                if from < to && release(from as *mut u8, to - from) {
                                    write_bytes(start as *mut u8, 0, from - start);
                                    write_bytes(to as *mut u8, 0, end - to);
                                    (*b).size_flags = size | FREE | ZEROED;
                                }
                            }
                        }
                        b = next;
                    }
                }
            }
        }
    }

    /// Whether `b` is the start of a block of the region: inside it, and
    /// linked with its physical neighbours both ways. Reads nothing outside
    /// the region, whatever `b` is.
    ///
    /// # Safety
    /// The region must be set up.
    unsafe fn is_block(&self, b: *mut Block) -> bool {
        if !self.is_inside(b) {
            return false;
        }
        // SAFETY: `b` is inside the region, and so is every header read
        // below, checked before it is read.
        unsafe {
            let Some(next) = end_of(b) else { return false };
            if next > self.sentinel as usize || (*(next as *mut Block)).prev_phys != b {
                return false;
            }
            let prev = (*b).prev_phys;
            if prev.is_null() {
                return b == self.first;
            }
            (prev as usize) < b as usize && self.is_inside(prev) && end_of(prev) == Some(b as usize)
        }
    }

    /// Whether `b` is inside the region, before the sentinel, and 16-byte
    /// aligned: where a header can be read.
    fn is_inside(&self, b: *mut Block) -> bool {
        let at = b as usize;
        at.is_multiple_of(ALIGN) && at >= self.first as usize && at < self.sentinel as usize
    }

    /// Checks every invariant, for tests and debugging: the blocks tile the
    /// region with consistent links and no two free ones adjacent; the used
    /// and total counts; every free block in the list its size maps to, and
    /// nothing else in the lists; the bitmaps marking exactly the lists that
    /// hold blocks; and zeroed blocks reading as zeros (so this reads every
    /// byte of them).
    pub fn check(&self) -> Result<(), &'static str> {
        if self.sentinel.is_null() {
            let empty = self.first.is_null()
                && self.used == 0
                && self.total == 0
                && self.fl_bitmap == 0
                && self.sl_bitmap.iter().all(|&m| m == 0)
                && self.lists.iter().flatten().all(|b| b.is_null());
            return if empty { Ok(()) } else { Err("an empty allocator has state") };
        }
        let (mut used, mut bytes, mut free_blocks) = (0usize, 0usize, 0usize);
        // SAFETY: a read-only walk; every header read is checked to be in
        // the region first.
        unsafe {
            let mut prev: *mut Block = null_mut();
            let mut b = self.first;
            let mut prev_free = false;
            while b != self.sentinel {
                if !self.is_inside(b) {
                    return Err("the blocks run past the sentinel");
                }
                if (*b).prev_phys != prev {
                    return Err("prev_phys does not lead back to the previous block");
                }
                let (size, flags) = ((*b).size(), (*b).size_flags & FLAGS);
                let end = end_of(b).filter(|&e| e <= self.sentinel as usize).ok_or("a block runs past the sentinel")?;
                if size < MIN_PAYLOAD {
                    return Err("a block smaller than the smallest payload");
                }
                if flags & !(FREE | ZEROED | IDLE) != 0 {
                    return Err("a block with unknown flags");
                }
                if flags & FREE != 0 {
                    if prev_free {
                        return Err("two adjacent free blocks");
                    }
                    free_blocks += 1;
                    if flags & ZEROED != 0 {
                        let payload = core::slice::from_raw_parts(Block::payload(b), size);
                        if payload[LINKS..].iter().any(|&x| x != 0) {
                            return Err("a zeroed block holds something other than zeros");
                        }
                    }
                } else {
                    if flags != 0 {
                        return Err("a block in use has flags");
                    }
                    used += size;
                }
                bytes += HEADER + size;
                prev_free = flags & FREE != 0;
                prev = b;
                b = end as *mut Block;
            }
            if (*self.sentinel).prev_phys != prev || (*self.sentinel).size_flags != 0 {
                return Err("the sentinel is not the last block, in use and empty");
            }
            bytes += HEADER;
        }
        if used != self.used {
            return Err("the bytes in use do not add up");
        }
        if bytes != self.total {
            return Err("the blocks do not cover the region");
        }
        if self.fl_bitmap >> FL_COUNT != 0 {
            return Err("the first-level bitmap marks lists that do not exist");
        }
        let mut listed = 0usize;
        for fl in 0..FL_COUNT {
            if (self.sl_bitmap[fl] != 0) != (self.fl_bitmap & (1 << fl) != 0) {
                return Err("the first-level bitmap does not match the second level");
            }
            for sl in 0..SL_COUNT {
                let head = self.lists[fl][sl];
                if head.is_null() != (self.sl_bitmap[fl] & (1 << sl) == 0) {
                    return Err("the second-level bitmap does not match the lists");
                }
                let mut prev: *mut Block = null_mut();
                let mut b = head;
                while !b.is_null() {
                    if listed == free_blocks {
                        return Err("the free lists hold more than the free blocks");
                    }
                    // SAFETY: `is_block` reads only inside the region; the
                    // header is read once it holds.
                    unsafe {
                        if !self.is_block(b) || !(*b).is_free() {
                            return Err("a free list holds something other than a free block");
                        }
                        if mapping((*b).size()) != (fl, sl) {
                            return Err("a free block is in the wrong list");
                        }
                        if (*b).prev_free != prev {
                            return Err("a free list's back link is wrong");
                        }
                        prev = b;
                        b = (*b).next_free;
                    }
                    listed += 1;
                }
            }
        }
        if listed != free_blocks {
            return Err("a free block is missing from the free lists");
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../../../../validation/unit/libraries/runtime/heap/blocks/tests.rs"]
mod tests;
