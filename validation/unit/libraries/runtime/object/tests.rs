// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `runtime::object`.

use super::*;

#[test]
fn a_buffer_is_touched_on_every_page_it_has_a_part_of() {
    for len in [0, 1, PAGE_SIZE - 1, PAGE_SIZE, PAGE_SIZE + 1, 3 * PAGE_SIZE + 7] {
        let mut buffer: Vec<MaybeUninit<u8>> = alloc::vec![MaybeUninit::new(1); len];
        touch(&mut buffer);
        // SAFETY: all of it was written.
        let at: Vec<usize> = (0..len).filter(|&i| unsafe { buffer[i].assume_init() } == 0).collect();
        // Wherever its first page starts, none lies between two of the
        // places, or after the last.
        assert!(at.windows(2).all(|w| w[1] - w[0] <= PAGE_SIZE), "{len} bytes: {at:?}");
        assert_eq!((at.first(), at.last()), ((len > 0).then_some(&0), len.checked_sub(1).as_ref()));
    }
}
