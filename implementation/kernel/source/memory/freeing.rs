// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Frames that wait to be freed: the pages of a large memory object that
//! is gone.
//!
//! Freeing a frame is quick, but a virtual machine's memory is hundreds of
//! thousands of them, and the kernel runs under one lock
//! ([`crate::synchronization::bkl`]): freed in one go as the object goes,
//! they keep every other CPU out of the kernel for tenths of a second,
//! in which no key is read and no picture drawn. So the frames of a large
//! object wait here instead, and are freed a step at a time:
//!
//! - by idle CPUs ([`crate::scheduler::idle_loop`]), which let the others
//!   into the kernel, and take their own interrupts, between two steps;
//! - with each timer interrupt ([`crate::scheduler::timer_interrupt`]), a
//!   step, so that they go even while no CPU is idle;
//! - by whoever needs memory before they are done: an allocation for user
//!   space that finds too little free takes a step itself, then looks again
//!   ([`super::phys`]).
//!
//! Meanwhile they count as free memory ([`super::phys::stats`]), which they
//! are to every process: one that ends has given its memory back by the
//! time it is seen to have terminated, as before.
//!
//! Only frames that are one VMO's alone wait here. Those a copied process
//! may share ([`super::cow`]) are looked up one by one as they go, which an
//! allocation cannot do: the table that counts them allocates as well.
//!
//! The pages of a large discardable object ([`super::discardable`]) that is
//! gone go in the same steps. They count as free memory all along, but no
//! one will read them again: they go before those that are of use.

use alloc::collections::{BTreeMap, VecDeque, btree_map};
use alloc::sync::Arc;
use core::sync::atomic::{AtomicU64, Ordering};

use kernel::memory::frames::discardable::Object;

use super::{discardable, phys};
use crate::synchronization::SpinLock;

/// The frames freed in a step (1 MiB of memory): what a CPU frees before
/// the others are let into the kernel, some tens of microseconds. An object
/// of no more frames is freed as it goes.
pub const STEP: usize = 256;

/// What is left of an object that is gone.
enum Rest {
    /// Its pages (page index -> frame), counted in [`WAITING`].
    Pages(btree_map::IntoIter<u64, u64>),
    /// Its discardable pages, counted with the others
    /// ([`discardable::held`]).
    Discardable(Arc<Object>),
}

impl Rest {
    /// Frees up to [`STEP`] of its frames: `true` once none is left.
    fn step(&mut self) -> bool {
        match self {
            Rest::Pages(pages) => {
                let mut freed = 0;
                for (_, frame) in pages.by_ref().take(STEP) {
                    phys::free(frame);
                    freed += 1;
                }
                WAITING.fetch_sub(freed, Ordering::Relaxed);
                pages.len() == 0
            }
            Rest::Discardable(object) => discardable::clear(object),
        }
    }

    /// Frees a step of it, and queues the rest.
    fn free(mut self) {
        if self.step() {
            return;
        }
        let mut queue = QUEUE.lock();
        if queue.try_reserve(1).is_ok() {
            queue.push_back(self);
            drop(queue);
            crate::scheduler::wake_idle();
            return;
        }
        drop(queue);
        // With no memory for its place in the queue, it goes at once.
        while !self.step() {}
    }
}

/// What is left of the objects that are gone, the oldest first.
static QUEUE: SpinLock<VecDeque<Rest>> = SpinLock::new(VecDeque::new());
/// How many frames wait.
static WAITING: AtomicU64 = AtomicU64::new(0);

/// Frees the frames of `pages` (page index -> frame), which no other VMO
/// holds: at once if they are few, a step at a time otherwise ([`step`]).
pub fn free(pages: BTreeMap<u64, u64>) {
    WAITING.fetch_add(pages.len() as u64, Ordering::Relaxed);
    Rest::Pages(pages.into_iter()).free();
}

/// Takes back the discardable pages of `object`, which is gone, in the same
/// way.
pub fn free_discardable(object: Arc<Object>) {
    Rest::Discardable(object).free();
}

/// How many frames wait to be freed.
pub fn waiting() -> u64 {
    WAITING.load(Ordering::Relaxed)
}

/// Frees up to [`STEP`] of the frames that wait: false if none did. With
/// the BKL held, as everything that allocates or frees.
pub fn step() -> bool {
    let mut queue = QUEUE.lock();
    let Some(rest) = queue.front_mut() else { return false };
    if rest.step() {
        queue.pop_front();
    }
    true
}
