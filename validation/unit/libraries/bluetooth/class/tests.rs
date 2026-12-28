// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `bluetooth::class`.

use super::*;

#[test]
fn classes_say_what_devices_are() {
    // Sony's WH-1000XM4: audio, rendering; audio/video, wearable headset.
    let headphones = Class(0x240404);
    assert_eq!(headphones.major(), major::AUDIO_VIDEO);
    assert_eq!(headphones.kind(), DeviceKind::Headphones);
    assert!(headphones.plays_audio());
    // A Bose SoundLink speaker: audio, rendering; loudspeaker.
    assert_eq!(Class(0x240414).kind(), DeviceKind::Speaker);
    // A smartphone: telephony, object transfer...; phone, smartphone.
    let phone = Class(0x5A020C);
    assert_eq!(phone.kind(), DeviceKind::Phone);
    assert!(!phone.plays_audio());
    // A laptop.
    assert_eq!(Class(0x0C010C).kind(), DeviceKind::Computer);
    // A keyboard, a mouse, a gamepad.
    assert_eq!(Class(0x002540).kind(), DeviceKind::Keyboard);
    assert_eq!(Class(0x002580).kind(), DeviceKind::Mouse);
    assert_eq!(Class(0x002508).kind(), DeviceKind::Gamepad);
    assert_eq!(Class(0x000680).kind(), DeviceKind::Printer);
    assert_eq!(Class(0).kind(), DeviceKind::Unknown);
    assert_eq!(Class::from_le([0x04, 0x04, 0x24]), headphones);
}
