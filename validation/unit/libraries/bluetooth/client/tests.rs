// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `bluetooth::client`.

use super::*;

fn device(id: u32, name: &str, paired: bool) -> DeviceInfo {
    DeviceInfo {
        id,
        address: [0; 6],
        name: name.into(),
        kind: DeviceKind::Headphones,
        paired,
        state: DeviceState::Disconnected,
        pairing: false,
        audio: true,
        playing: false,
        in_range: true,
        rssi: -60,
        auto_connect: true,
        last_connected: 0,
    }
}

#[test]
fn devices_are_found_by_what_people_call_them() {
    let list = [device(1, "WH-1000XM4", false), device(2, "Kitchen speaker", true), device(3, "wh-1000xm4", true)];
    // An exact name, the paired device first.
    assert_eq!(find(&list, "WH-1000XM4").map(|d| d.id), Some(3));
    // Part of a name, spaces and case aside.
    assert_eq!(find(&list, "kitchenspeaker").map(|d| d.id), Some(2));
    assert_eq!(find(&list, "kitchen").map(|d| d.id), Some(2));
    assert_eq!(find(&list, "radio"), None);
    assert_eq!(find(&list, "  "), None);
}
