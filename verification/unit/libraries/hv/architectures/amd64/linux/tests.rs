// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `hv::amd64::linux`.

use super::*;
use std::vec;
use std::vec::Vec;

/// A bzImage's first sectors, as `arch/x86/boot/header.S` makes them,
/// with two setup sectors.
fn image() -> Vec<u8> {
    let mut b = vec![0u8; 3 * 512 + 100];
    b[0x1F1] = 2;
    b[0x201] = 0x66;
    b[0x202..0x206].copy_from_slice(b"HdrS");
    b[0x206..0x208].copy_from_slice(&0x020Fu16.to_le_bytes());
    b[0x236..0x238].copy_from_slice(&0x7Fu16.to_le_bytes());
    b[0x238..0x23C].copy_from_slice(&2047u32.to_le_bytes());
    b[0x258..0x260].copy_from_slice(&0x100_0000u64.to_le_bytes());
    b[0x260..0x264].copy_from_slice(&0x200_0000u32.to_le_bytes());
    b[3 * 512] = 0xE9;
    b
}

#[test]
fn parses_a_bzimage() {
    let img = image();
    let k = parse(&img).unwrap();
    assert_eq!(k.protected.len(), 100);
    assert_eq!(k.protected[0], 0xE9);
    assert_eq!(k.preferred_address, 0x100_0000);
    assert_eq!(k.init_size, 0x200_0000);
    assert_eq!(k.cmdline_size, 2047);
    assert_eq!(k.header.len(), 0x202 + 0x66 - 0x1F1);
    assert_eq!(entry(0x100_0000), 0x100_0200);
}

#[test]
fn refuses_what_it_cannot_boot() {
    let mut img = image();
    img[0x206..0x208].copy_from_slice(&0x020Bu16.to_le_bytes());
    assert_eq!(parse(&img).unwrap_err(), BootError::TooOld(0x020B));
    let mut img = image();
    img[0x236] = 0;
    assert_eq!(parse(&img).unwrap_err(), BootError::No64BitEntry);
    let mut img = image();
    img[0x1F1] = 9;
    assert_eq!(parse(&img).unwrap_err(), BootError::Truncated);
    assert_eq!(parse(&[0; 100]).unwrap_err(), BootError::NotBzImage);
}

#[test]
fn boot_parameters() {
    let img = image();
    let k = parse(&img).unwrap();
    let memory = [
        MemoryRange { start: 0, len: 0x1_0000, kind: E820_RESERVED },
        MemoryRange { start: 0x10_0000, len: 0x3FF0_0000, kind: E820_RAM },
    ];
    let boot = Boot {
        kernel: &k,
        kernel_at: 0x100_0000,
        cmdline_at: 0x9000,
        initrd: Some((0x3F00_0000, 0x12_3456)),
        memory: &memory,
        rsdp: Some(0xE_0000),
        screen: None,
    };
    let p = boot_params(&boot);
    // No screen: the guest has no picture of the firmware's.
    assert!(p[..0x40].iter().all(|&b| b == 0));
    assert_eq!(u64_at(&p, 0x070), 0xE_0000);
    assert_eq!(&p[0x202..0x206], b"HdrS");
    assert_eq!(p[0x210], 0xFF);
    assert_eq!(u32_at(&p, 0x228), 0x9000);
    assert_eq!(u32_at(&p, 0x218), 0x3F00_0000);
    assert_eq!(u32_at(&p, 0x21C), 0x12_3456);
    assert_eq!(p[0x1E8], 2);
    assert_eq!(u64_at(&p, 0x2D0 + 20), 0x10_0000);
    assert_eq!(u64_at(&p, 0x2D0 + 28), 0x3FF0_0000);
    assert_eq!(u32_at(&p, 0x2D0 + 36), E820_RAM);
}

#[test]
fn boot_parameters_say_where_the_firmwares_picture_is() {
    let img = image();
    let k = parse(&img).unwrap();
    let screen = Screen { at: 0x20_C100_0000, width: 1920, height: 1080, pitch: 7680, red_first: false };
    let boot = Boot {
        kernel: &k,
        kernel_at: 0x100_0000,
        cmdline_at: 0x9000,
        initrd: None,
        memory: &[],
        rsdp: None,
        screen: Some(screen),
    };
    let p = boot_params(&boot);
    let u16_at = |at: usize| u16::from_le_bytes([p[at], p[at + 1]]);
    // `struct screen_info`: a framebuffer of UEFI's, 32 bits a pixel.
    assert_eq!(p[0x0F], 0x70);
    assert_eq!((u16_at(0x12), u16_at(0x14), u16_at(0x16)), (1920, 1080, 32));
    assert_eq!(u32_at(&p, 0x18), 0xC100_0000);
    assert_eq!(u32_at(&p, 0x1C), 7680 * 1080);
    assert_eq!(u16_at(0x24), 7680);
    // BGRX: blue in the first byte, red in the third.
    assert_eq!(&p[0x26..0x2E], &[8, 16, 8, 8, 8, 0, 8, 24]);
    // The address has a high half, and the capabilities say so.
    assert_eq!(u32_at(&p, 0x36), 1 << 1);
    assert_eq!(u32_at(&p, 0x3A), 0x20);
    // The header is where it was.
    assert_eq!(&p[0x202..0x206], b"HdrS");
    let rgbx = Boot { screen: Some(Screen { red_first: true, ..screen }), ..boot };
    assert_eq!(&boot_params(&rgbx)[0x26..0x2E], &[8, 0, 8, 8, 8, 16, 8, 24]);
}

#[test]
fn identity_tables_map_4_gib() {
    let t = identity_page_tables(0x2000);
    assert_eq!(t[0][0], 0x3003);
    assert_eq!(t[1][3], 0x7003);
    assert_eq!(t[2][0], 0x83);
    assert_eq!(t[2][1], 0x20_0083);
    assert_eq!(t[5][511], 0xFFE0_0083);
}

#[test]
fn long_mode_state() {
    let s = long_mode(0x100_0200, 0x2000, 0x1000);
    assert_eq!(s.cs.selector, CODE_SELECTOR);
    assert_eq!(s.cs.access & (1 << 13), 1 << 13);
    assert_eq!(s.gdt_limit, 31);
    assert_eq!(s.efer, 0xD00);
}
