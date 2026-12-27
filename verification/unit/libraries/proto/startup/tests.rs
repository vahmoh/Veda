// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `proto::startup`.

use alloc::string::ToString;

use super::driver_virtual_machine::Picture;

#[test]
fn a_picture_is_read_as_it_is_said() {
    let picture = Picture { at: 0xC000_0000, width: 1920, height: 1080, pitch: 7680, format: Picture::BGRX };
    assert_eq!(picture.to_string(), "0xc0000000,1920,1080,7680,1");
    assert_eq!(Picture::named(&picture.to_string()), Some(picture));
    assert_eq!(picture.size(), 7680 * 1080);
}

#[test]
fn a_picture_that_is_not_whole_is_none() {
    for value in [
        "",
        "0xc0000000",
        "c0000000,1920,1080,7680,1",
        "0x0,1920,1080,7680,1",
        "0xc0000000,0,1080,7680,1",
        "0xc0000000,1920,0,7680,1",
        "0xc0000000,1920,1080,7679,1",
        "0xc0000000,1920,1080,7680,3",
        "0xc0000000,1920,1080,7680,1,2",
        "0xffffffffffffffff,1920,1080,7680,1",
    ] {
        assert_eq!(Picture::named(value), None, "{value}");
    }
}
