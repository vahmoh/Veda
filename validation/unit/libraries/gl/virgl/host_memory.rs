// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The memory the tests' transports share with their renderers.

/// Memory a transport of the host tests shares with its renderer: a raw
/// allocation, zeroed, which the renderer writes through pointers of its
/// own (which a `Box` or `Vec`, moved or borrowed after they were taken,
/// would no longer allow); freed when it goes.
pub(crate) struct HostMemory {
    ptr: core::ptr::NonNull<u8>,
    layout: core::alloc::Layout,
}

impl HostMemory {
    /// `len` bytes (16-byte aligned), or `None` if there is no memory.
    pub fn new(len: usize) -> Option<HostMemory> {
        let layout = core::alloc::Layout::from_size_align(len.max(1), 16).ok()?;
        // SAFETY: a layout of non-zero size.
        let ptr = core::ptr::NonNull::new(unsafe { alloc::alloc::alloc_zeroed(layout) })?;
        Some(HostMemory { ptr, layout })
    }

    /// Where it is (valid for reads and writes of `len()` bytes while it
    /// lives).
    pub fn ptr(&self) -> *mut u8 {
        self.ptr.as_ptr()
    }

    pub fn len(&self) -> usize {
        self.layout.size()
    }
}

// SAFETY: an allocation the memory owns, as a `Box` does its own: its
// owner (a transport, and the renderer through the pointers it took, while
// the transport has its calls in progress) uses it from one thread at a
// time, and shares no reference to it.
unsafe impl Send for HostMemory {}
// SAFETY: as for `Send`; `&HostMemory` gives only its address and size.
unsafe impl Sync for HostMemory {}

impl Drop for HostMemory {
    fn drop(&mut self) {
        // SAFETY: allocated in `new` with this layout, freed once.
        unsafe { alloc::alloc::dealloc(self.ptr.as_ptr(), self.layout) };
    }
}
