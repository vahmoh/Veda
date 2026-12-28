// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `image::exif`.

use super::*;

#[test]
fn finds_the_orientation_in_either_byte_order() {
    let mut le = b"II*\0\x08\0\0\0\x02\0".to_vec();
    le.extend_from_slice(&[0x0F, 0x01, 2, 0, 4, 0, 0, 0, 0x30, 0, 0, 0]); // Make
    le.extend_from_slice(&[0x12, 0x01, 3, 0, 1, 0, 0, 0, 6, 0, 0, 0]); // Orientation = 6
    assert_eq!(orientation(&le), Some(Orientation::Rotate90));
    let mut be = b"MM\0*\0\0\0\x08\0\x01".to_vec();
    be.extend_from_slice(&[0x01, 0x12, 0, 3, 0, 0, 0, 1, 0, 8, 0, 0]);
    assert_eq!(orientation(&be), Some(Orientation::Rotate270));
    assert_eq!(orientation(&be[..14]), None);
    assert_eq!(orientation(b"XX"), None);
    // An offset to the end of memory is no orientation.
    assert_eq!(orientation(b"II*\0\xFF\xFF\xFF\xFF"), None);
}
