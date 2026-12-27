// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `guest_compute::cards`.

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
fn a_card_s_memory_is_what_the_tool_says() {
    assert_eq!(place("0000:00:02.0"), Some((0, 0, 2, 0)));
    assert_eq!(place("00000000:00:02.0\n"), place("0000:00:02.0"));
    assert_eq!(place("0001:3a:1f.7"), Some((1, 0x3a, 0x1f, 7)));
    assert_eq!(place("00:02.0"), Some((0, 0, 2, 0)));
    assert_eq!(place("0000:00:02"), None);
    assert_eq!(place("nothing"), None);
    let said = "00000000:00:02.0, 6144, 3410\n00000000:00:03.0, 24564, [N/A]\n00000000:00:04.0, [N/A], [N/A]\n";
    assert_eq!(
        memory(said),
        vec![
            Memory { place: (0, 0, 2, 0), total: 6144, used: 3410 },
            Memory { place: (0, 0, 3, 0), total: 24564, used: 0 },
        ]
    );
    // What the tool says when it has no card, or is not NVIDIA's tool.
    assert!(memory("No devices were found\n").is_empty());
    assert!(memory("").is_empty());
}

#[test]
fn a_driver_s_major_is_among_the_character_devices() {
    let devices = "Character devices:\n  1 mem\n195 nvidia\n195 nvidiactl\n511 nvidia-uvm\n\nBlock devices:\n  8 sd\n511 nvidia-uvm\n";
    assert_eq!(major(devices, "nvidia-uvm"), Some(511));
    assert_eq!(major(devices, "nvidiactl"), Some(195));
    assert_eq!(major(devices, "sd"), None);
    assert_eq!(major(devices, "nvidia-caps"), None);
}
