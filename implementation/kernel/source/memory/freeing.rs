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

use alloc::collections::{BTreeMap, VecDeque, btree_map};
use core::sync::atomic::{AtomicU64, Ordering};

use super::phys;
use crate::synchronization::SpinLock;

/// The frames freed in a step (1 MiB of memory): what a CPU frees before
/// the others are let into the kernel, some tens of microseconds. An object
/// of no more frames is freed as it goes.
pub const STEP: usize = 256;

/// The pages of the objects that are gone, the oldest first.
static QUEUE: SpinLock<VecDeque<btree_map::IntoIter<u64, u64>>> = SpinLock::new(VecDeque::new());
/// How many frames wait.
static WAITING: AtomicU64 = AtomicU64::new(0);

/// Frees the frames of `pages` (page index -> frame), which no other VMO
/// holds: at once if they are few, a step at a time otherwise ([`step`]).
pub fn free(pages: BTreeMap<u64, u64>) {
    if pages.len() > STEP {
        let mut queue = QUEUE.lock();
        // With no memory for their place in the queue, they go at once.
        if queue.try_reserve(1).is_ok() {
            WAITING.fetch_add(pages.len() as u64, Ordering::Relaxed);
            queue.push_back(pages.into_iter());
            drop(queue);
            crate::scheduler::wake_idle();
            return;
        }
    }
    for (_, frame) in pages {
        phys::free(frame);
    }
}

/// How many frames wait to be freed.
pub fn waiting() -> u64 {
    WAITING.load(Ordering::Relaxed)
}

/// Frees up to [`STEP`] of the frames that wait: false if none did. With
/// the BKL held, as everything that allocates or frees.
pub fn step() -> bool {
    let mut queue = QUEUE.lock();
    let Some(pages) = queue.front_mut() else { return false };
    let mut freed = 0;
    for (_, frame) in pages.by_ref().take(STEP) {
        phys::free(frame);
        freed += 1;
    }
    if pages.len() == 0 {
        queue.pop_front();
    }
    WAITING.fetch_sub(freed, Ordering::Relaxed);
    true
}
