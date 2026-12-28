// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `hv::arm64::fdt`.

use super::*;

fn word(blob: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([blob[at], blob[at + 1], blob[at + 2], blob[at + 3]])
}

fn contains(blob: &[u8], text: &[u8]) -> bool {
    blob.windows(text.len()).any(|w| w == text)
}

#[test]
fn a_tree_has_the_formats_header_and_ends_with_its_strings() {
    let mut t = Builder::default();
    t.begin("");
    t.string_property("model", "x");
    t.string_property("model", "y");
    t.end();
    let blob = t.finish();
    assert_eq!(word(&blob, 0), MAGIC);
    assert_eq!(word(&blob, 4) as usize, blob.len());
    assert_eq!(word(&blob, 20), VERSION);
    assert_eq!(word(&blob, 24), LAST_COMPATIBLE);
    // The structure holds the root's two properties, then the end.
    let (structure, strings) = (word(&blob, 8) as usize, word(&blob, 12) as usize);
    assert_eq!(word(&blob, structure), TOKEN_BEGIN_NODE);
    assert_eq!(word(&blob, strings - 4), TOKEN_END);
    assert_eq!(word(&blob, 36) as usize, strings - structure);
    // The name is kept once.
    assert_eq!(&blob[strings..], b"model\0");
}

#[test]
fn a_guest_is_described_as_linux_reads_it() {
    let blob = describe(&Machine {
        cpus: 2,
        memory: 256 << 20,
        cmdline: "console=hvc0",
        initramfs: (0x800_0000, 0x900_0000),
        pci_low: (0xC000_0000, 0xFEC0_0000),
        pci_high: (128 << 30, 256 << 30),
        functions: &[3 << 3, 6 << 3 | 1],
    });
    for text in
        [&b"console=hvc0\0"[..], b"cpu@0\0", b"cpu@1\0", b"arm,gic-v3\0", b"arm,armv8-timer\0", b"veda,platform\0"]
    {
        assert!(contains(&blob, text), "{}", core::str::from_utf8(text).unwrap());
    }
    assert!(blob.len() < 4096);
}

#[test]
fn each_function_is_a_node_where_it_is_on_the_bus() {
    let machine = |functions| Machine {
        cpus: 1,
        memory: 256 << 20,
        cmdline: "",
        initramfs: (0x800_0000, 0x900_0000),
        pci_low: (0xC000_0000, 0xFEC0_0000),
        pci_high: (128 << 30, 256 << 30),
        functions,
    };
    let blob = describe(&machine(&[3 << 3, 6 << 3 | 1]));
    // A function 0 by its device alone, as the PCI binding writes it.
    assert!(contains(&blob, b"function@3\0"));
    assert!(contains(&blob, b"function@6,1\0"));
    // `reg`'s first cell, then the four that are 0.
    let reg = |devfn: u32| [(devfn << 8).to_be_bytes(), [0; 4], [0; 4], [0; 4], [0; 4]].concat();
    assert!(contains(&blob, &reg(3 << 3)));
    assert!(contains(&blob, &reg(6 << 3 | 1)));
    assert!(!contains(&describe(&machine(&[])), b"function@"));
}
