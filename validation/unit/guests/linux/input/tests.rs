// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `input`.

use super::*;

#[test]
fn a_device_that_goes_lets_go_of_all_it_held() {
    let key = |code| key_event(code, false, true, Pointer::None);
    // A keyboard: its keys.
    let held = BTreeSet::from([KEY_A, keys::CAPSLOCK]);
    let up = released(held, None, key);
    assert_eq!(
        up,
        vec![InputEvent::Key { code: KEY_A, pressed: false }, InputEvent::Key { code: keys::CAPSLOCK, pressed: false }]
    );
    // A touchpad with buttons of its own, clicked, a finger on it:
    // the click's button, and its other button; not its tools or touch.
    let axis = Axis { min: 0, max: 1000, resolution: 10 };
    let mut pad = Touchpad::new(axis, axis);
    let mut out = Vec::new();
    assert!(pad.key(keys::BTN_LEFT, true, 0, &mut out));
    let held = BTreeSet::from([BTN_TOOL_FINGER, BTN_TOUCH, keys::BTN_LEFT, keys::BTN_RIGHT]);
    let up = released(held, Some(&mut pad), |code| key_event(code, false, true, Pointer::Touchpad));
    assert_eq!(
        up,
        vec![InputEvent::Button { button: 0, pressed: false }, InputEvent::Button { button: 1, pressed: false }]
    );
}
