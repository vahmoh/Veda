// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the loader decides that takes neither the firmware nor the hardware,
//! apart from the loader itself (`main.rs`), so that it can be tested on the
//! host.
//!
//! * [`order`]: the order the firmware tries the computer's systems in
//!   (`BootOrder`).
//! * [`record`]: the installations a loader has already told the firmware
//!   of, so that it tells it once: where a person then moves Veda in the
//!   firmware's settings is theirs to decide.
//! * [`chained`]: whether another system's loader started this one.
//! * [`home`]: the partition an installed Veda keeps its files on.
//! * [`password`]: the password of those files, as it is typed.
//!
//! What is read here comes from a computer's firmware, disks and keyboard:
//! none of it is taken on trust, and none of it makes this code panic.
//! Nothing here allocates.

#![no_std]

#[cfg(test)]
extern crate std;

pub mod order;
pub mod password;
pub mod record;

use bootorder::{Guid, option, path};

/// What an installed Veda is called among the systems the firmware starts.
pub const NAME: &str = "Veda";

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
#[path = "../../../verification/unit/bootloader/tests.rs"]
mod tests;
