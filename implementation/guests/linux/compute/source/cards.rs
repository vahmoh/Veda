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
mod tests {
    use super::*;

    const STARTED: &str = "Model: \t\t NVIDIA GeForce RTX 3060 Laptop GPU\nIRQ:   \t\t 43\n\
        GPU UUID: \t GPU-6b7c2f51-0000-0000-0000-000000000000\nVideo BIOS: \t 94.06.25.00.6b\n\
        Bus Type: \t PCIe\nDMA Size: \t 47 bits\nDMA Mask: \t 0x7fffffffffff\n\
        Bus Location: \t 0000:00:02.0\nDevice Minor: \t 0\nGPU Firmware: \t 620.73.04\nGPU Excluded:\t No\n";

    #[test]
    fn a_started_card_names_its_firmware() {
        let card = information(STARTED).unwrap_or_else(|| panic!("a card"));
        assert_eq!(card.model, "NVIDIA GeForce RTX 3060 Laptop GPU");
        assert_eq!(card.minor, 0);
        assert_eq!(card.firmware.as_deref(), Some("620.73.04"));
    }

    #[test]
    fn a_card_not_started_names_none() {
        let text = STARTED.replace("620.73.04", "N/A");
        assert_eq!(information(&text).and_then(|c| c.firmware), None);
        assert_eq!(information("Model: \t Unknown\n"), None);
    }

    #[test]
    fn a_driver_s_major_is_among_the_character_devices() {
        let devices = "Character devices:\n  1 mem\n195 nvidia\n195 nvidiactl\n511 nvidia-uvm\n\nBlock devices:\n  8 sd\n511 nvidia-uvm\n";
        assert_eq!(major(devices, "nvidia-uvm"), Some(511));
        assert_eq!(major(devices, "nvidiactl"), Some(195));
        assert_eq!(major(devices, "sd"), None);
        assert_eq!(major(devices, "nvidia-caps"), None);
    }
}
