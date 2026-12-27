// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What NVIDIA's driver says of a card, as it writes it in
//! `/proc/driver/nvidia/gpus/ADDRESS/information`: lines of a name, a
//! colon and a value.
//!
//! ```text
//! Model:          NVIDIA GeForce RTX 3060
//! IRQ:            43
//! GPU UUID:       GPU-6b7c...
//! Video BIOS:     94.06.25.00.6b
//! Bus Location:   0000:00:02.0
//! Device Minor:   0
//! GPU Firmware:   620.73.04
//! ```
//!
//! The driver lists every card it found; it has started only those whose
//! own processor runs its firmware, which it says by naming the
//! firmware's release.
//!
//! How much memory a card has, and how much of it is in use, the driver
//! says to NVIDIA's own tool and not in `/proc`: the tool is asked, in
//! the form NVIDIA keeps for programs that read it
//! (`nvidia-smi --query-gpu=pci.bus_id,memory.total,memory.used
//! --format=csv,noheader,nounits`), and answers a line a card:
//!
//! ```text
//! 00000000:00:02.0, 6144, 3410
//! ```

/// One card, by the driver's account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Information {
    /// The name NVIDIA gives the card.
    pub model: String,
    /// The number of its device file: `/dev/nvidiaN`.
    pub minor: u32,
    /// The release of the firmware its processor runs; `None` while it
    /// runs none (the driver has not started the card).
    pub firmware: Option<String>,
}

/// Reads a card's `information`; `None` where the driver's account has no
/// device file for it.
pub fn information(text: &str) -> Option<Information> {
    let value = |name: &str| {
        text.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            (key.trim() == name).then(|| value.trim())
        })
    };
    Some(Information {
        model: value("Model").unwrap_or("").to_string(),
        minor: value("Device Minor")?.parse().ok()?,
        firmware: value("GPU Firmware")
            .filter(|v| v.chars().next().is_some_and(|c| c.is_ascii_digit()))
            .map(str::to_string),
    })
}

/// A place on a PCI bus: its segment, bus, device and function.
pub type Place = (u32, u8, u8, u8);

/// Reads a place as the driver and its tool write it, `0000:00:02.0`: the
/// segment in as many digits as each likes (four, eight), or none.
pub fn place(text: &str) -> Option<Place> {
    let mut parts = text.trim().rsplitn(3, ':');
    let (device, function) = parts.next()?.split_once('.')?;
    let bus = parts.next()?;
    let segment = parts.next().unwrap_or("0");
    let byte = |digits: &str| u8::from_str_radix(digits, 16).ok();
    Some((u32::from_str_radix(segment, 16).ok()?, byte(bus)?, byte(device)?, byte(function)?))
}

/// A card's memory, by the tool's account, in MiB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Memory {
    pub place: Place,
    pub total: u64,
    pub used: u64,
}

/// Reads the tool's answer. A card whose memory it does not say (`[N/A]`)
/// is left out; one whose use it does not say has none in use, for all
/// that is known.
pub fn memory(answer: &str) -> Vec<Memory> {
    answer
        .lines()
        .filter_map(|line| {
            let mut values = line.split(',').map(str::trim);
            let place = place(values.next()?)?;
            let total = values.next()?.parse().ok()?;
            let used = values.next().and_then(|v| v.parse().ok()).unwrap_or(0);
            Some(Memory { place, total, used })
        })
        .collect()
}

/// The major device number Linux gave the driver named `name`, as
/// `/proc/devices` lists them (`511 nvidia-uvm`, among the character
/// devices).
pub fn major(devices: &str, name: &str) -> Option<u32> {
    devices.lines().take_while(|line| !line.starts_with("Block devices")).find_map(|line| {
        let (major, driver) = line.trim().split_once(' ')?;
        (driver.trim() == name).then(|| major.parse().ok())?
    })
}

#[cfg(test)]
#[path = "../../../../../verification/unit/guests/linux/compute/cards/tests.rs"]
mod tests;
