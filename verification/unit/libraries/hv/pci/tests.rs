// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `hv::pci`.

use super::*;
use alloc::vec;

/// A device as Intel's HD Audio controllers are: one 64-bit BAR, a PCI
/// Express capability at 0x60.
fn hda() -> ConfigSpace {
    let bar = Bar { index: 0, address: 0xC000_4000, size: 0x4000, is64: true, prefetchable: false };
    ConfigSpace::new(vec![bar], false, Some(0x60), None)
}

/// `c`, once the guest has read it.
fn read_once(c: ConfigSpace) -> ConfigSpace {
    c.read(0x00, 4, device);
    c
}

/// The function's own registers: a header that says multi-function, a
/// BAR the device has elsewhere, an INTx pin; a list of capabilities:
/// PCI Express at 0x60 (version 2, in the root complex: with a
/// function-level reset, its device control the host's: a maximum
/// payload of 256 bytes, read requests of 512, relaxed ordering and no
/// snoop), Advanced Features at 0xA0 (with a function-level reset too).
fn device(at: u16) -> u32 {
    match at {
        0x00 => 0x293E_8086,
        0x04 => 0x0010_0006,
        0x0C => 0x0080_0010,
        0x10 => 0xFEB4_0004,
        0x34 => 0x60,
        0x3C => 0x0000_010B,
        0x60 => 0x0092_A010,
        0x64 => 0x1000_8000,
        0x68 => 0x0010_2830,
        0xA0 => 0x0306_0013,
        _ => 0x1234_5678,
    }
}

#[test]
fn the_header_is_the_functions_but_for_the_platforms_parts() {
    let c = hda();
    assert_eq!(c.read(0x00, 4, device), 0x293E_8086);
    assert_eq!(c.read(0x02, 2, device), 0x293E);
    // Not multi-function, here.
    assert_eq!(c.read(0x0E, 1, device), 0x00);
    assert_eq!(c.read(0x0C, 4, device), 0x0000_0010);
    // The BAR where the platform put it, not where the device has it.
    assert_eq!(c.read(0x10, 4, device), 0xC000_4004);
    assert_eq!(c.read(0x14, 4, device), 0);
    assert_eq!(c.read(0x18, 4, device), 0);
    assert_eq!(c.read(0x30, 4, device), 0);
    // No INTx.
    assert_eq!(c.read(0x3D, 1, device), 0);
    assert_eq!(c.read(0x3C, 1, device), 0xFF);
    assert_eq!(c.read(0x3E, 2, device), 0);
    // INTB# on GSI 22, when the guest has its line.
    let c = ConfigSpace::new(vec![], false, None, Some((2, 22)));
    assert_eq!(c.read(0x3C, 4, device), 0x0000_0216);
    assert_eq!(c.read(0x3D, 1, device), 2);
    assert_eq!(c.read(0x40, 4, device), 0x1234_5678);
    // Beyond what is given, or unaligned: nothing.
    assert_eq!(c.read(0x100, 4, device), u32::MAX);
    assert_eq!(c.read(0x11, 2, device), 0xFFFF);
}

#[test]
fn bars_answer_sizing_and_stay() {
    let mut c = hda();
    assert_eq!(c.write(0x10, 4, u32::MAX), Write::Absorbed);
    assert_eq!(c.read(0x10, 4, device), 0xFFFF_C004);
    assert_eq!(c.write(0x14, 4, u32::MAX), Write::Absorbed);
    assert_eq!(c.read(0x14, 4, device), u32::MAX);
    // Linux puts the old values back.
    c.write(0x10, 4, 0xC000_4004);
    c.write(0x14, 4, 0);
    assert_eq!(c.read(0x10, 4, device), 0xC000_4004);
    assert_eq!(c.read(0x14, 4, device), 0);
    // Moving it moves nothing.
    c.write(0x10, 4, 0xD000_0004);
    assert_eq!(c.read(0x10, 4, device), 0xC000_4004);
    // An absent BAR sizes to nothing.
    c.write(0x18, 4, u32::MAX);
    assert_eq!(c.read(0x18, 4, device), 0);
}

#[test]
fn high_bars_and_prefetchable_ones() {
    let bar = Bar { index: 2, address: 0x20_0000_0000, size: 1 << 28, is64: true, prefetchable: true };
    let mut c = ConfigSpace::new(vec![bar], true, None, None);
    assert_eq!(c.read(0x18, 4, device), 0x0000_000C);
    assert_eq!(c.read(0x1C, 4, device), 0x20);
    assert_eq!(c.read(0x0E, 1, device), 0x80);
    c.write(0x18, 4, u32::MAX);
    c.write(0x1C, 4, u32::MAX);
    assert_eq!(c.read(0x18, 4, device), 0xF000_000C);
    assert_eq!(c.read(0x1C, 4, device), u32::MAX);
}

#[test]
fn the_function_reports_no_errors() {
    let mut c = read_once(hda());
    // SERR# goes, the rest of the command stays; whatever the width.
    assert_eq!(c.write(0x04, 2, 0x0506), Write::Device { offset: 0x04, width: 2, value: 0x0406 });
    assert_eq!(c.write(0x04, 4, 0xF900_0146), Write::Device { offset: 0x04, width: 4, value: 0xF900_0046 });
    assert_eq!(c.write(0x05, 1, 0x05), Write::Device { offset: 0x05, width: 1, value: 0x04 });
    assert_eq!(c.write(0x04, 1, 0x06), Write::Device { offset: 0x04, width: 1, value: 0x06 });
    // Device control (the PCI Express capability at 0x60): no error
    // reporting, its other settings as written (but for the payload
    // size, the host's); device status as is.
    assert_eq!(c.write(0x68, 2, 0x281F), Write::Device { offset: 0x68, width: 2, value: 0x2830 });
    assert_eq!(c.write(0x68, 4, 0x000F_201F), Write::Device { offset: 0x68, width: 4, value: 0x000F_2030 });
    assert_eq!(c.write(0x68, 1, 0x0F), Write::Device { offset: 0x68, width: 1, value: 0x20 });
    assert_eq!(c.write(0x6A, 2, 0x000F), Write::Device { offset: 0x6A, width: 2, value: 0x000F });
    // Without the capability, nothing there is the platform's.
    let mut plain = read_once(ConfigSpace::new(vec![], false, None, None));
    assert_eq!(plain.write(0x68, 2, 0x281F), Write::Device { offset: 0x68, width: 2, value: 0x281F });
}

#[test]
fn no_phantom_functions_and_the_hosts_payload_size() {
    let mut c = read_once(hda());
    // Phantom functions would have the function's DMA carry other
    // functions' requester ids: never enabled.
    assert_eq!(c.write(0x68, 2, 0x2A30), Write::Device { offset: 0x68, width: 2, value: 0x2830 });
    assert_eq!(c.write(0x69, 1, 0x2A), Write::Device { offset: 0x69, width: 1, value: 0x28 });
    // A maximum payload of 512 bytes: the function keeps the host's 256,
    // the guest reads back its own.
    assert_eq!(c.write(0x68, 2, 0x2850), Write::Device { offset: 0x68, width: 2, value: 0x2830 });
    assert_eq!(c.read(0x68, 2, device), 0x2850);
    // Read requests of 4 KiB reach it; of 128 bytes, they would be smaller
    // than its payloads: 256 then. The guest reads back what it wrote.
    assert_eq!(c.write(0x69, 1, 0x58), Write::Device { offset: 0x69, width: 1, value: 0x58 });
    assert_eq!(c.write(0x68, 2, 0x0850), Write::Device { offset: 0x68, width: 2, value: 0x1830 });
    assert_eq!(c.read(0x68, 4, device), 0x0010_0850);
    // Device control 2 is the guest's; link control, and the rest of
    // the capability, are not.
    assert_eq!(c.write(0x88, 2, 0x0400), Write::Device { offset: 0x88, width: 2, value: 0x0400 });
    assert_eq!(c.write(0x70, 2, 0x0003), Write::Absorbed);
    assert_eq!(c.write(0x90, 2, 0x0005), Write::Absorbed);
    assert_eq!(c.write(0x60, 4, 0), Write::Absorbed);
}

#[test]
fn function_level_resets_are_the_hosts() {
    let mut c = read_once(hda());
    // Neither capability says the function has one.
    assert_eq!(c.read(0x64, 4, device), 0x0000_8000);
    assert_eq!(c.read(0xA3, 1, device), 0x01);
    assert_eq!(c.read(0xA0, 4, device), 0x0106_0013);
    // And neither starts one.
    assert_eq!(c.write(0x68, 2, 0xA830), Write::Device { offset: 0x68, width: 2, value: 0x2830 });
    assert_eq!(c.read(0x68, 2, device) & 0x8000, 0);
    assert_eq!(c.write(0xA4, 1, 0x01), Write::Absorbed);
    assert_eq!(c.write(0xA4, 2, 0x0001), Write::Absorbed);
    // What follows the capability is the function's.
    assert_eq!(c.write(0xA8, 4, 1), Write::Device { offset: 0xA8, width: 4, value: 1 });
}

#[test]
fn a_first_version_capability_ends_early() {
    // Version 1, an endpoint: its registers end with the link's (0x14
    // in), where another capability may start.
    let v1 = |at: u16| match at {
        0x60 => 0x0011_7410,
        _ => device(at),
    };
    let c = ConfigSpace::new(vec![], false, Some(0x60), None);
    c.read(0x00, 4, v1);
    let mut c = c;
    assert_eq!(c.write(0x70, 2, 0x0003), Write::Absorbed);
    assert_eq!(c.write(0x74, 4, 0xFEE0_0000), Write::Device { offset: 0x74, width: 4, value: 0xFEE0_0000 });
    assert_eq!(c.write(0x88, 2, 0x0400), Write::Device { offset: 0x88, width: 2, value: 0x0400 });
}

#[test]
fn nothing_reaches_the_function_before_the_guest_reads_it() {
    let mut c = hda();
    assert_eq!(c.write(0x04, 2, 0x0006), Write::Absorbed);
    assert_eq!(c.write(0xA4, 1, 0x01), Write::Absorbed);
    let mut c = read_once(c);
    assert_eq!(c.write(0x04, 2, 0x0006), Write::Device { offset: 0x04, width: 2, value: 0x0006 });
}

#[test]
fn writes_go_to_the_device_but_the_platforms_registers() {
    let mut c = read_once(hda());
    assert_eq!(c.write(0x04, 2, 0x0406), Write::Device { offset: 0x04, width: 2, value: 0x0406 });
    assert_eq!(c.write(0x0C, 1, 0x10), Write::Device { offset: 0x0C, width: 1, value: 0x10 });
    assert_eq!(c.write(0x0E, 1, 0x80), Write::Absorbed);
    assert_eq!(c.write(0x30, 4, u32::MAX), Write::Absorbed);
    assert_eq!(c.write(0x3C, 1, 11), Write::Absorbed);
    assert_eq!(c.write(0x42, 2, 0x81), Write::Device { offset: 0x42, width: 2, value: 0x81 });
    assert_eq!(c.write(0x100, 4, 1), Write::Absorbed);
    assert_eq!(c.write(0x43, 2, 1), Write::Absorbed);
}

#[test]
fn an_intel_gpus_registers_that_name_the_pcs_memory_are_the_platforms() {
    // Alder Lake-P's: its stolen memory at 0x64000000, its OpRegion's
    // copy at 0xC0000.
    let gpu = |at: u16| match at {
        0x50 => 0x0000_02C3,
        0xC0 => 0x6400_0001,
        0xC4 => 0,
        0xFC => 0x5A2D_7018,
        _ => device(at),
    };
    let mut c = ConfigSpace::new(vec![], false, None, None);
    c.intel_graphics(0xC_0000);
    assert_eq!(c.read(0xFC, 4, gpu), 0xC_0000);
    assert_eq!(c.read(0xFE, 2, gpu), 0x000C);
    assert_eq!((c.read(0x50, 2, gpu), c.read(0xC0, 4, gpu)), (0x02C3, 0x6400_0001));
    for (at, width) in [(0x50, 2), (0x5C, 4), (0xC0, 4), (0xC4, 4), (0xE8, 2), (0xFC, 4), (0xFD, 1)] {
        assert_eq!(c.write(at, width, 1), Write::Absorbed, "{at:#x}");
    }
    assert_eq!(c.write(0xE4, 4, 1), Write::Device { offset: 0xE4, width: 4, value: 1 });
    // Another function's are its own.
    let mut other = ConfigSpace::new(vec![], false, None, None);
    assert_eq!(other.read(0xFC, 4, gpu), 0x5A2D_7018);
    assert_eq!(other.write(0xE8, 2, 1), Write::Device { offset: 0xE8, width: 2, value: 1 });
}

#[test]
fn the_host_bridge_says_what_the_pcs_does_and_no_more() {
    let b = HostBridge {
        ids: 0x4621_8086,
        class: 0x0600_0002,
        subsystem: 0x1F62_1043,
        mchbar: 0xFEDC_0001,
        graphics_control: 0x02C3,
    };
    assert_eq!((b.read(0x00, 2), b.read(0x02, 2), b.read(0x0B, 1)), (0x8086, 0x4621, 0x06));
    assert_eq!((b.read(0x48, 4), b.read(0x4C, 4), b.read(0x50, 2)), (0xFEDC_0001, 0, 0x02C3));
    assert_eq!(b.read(0x2C, 4), 0x1F62_1043);
    // No BARs, no capabilities, single-function, decoding nothing.
    assert_eq!((b.read(0x04, 4), b.read(0x0E, 1), b.read(0x10, 4), b.read(0x34, 1)), (0, 0, 0, 0));
    assert_eq!((b.read(0xA0, 4), b.read(0x49, 2), b.read(0x100, 4)), (0, u32::MAX >> 16, u32::MAX));
}
