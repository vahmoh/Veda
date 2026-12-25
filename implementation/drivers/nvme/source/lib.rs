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
mod tests {
    use alloc::vec;
    use alloc::vec::Vec;

    use runtime::object::Vmo;

    use super::*;

    /// Memory of the tests' controllers.
    pub struct Ram {
        address: u64,
        pub bytes: Vec<u8>,
    }

    impl Ram {
        pub fn new(address: u64, size: usize) -> Ram {
            Ram { address, bytes: vec![0; size] }
        }
    }

    impl Memory for Ram {
        fn size(&self) -> usize {
            self.bytes.len()
        }

        fn read(&self, at: usize, out: &mut [u8]) -> Result<(), Error> {
            out.copy_from_slice(self.bytes.get(at..at + out.len()).ok_or(Error::OutOfRange)?);
            Ok(())
        }

        fn write(&mut self, at: usize, data: &[u8]) -> Result<(), Error> {
            self.bytes.get_mut(at..at + data.len()).ok_or(Error::OutOfRange)?.copy_from_slice(data);
            Ok(())
        }

        fn share(&self) -> Result<Vmo, Error> {
            Err(Error::NotSupported)
        }
    }

    impl Dma for Ram {
        fn address(&self) -> u64 {
            self.address
        }

        fn read32(&self, at: usize) -> Result<u32, Error> {
            let mut bytes = [0; 4];
            self.read(at, &mut bytes)?;
            Ok(u32::from_le_bytes(bytes))
        }

        fn observe(&self) {}
    }
}
