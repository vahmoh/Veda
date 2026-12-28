// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `bluetooth::uuid`.

use super::*;
use alloc::format;

#[test]
fn short_forms_live_in_the_base_uuid() {
    let sink = Uuid::from_u16(service::AUDIO_SINK);
    assert_eq!(format!("{sink}"), "0000110B-0000-1000-8000-00805F9B34FB");
    assert_eq!(sink.as_u16(), Some(0x110B));
    assert_eq!(Uuid::from_u32(0x1234_5678).as_u16(), None);
    assert_eq!(Uuid::from_be(&[0x11, 0x0B]), Some(sink));
    assert_eq!(Uuid::from_le(&[0x0B, 0x11]), Some(sink));
    assert_eq!(Uuid::from_le(&sink.to_le()), Some(sink));
    assert_eq!(Uuid::from_be(&[1, 2, 3]), None);
}
