// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `hv::arm64::linux`.

use super::*;

fn image(text_offset: u64, size: u64) -> alloc::vec::Vec<u8> {
    let mut file = alloc::vec![0u8; 64];
    file[TEXT_OFFSET_AT..TEXT_OFFSET_AT + 8].copy_from_slice(&text_offset.to_le_bytes());
    file[IMAGE_SIZE_AT..IMAGE_SIZE_AT + 8].copy_from_slice(&size.to_le_bytes());
    file[MAGIC_AT..MAGIC_AT + 4].copy_from_slice(&MAGIC.to_le_bytes());
    file
}

#[test]
fn an_image_says_where_it_goes() {
    assert_eq!(parse(&image(0, 0x200_0000)), Ok(Image { text_offset: 0, memory_size: 0x200_0000 }));
    // No size (an old kernel): the file's.
    assert_eq!(parse(&image(0x8_0000, 0)), Ok(Image { text_offset: 0x8_0000, memory_size: 64 }));
}

#[test]
fn what_is_no_image_is_refused() {
    assert!(parse(&[0; 8]).is_err());
    assert!(parse(&[0; 64]).is_err());
}

#[test]
fn a_processor_starts_in_el1_with_exceptions_masked() {
    let s = state(0x20_0000, 0x400_0000);
    assert_eq!((s.pc, s.x[0], s.pstate), (0x20_0000, 0x400_0000, 0x3C5));
}
