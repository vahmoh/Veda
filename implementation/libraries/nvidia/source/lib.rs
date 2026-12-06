// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! `nvidia` — what Veda knows of NVIDIA's graphics processors that touches
//! no hardware.
//!
//! - [`is_gpu`]: whether a PCI function is one of NVIDIA's graphics
//!   processors, by the same test NVIDIA's driver makes.
//! - [`chip`]: which chip a card carries, read from a register of the card
//!   itself and not from a list of PCI device numbers, so that a card made
//!   after this was written is still known for what it is; and whether
//!   NVIDIA's driver drives that chip ([`chip::Support`]).
//! - [`release`]: the one release of NVIDIA's driver Veda fetches, with the
//!   size and SHA-256 of its file. The kernel modules built into Veda's
//!   image (`implementation/ports/nvidia-modules`) are of this same release;
//!   a unit test holds the two together.
//! - `installer` (with the feature `installer`): the files in that
//!   release's installer, read out of it as a stream, with no shell, `tar`
//!   or `zstd`. It is the one part that needs the standard library, for the
//!   program that fetches the driver; without the feature the crate is
//!   `no_std`.
//!
//! `device-manager` decides with it which cards go to the GPU VM, the
//! service that fetches the driver takes the release from it, and the GPU
//! VM's `init` the names of the firmware (documentation/NVIDIA.md).

#![no_std]

#[cfg(any(test, feature = "installer"))]
extern crate std;

pub mod chip;
#[cfg(feature = "installer")]
pub mod installer;
pub mod release;

/// NVIDIA's PCI vendor number.
pub const VENDOR: u16 = 0x10DE;

/// The lowest PCI device number of a graphics processor of NVIDIA's (the
/// RIVA TNT); what is below are other things NVIDIA made.
const FIRST_GPU: u16 = 0x0020;

/// Whether a PCI function is one of NVIDIA's graphics processors: a display
/// controller of NVIDIA's that is a VGA one (subclass 0) or a 3D one
/// (subclass 2, a card with no display outputs of its own, as in many
/// laptops and servers). It is the test NVIDIA's driver makes
/// (`rm_is_nvidia_gpu_device`), and it says nothing of whether the driver
/// drives the chip: [`chip::Chip::support`] says that.
pub const fn is_gpu(vendor: u16, device: u16, class: u8, subclass: u8) -> bool {
    vendor == VENDOR && device >= FIRST_GPU && class == 0x03 && (subclass == 0x00 || subclass == 0x02)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_gpu_is_a_vga_or_3d_controller_of_nvidias() {
        // An RTX 3060 and the same chip in a laptop with no outputs.
        assert!(is_gpu(0x10DE, 0x2520, 0x03, 0x00));
        assert!(is_gpu(0x10DE, 0x2520, 0x03, 0x02));
        // The card's sound function, its USB controller, another maker's
        // display controller, and a display controller that is neither kind.
        assert!(!is_gpu(0x10DE, 0x228E, 0x04, 0x03));
        assert!(!is_gpu(0x10DE, 0x1ADA, 0x0C, 0x03));
        assert!(!is_gpu(0x8086, 0x2520, 0x03, 0x00));
        assert!(!is_gpu(0x10DE, 0x2520, 0x03, 0x80));
        assert!(!is_gpu(0x10DE, 0x0008, 0x03, 0x00));
    }
}
