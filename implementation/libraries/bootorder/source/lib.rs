// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What a UEFI firmware keeps about the systems a computer starts, without
//! the firmware: for Veda's loader, which tells a computer's firmware of a
//! Veda installed beside other systems, and for the installer, which
//! writes what the loader goes by.
//!
//! * [`path`]: device paths, which say where on the computer something
//!   is: the partition, the file.
//! * [`option`]: boot options (`Boot0001`), each a system the firmware
//!   can start.
//! * [`order`]: the order the firmware tries them in (`BootOrder`).
//! * [`record`]: the installations a loader has already told the firmware
//!   of, so that it tells it once: where a person then moves Veda in the
//!   firmware's settings is theirs to decide.
//! * [`Installed`]: `LOADER.CFG`, which an installation leaves on the EFI
//!   system partition for the loader.
//! * [`home`]: the partition an installed Veda keeps its files on.
//!
//! Everything here reads bytes that come from a computer's firmware and
//! disks, which other systems and their people write: it takes none of
//! them on trust, and no content makes it panic. It uses no memory but
//! what it is given.

#![no_std]

pub mod option;
pub mod order;
pub mod path;
pub mod record;

use core::fmt;

/// What every loader of Veda's holds, in its file: how an installation
/// tells a loader of Veda's on a disk from another system's.
pub const MARK: &str = "Veda's loader for UEFI";

/// Where an installed Veda keeps its loader's files on the EFI system
/// partition, and the loader's configuration among them.
pub const DIRECTORY: &str = "EFI/veda";
pub const CONFIG: &str = "EFI/veda/LOADER.CFG";

/// What an installed Veda is called among the systems the firmware starts.
pub const NAME: &str = "Veda";

/// The loader's names on the EFI system partition, which differ by the
/// computer's architecture as UEFI names them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Names {
    /// The loader, in Veda's directory.
    pub loader: &'static str,
    /// The path firmware starts when it has no entry to go by.
    pub fallback: &'static str,
}

impl Names {
    pub const AMD64: Names = Names { loader: "EFI/veda/vedax64.efi", fallback: "EFI/BOOT/BOOTX64.EFI" };
    pub const ARM64: Names = Names { loader: "EFI/veda/vedaaa64.efi", fallback: "EFI/BOOT/BOOTAA64.EFI" };

    /// Those of the computer this is built for.
    pub const fn here() -> Names {
        if cfg!(target_arch = "aarch64") { Names::ARM64 } else { Names::AMD64 }
    }
}

/// A GUID, as UEFI lays it out in memory and on disks: its first three
/// fields little-endian.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Guid(pub [u8; 16]);

impl Guid {
    /// From its text (`ef57b965-1e27-455e-9068-216b2553ef67`, in either
    /// case); `None` if `text` is no GUID.
    pub fn parse(text: &str) -> Option<Guid> {
        let text = text.as_bytes();
        if text.len() != 36 {
            return None;
        }
        let mut written = [0u8; 16];
        let mut digits = text.iter().enumerate().filter(|(i, _)| !matches!(i, 8 | 13 | 18 | 23));
        for byte in &mut written {
            let (_, high) = digits.next()?;
            let (_, low) = digits.next()?;
            *byte = (hex(*high)? << 4) | hex(*low)?;
        }
        if [8, 13, 18, 23].iter().any(|&i| text[i] != b'-') {
            return None;
        }
        let w = written;
        Some(Guid([
            w[3], w[2], w[1], w[0], w[5], w[4], w[7], w[6], w[8], w[9], w[10], w[11], w[12], w[13], w[14], w[15],
        ]))
    }
}

fn hex(digit: u8) -> Option<u8> {
    match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        b'A'..=b'F' => Some(digit - b'A' + 10),
        _ => None,
    }
}

impl fmt::Display for Guid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let b = &self.0;
        write!(
            f,
            "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
            b[3], b[2], b[1], b[0], b[5], b[4], b[7], b[6], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
        )
    }
}

impl fmt::Debug for Guid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// The longest a loader's menu waits (seconds): a file that asks for more
/// asks for this.
pub const MOST_MENU_SECONDS: u32 = 600;

/// What an installation leaves for the loader (`LOADER.CFG`, a
/// `key=value` file):
///
/// ```text
/// # comment
/// system=ef57b965-1e27-455e-9068-216b2553ef67
/// order=first
/// menu=5
/// installation=9f3a61c2d4e8b570
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Installed {
    /// The partition Veda's system is on, by its own GUID in the
    /// partition table.
    pub system: Guid,
    /// Whether the computer starts Veda first, with a menu of the other
    /// systems, or goes on starting what it starts.
    pub first: bool,
    /// The seconds the menu waits before Veda starts by itself.
    pub menu: u32,
    /// The installation's number, which each installation makes anew: a
    /// loader tells the firmware once of each.
    pub installation: u64,
}

impl Installed {
    /// From the file's text; `None` if it names no system partition. What
    /// else it does not say is as careful as can be: Veda is not put
    /// first.
    pub fn parse(text: &str) -> Option<Installed> {
        let (mut system, mut first, mut menu, mut installation) = (None, false, 5, 0);
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else { continue };
            let value = value.trim();
            match key.trim() {
                "system" => system = Guid::parse(value),
                "order" => first = value == "first",
                "menu" => menu = value.parse().unwrap_or(menu),
                "installation" => installation = u64::from_str_radix(value, 16).unwrap_or(installation),
                _ => {}
            }
        }
        Some(Installed { system: system?, first, menu: menu.min(MOST_MENU_SECONDS), installation })
    }
}

/// The partition that a system's kernel command line has it keep its files
/// on, as the system reads it (`home=<GUID>`); `None` for a live system,
/// which keeps them in memory, and for one that names no partition.
pub fn home(cmdline: &str) -> Option<Guid> {
    if cmdline.split_whitespace().any(|word| word == "live") {
        return None;
    }
    cmdline.split_whitespace().find_map(|word| word.strip_prefix("home=")).and_then(Guid::parse)
}

/// Whether a loader was started by another system's loader (GRUB's menu,
/// say) and not by the firmware: by the boot option the firmware says it
/// started (`current`, the bytes of `Boot####` for `BootCurrent`), the
/// partition the loader is on and its file there. What cannot be told is
/// taken for the firmware's start: a loader that shows its menu once too
/// often does less harm than one that hides the other systems.
pub fn chained(current: Option<&[u8]>, partition: Option<&Guid>, file: Option<&path::File>) -> bool {
    let Some(started) = current.and_then(option::LoadOption::parse) else { return false };
    if let (Some(theirs), Some(ours)) = (path::partition(started.path), partition)
        && theirs != *ours
    {
        return true;
    }
    match (path::file(started.path), file) {
        (Some(theirs), Some(ours)) => !theirs.is(ours.units()),
        _ => false,
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/libraries/bootorder/tests.rs"]
mod tests;
