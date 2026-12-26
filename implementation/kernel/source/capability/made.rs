// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What a process made that is still there: its memory objects, and its
//! messages that no one has read.
//!
//! A process can hand all it makes on to others, which may keep it or never
//! read the message it waits in: its handles do not say what it makes the
//! system keep. So each of these is counted with the object itself, in the
//! books of the process that made it, from when it is made until it is
//! gone, wherever it goes meanwhile (the process may end before it: the
//! books last as long as what is in them). `object_info` says what they
//! come to ([`MadeInfo`]). The monitor of the drivers' virtual machine
//! holds its guest to a budget by them.

use alloc::sync::Arc;
use core::sync::atomic::{AtomicU64, Ordering};

use abi::MadeInfo;

use super::KObject;
use super::handle::Handle;

/// What the kernel keeps for a message besides its bytes, about.
const MESSAGE_BYTES: u64 = 256;
/// What it keeps for a handle in a message, with the object that the handle
/// may be the last to, about (a channel; not what is queued on that, which
/// is counted by itself).
const HANDLE_BYTES: u64 = 512;

/// The books of one process.
#[derive(Default)]
pub struct Made {
    memory: AtomicU64,
    messages: AtomicU64,
    carried: AtomicU64,
}

impl Made {
    /// What they come to.
    pub fn info(&self) -> MadeInfo {
        MadeInfo {
            memory: self.memory.load(Ordering::Relaxed),
            messages: self.messages.load(Ordering::Relaxed),
            carried: self.carried.load(Ordering::Relaxed),
        }
    }

    /// A memory object of the process's is `bytes` larger, or made with as
    /// many.
    pub fn memory_grew(&self, bytes: u64) {
        self.memory.fetch_add(bytes, Ordering::Relaxed);
    }

    /// A memory object of the process's, `bytes` large, is gone.
    pub fn memory_went(&self, bytes: u64) {
        self.memory.fetch_sub(bytes, Ordering::Relaxed);
    }

    /// Counts a message of `bytes` bytes with `handles` that the process
    /// writes, as long as what this returns is there, and the memory objects
    /// of others that it carries, which last as long. (The process's own are
    /// counted already.)
    pub fn message(self: &Arc<Self>, bytes: usize, handles: &[Handle]) -> Unread {
        let others = handles.iter().map(|h| match &h.object {
            KObject::Vmo(vmo) if !vmo.is_made_by(self) => vmo.size(),
            _ => 0,
        });
        let carried = others.sum();
        let bytes = bytes as u64 + MESSAGE_BYTES + handles.len() as u64 * HANDLE_BYTES;
        self.messages.fetch_add(bytes, Ordering::Relaxed);
        self.carried.fetch_add(carried, Ordering::Relaxed);
        Unread { made: self.clone(), bytes, carried }
    }
}

/// A message's place in the books of the process that wrote it, until it is
/// read or dropped.
pub struct Unread {
    made: Arc<Made>,
    bytes: u64,
    carried: u64,
}

impl Drop for Unread {
    fn drop(&mut self) {
        self.made.messages.fetch_sub(self.bytes, Ordering::Relaxed);
        self.made.carried.fetch_sub(self.carried, Ordering::Relaxed);
    }
}
