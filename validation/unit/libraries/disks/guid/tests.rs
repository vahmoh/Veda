// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `disks::guid`.

use super::*;
use std::string::ToString;

/// The EFI system partition's type, as the specification writes it and
/// as a partition table holds it.
const ESP_TEXT: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";
const ESP_BYTES: [u8; 16] =
    [0x28, 0x73, 0x2A, 0xC1, 0x1F, 0xF8, 0xD2, 0x11, 0xBA, 0x4B, 0x00, 0xA0, 0xC9, 0x3E, 0xC9, 0x3B];

#[test]
fn a_guid_is_written_with_its_first_fields_reversed() {
    let esp = Guid::new(0xC12A7328, 0xF81F, 0x11D2, [0xBA, 0x4B, 0x00, 0xA0, 0xC9, 0x3E, 0xC9, 0x3B]);
    assert_eq!(esp.0, ESP_BYTES);
    assert_eq!(esp.to_string(), ESP_TEXT);
    assert_eq!(Guid::parse(ESP_TEXT), Some(esp));
    assert_eq!(Guid::parse(&ESP_TEXT.to_uppercase()), Some(esp));
}

#[test]
fn text_that_is_no_guid_is_refused() {
    for text in [
        "",
        "c12a7328-f81f-11d2-ba4b-00a0c93ec93",
        "c12a7328-f81f-11d2-ba4b-00a0c93ec93b0",
        "c12a7328f81f-11d2-ba4b-00a0c93ec93b-",
        "c12a7328-f81f-11d2-ba4b-00a0c93ec93g",
        "c12a7328-f81f-11d2-ba4b+00a0c93ec93b",
        "+12a7328-f81f-11d2-ba4b-00a0c93ec93b",
    ] {
        assert_eq!(Guid::parse(text), None, "{text}");
    }
}

#[test]
fn a_random_guid_says_that_it_is_one() {
    for seed in [[0u8; 16], [0xFF; 16], [0x5A; 16]] {
        let text = Guid::random(seed).to_string();
        assert_eq!(&text[14..15], "4", "{text}");
        assert!(matches!(&text[19..20], "8" | "9" | "a" | "b"), "{text}");
    }
    // And is its bytes otherwise.
    assert_eq!(Guid::random([0xFF; 16]).to_string(), "ffffffff-ffff-4fff-bfff-ffffffffffff");
    assert!(!Guid::random([0; 16]).is_zero());
    assert!(Guid::ZERO.is_zero());
}
