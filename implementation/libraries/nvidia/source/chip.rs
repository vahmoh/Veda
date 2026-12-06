// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Which chip a card carries, as the card itself says.
//!
//! Every chip since the GeForce 900 series says what it is in one register,
//! `NV_PMC_BOOT_42`, [`BOOT_42`] bytes into the card's first memory region
//! (BAR 0): which architecture (Turing, Ampere, …), which chip of it, and
//! which revision. NVIDIA's driver decides by that register what it drives,
//! not by the PCI device number, and so does Veda: a card NVIDIA sells next
//! year under a new PCI number is known here for what it is.
//!
//! The values are those of NVIDIA's published headers (`nv_ref.h`,
//! `nv_arch.h`, `nv-firmware.h` in its open kernel modules).

use core::fmt;

/// Where the register that names the chip is in the card's first memory
/// region (BAR 0), in bytes. It is read as one little-endian `u32`, and
/// only while the function decodes memory and is awake (D0): asleep or
/// absent, a card reads as all ones.
pub const BOOT_42: u64 = 0xA00;

/// The first architecture NVIDIA's open kernel modules drive: Turing. What
/// is older has no processor to run the driver's firmware (the GSP).
const FIRST_DRIVEN: u8 = 0x16;
/// The last architecture the pinned release knows ([`crate::release`]):
/// what NVIDIA calls GR100.
const LAST_KNOWN: u8 = 0x1C;

/// One chip, as [`BOOT_42`] names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chip {
    architecture: u8,
    implementation: u8,
    revision: u8,
}

impl Chip {
    /// The chip a card names in [`BOOT_42`]; `None` when what was read is
    /// no chip's name (all ones or all zeroes: the card is asleep, gone, or
    /// not decoding memory).
    pub const fn new(boot_42: u32) -> Option<Chip> {
        if boot_42 == 0 || boot_42 == u32::MAX {
            return None;
        }
        Some(Chip {
            architecture: ((boot_42 >> 24) & 0x3F) as u8,
            implementation: ((boot_42 >> 20) & 0xF) as u8,
            revision: ((boot_42 >> 12) & 0xFF) as u8,
        })
    }

    /// The chip's number as NVIDIA's tools and Linux print it: the
    /// architecture and the chip of it in three hexadecimal digits (`176`
    /// is the chip of a GeForce RTX 3060).
    pub const fn number(self) -> u16 {
        ((self.architecture as u16) << 4) | self.implementation as u16
    }

    /// The chip's revision, the major one in the high four bits and the
    /// minor in the low: NVIDIA writes `0xA1` as revision A1.
    pub const fn revision(self) -> u8 {
        self.revision
    }

    /// The generation the chip is of; `None` for one this library has no
    /// name for (older than Maxwell, or newer than the pinned release).
    pub const fn generation(self) -> Option<Generation> {
        Some(match self.architecture {
            0x11 | 0x12 => Generation::Maxwell,
            0x13 => Generation::Pascal,
            0x14 | 0x15 => Generation::Volta,
            0x16 => Generation::Turing,
            0x17 => Generation::Ampere,
            0x18 => Generation::Hopper,
            0x19 => Generation::Ada,
            0x1A | 0x1B => Generation::Blackwell,
            0x1C => Generation::Rubin,
            _ => return None,
        })
    }

    /// Whether the pinned release of NVIDIA's driver drives this chip.
    pub const fn support(self) -> Support {
        if self.architecture < FIRST_DRIVEN {
            Support::TooOld
        } else if self.architecture > LAST_KNOWN {
            Support::TooNew
        } else {
            Support::Driven(self.firmware())
        }
    }

    /// The firmware the driver loads into a driven chip's own processor
    /// (`nv_firmware_get_chip_family` and `nv_firmware_for_chip_family`):
    /// Turing and the first Ampere chip (GA100, a data-centre one) take one
    /// file, everything since the other.
    const fn firmware(self) -> Firmware {
        match (self.architecture, self.implementation) {
            (0x16, _) | (0x17, 0x0) => Firmware::Tu10x,
            _ => Firmware::Ga10x,
        }
    }
}

/// `chip 176 (Ampere), revision A1`.
impl fmt::Display for Chip {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "chip {:03X}", self.number())?;
        if let Some(generation) = self.generation() {
            write!(f, " ({generation})")?;
        }
        write!(f, ", revision {:02X}", self.revision)
    }
}

/// A generation of NVIDIA's chips, by the name NVIDIA gives its
/// architecture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Generation {
    /// GeForce 900 series and some of the 700 series.
    Maxwell,
    /// GeForce 10 series.
    Pascal,
    /// Titan V and the Quadro GV100.
    Volta,
    /// GeForce 16 and RTX 20 series.
    Turing,
    /// GeForce RTX 30 series.
    Ampere,
    /// The H100 of data centres.
    Hopper,
    /// GeForce RTX 40 series.
    Ada,
    /// GeForce RTX 50 series.
    Blackwell,
    /// What follows Blackwell.
    Rubin,
}

impl Generation {
    /// The generation's name.
    pub const fn name(self) -> &'static str {
        match self {
            Generation::Maxwell => "Maxwell",
            Generation::Pascal => "Pascal",
            Generation::Volta => "Volta",
            Generation::Turing => "Turing",
            Generation::Ampere => "Ampere",
            Generation::Hopper => "Hopper",
            Generation::Ada => "Ada Lovelace",
            Generation::Blackwell => "Blackwell",
            Generation::Rubin => "Rubin",
        }
    }
}

impl fmt::Display for Generation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Whether the pinned release of NVIDIA's driver drives a chip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Support {
    /// It does, with this firmware.
    Driven(Firmware),
    /// The chip is older than Turing (GeForce 16 and RTX 20 series). The
    /// kernel modules NVIDIA publishes the source of do not drive it; only
    /// NVIDIA's older, closed modules do, which Veda does not carry.
    TooOld,
    /// The chip is of an architecture newer than the pinned release knows:
    /// a later release of Veda, with a later release of the driver, will
    /// drive it.
    TooNew,
}

impl Support {
    /// Whether the chip is driven.
    pub const fn driven(self) -> bool {
        matches!(self, Support::Driven(_))
    }
}

/// The firmware NVIDIA's driver loads into a chip's own processors: the
/// program the chip's GSP runs, and the signed pieces that start it. It is
/// NVIDIA's own, comes with the driver's release, and runs only on the
/// card. The driver starts no chip without it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Firmware {
    /// For Turing chips and the GA100.
    Tu10x,
    /// For every later chip.
    Ga10x,
}

impl Firmware {
    /// Both, for what has to list them.
    pub const ALL: [Firmware; 2] = [Firmware::Tu10x, Firmware::Ga10x];

    /// The files the driver does not start a chip without, by the names
    /// they have in the driver's release (under `firmware/`) and under which
    /// the kernel modules ask Linux for them (under `nvidia/VERSION/`).
    pub const fn files(self) -> [&'static str; 2] {
        match self {
            Firmware::Tu10x => ["gsp_tu10x.bin", "ucodes_tu10x.bin"],
            Firmware::Ga10x => ["gsp_ga10x.bin", "ucodes_ga10x.bin"],
        }
    }

    /// The file with which the driver reads the firmware's log, which it
    /// does without where there is none.
    pub const fn log(self) -> &'static str {
        match self {
            Firmware::Tu10x => "gsp_log_tu10x.bin",
            Firmware::Ga10x => "gsp_log_ga10x.bin",
        }
    }
}

#[cfg(test)]
mod tests {
    use std::string::ToString;

    use super::*;

    /// A register value for an architecture and a chip of it, revision A1.
    fn boot_42(architecture: u32, implementation: u32) -> u32 {
        (architecture << 24) | (implementation << 20) | (0xA << 16) | (0x1 << 12)
    }

    #[test]
    fn a_card_names_its_chip() {
        // A GeForce RTX 3060 (GA106).
        let chip = Chip::new(boot_42(0x17, 0x6)).unwrap_or_else(|| panic!("a chip"));
        assert_eq!(chip.number(), 0x176);
        assert_eq!(chip.revision(), 0xA1);
        assert_eq!(chip.generation(), Some(Generation::Ampere));
        assert_eq!(chip.to_string(), "chip 176 (Ampere), revision A1");
    }

    #[test]
    fn a_sleeping_or_absent_card_names_no_chip() {
        assert_eq!(Chip::new(u32::MAX), None);
        assert_eq!(Chip::new(0), None);
    }

    #[test]
    fn the_driver_drives_turing_and_later() {
        let support =
            |architecture, implementation| Chip::new(boot_42(architecture, implementation)).map(Chip::support);
        // GeForce GTX 980 (GM204), GTX 1080 (GP104), Titan V (GV100).
        assert_eq!(support(0x12, 0x4), Some(Support::TooOld));
        assert_eq!(support(0x13, 0x4), Some(Support::TooOld));
        assert_eq!(support(0x14, 0x0), Some(Support::TooOld));
        // RTX 2080 (TU104), GTX 1660 (TU116), A100 (GA100).
        assert_eq!(support(0x16, 0x4), Some(Support::Driven(Firmware::Tu10x)));
        assert_eq!(support(0x16, 0x8), Some(Support::Driven(Firmware::Tu10x)));
        assert_eq!(support(0x17, 0x0), Some(Support::Driven(Firmware::Tu10x)));
        // RTX 3060 (GA106), H100, RTX 4090 (AD102), RTX 5090 (GB202).
        assert_eq!(support(0x17, 0x6), Some(Support::Driven(Firmware::Ga10x)));
        assert_eq!(support(0x18, 0x0), Some(Support::Driven(Firmware::Ga10x)));
        assert_eq!(support(0x19, 0x2), Some(Support::Driven(Firmware::Ga10x)));
        assert_eq!(support(0x1B, 0x2), Some(Support::Driven(Firmware::Ga10x)));
        assert_eq!(support(0x1C, 0x0), Some(Support::Driven(Firmware::Ga10x)));
        // An architecture after the last the release knows.
        assert_eq!(support(0x1D, 0x0), Some(Support::TooNew));
        assert!(!Support::TooNew.driven() && !Support::TooOld.driven());
        assert!(Support::Driven(Firmware::Ga10x).driven());
        assert_eq!(Firmware::Ga10x.files(), ["gsp_ga10x.bin", "ucodes_ga10x.bin"]);
        assert!(Firmware::ALL.iter().all(|f| f.files().iter().chain([&f.log()]).all(|name| name.ends_with(".bin"))));
    }

    #[test]
    fn a_chip_with_no_name_still_prints() {
        let chip = Chip::new(boot_42(0x1D, 0x3)).unwrap_or_else(|| panic!("a chip"));
        assert_eq!(chip.generation(), None);
        assert_eq!(chip.to_string(), "chip 1D3, revision A1");
    }
}
