// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the loader decides that takes neither the firmware nor the hardware,
//! apart from the loader itself (`main.rs`), so that it can be tested on the
//! host.
//!
//! * [`memory`]: the firmware's memory map, and what the kernel is told of
//!   it.
//! * [`order`]: the order the firmware tries the computer's systems in
//!   (`BootOrder`).
//! * [`record`]: the installations a loader has already told the firmware
//!   of, so that it tells it once: where a person then moves Veda in the
//!   firmware's settings is theirs to decide.
//! * [`check_image`]: whether a system image is the one that the loader,
//!   and the kernel in it, were built with.
//! * [`home`]: the partition an installed Veda keeps its files on.
//! * [`password`]: the password of those files, as it is typed.
//! * [`progress`]: how far reading the system image is, as the screen shows
//!   it where the drive is slow.
//!
//! What is read here comes from a computer's firmware, disks and keyboard:
//! none of it is taken on trust, and none of it makes this code panic.
//! Nothing here allocates.

#![no_std]

#[cfg(test)]
extern crate std;

pub mod memory;
pub mod order;
pub mod password;
pub mod progress;
pub mod record;

use bootorder::Guid;

/// What an installed Veda is called among the systems the firmware starts.
pub const NAME: &str = "Veda";

/// Whether `image` is the system image of `build`, which it names in
/// `etc/build`, and is whole; what is wrong with it if not.
pub fn check_image(image: &[u8], build: &str) -> Result<(), &'static str> {
    let archive = initrd::Archive::open(image).map_err(|_| "\\VEDA\\INITRD.IMG is damaged")?;
    match archive.find("etc/build") {
        Some(file) if file.data == build.as_bytes() => Ok(()),
        _ => Err("\\VEDA\\INITRD.IMG and Veda's loader are not of the same build"),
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

#[cfg(test)]
#[path = "../../../verification/unit/bootloader/tests.rs"]
mod tests;
