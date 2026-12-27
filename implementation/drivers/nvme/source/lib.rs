// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the `nvme` driver does that takes no controller: the commands it
//! gives one ([`command`]), and the queues it gives them in, with what is
//! under way there ([`queue`]). The program (`main.rs`) has the registers,
//! the interrupt and the clock.

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

use abi::Error;
use proto::block::Memory;
use proto::pci::DmaBuffer;

pub mod command;
pub mod queue;

/// Memory a controller reads and writes itself. It is the program's
/// [`DmaBuffer`]s; the tests have memory of their own.
pub trait Dma: Memory {
    /// Where the controller finds its first byte.
    fn address(&self) -> u64;
    /// The 32-bit value at `at`, as it is now, read in one access.
    fn read32(&self, at: usize) -> Result<u32, Error>;
    /// What is read from now on is no older than what was read so far.
    fn observe(&self);
}

impl Dma for DmaBuffer {
    fn address(&self) -> u64 {
        self.phys()
    }

    fn read32(&self, at: usize) -> Result<u32, Error> {
        DmaBuffer::read32(self, at)
    }

    fn observe(&self) {
        DmaBuffer::observe(self);
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/drivers/nvme/tests.rs"]
mod tests;
