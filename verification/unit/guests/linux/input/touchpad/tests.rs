// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `input::touchpad`.

use super::*;

/// A pad 100 mm by 60 mm, 10 units a millimetre.
fn pad() -> Touchpad {
    Touchpad::new(Axis { min: 0, max: 1000, resolution: 10 }, Axis { min: 0, max: 600, resolution: 10 })
}

/// One report: the finger at (x, y), at `ms`.
fn at(p: &mut Touchpad, x: i32, y: i32, ms: u64) -> Vec<InputEvent> {
    let mut out = Vec::new();
    p.abs(ABS_X, x);
    p.abs(ABS_Y, y);
    p.report(ms * 1000, &mut out);
    out
}

fn down(p: &mut Touchpad, tool: u16, ms: u64) -> Vec<InputEvent> {
    let mut out = Vec::new();
    p.key(tool, true, ms * 1000, &mut out);
    p.key(BTN_TOUCH, true, ms * 1000, &mut out);
    out
}

fn up(p: &mut Touchpad, tool: u16, ms: u64) -> Vec<InputEvent> {
    let mut out = Vec::new();
    p.key(tool, false, ms * 1000, &mut out);
    p.key(BTN_TOUCH, false, ms * 1000, &mut out);
    p.report(ms * 1000, &mut out);
    out
}

fn motion(events: &[InputEvent]) -> (i32, i32) {
    events.iter().fold((0, 0), |(x, y), e| match e {
        InputEvent::Motion { dx, dy } => (x + dx, y + dy),
        _ => (x, y),
    })
}

#[test]
fn a_finger_moves_the_pointer_from_where_it_touched() {
    let mut p = pad();
    down(&mut p, BTN_TOOL_FINGER, 0);
    // The first report only places it.
    assert!(at(&mut p, 500, 300, 0).is_empty());
    // 1 mm right, slowly (100 mm/s gain would be more): 4 px or more.
    let slow = motion(&at(&mut p, 510, 300, 100));
    assert!(slow.0 >= 4 && slow.1 == 0, "{slow:?}");
    // Faster motion moves the pointer further a millimetre.
    let fast = motion(&at(&mut p, 610, 300, 110));
    assert!(fast.0 > 10 * slow.0, "{fast:?} against {slow:?}");
    // Up and left.
    let back = motion(&at(&mut p, 600, 290, 210));
    assert!(back.0 < 0 && back.1 < 0, "{back:?}");
    assert!(up(&mut p, BTN_TOOL_FINGER, 400).iter().all(|e| !matches!(e, InputEvent::Button { .. })));
}

#[test]
fn slow_motion_is_not_lost() {
    let mut p = pad();
    down(&mut p, BTN_TOOL_FINGER, 0);
    at(&mut p, 500, 300, 0);
    let mut total = (0, 0);
    for i in 1..=40 {
        let m = motion(&at(&mut p, 500 + i, 300, i as u64 * 100));
        total = (total.0 + m.0, total.1 + m.1);
    }
    // 4 mm in tenths: at least 4 px a millimetre.
    assert!(total.0 >= 16, "{total:?}");
}

#[test]
fn two_fingers_scroll_and_the_content_follows() {
    let mut p = pad();
    down(&mut p, BTN_TOOL_DOUBLETAP, 0);
    at(&mut p, 500, 300, 0);
    // 20 mm up: 4 steps, the view going down the page.
    let events = at(&mut p, 500, 100, 100);
    assert_eq!(events, vec![InputEvent::Scroll { dx: 0, dy: -4 }]);
    assert_eq!(motion(&events), (0, 0));
}

#[test]
fn a_tap_clicks_and_two_fingers_tap_the_right_button() {
    let mut p = pad();
    down(&mut p, BTN_TOOL_FINGER, 0);
    at(&mut p, 500, 300, 0);
    at(&mut p, 505, 300, 50);
    let click = up(&mut p, BTN_TOOL_FINGER, 100);
    assert_eq!(
        click,
        vec![InputEvent::Button { button: 0, pressed: true }, InputEvent::Button { button: 0, pressed: false }]
    );
    down(&mut p, BTN_TOOL_FINGER, 1000);
    let mut out = Vec::new();
    p.key(BTN_TOOL_FINGER, false, 1_010_000, &mut out);
    p.key(BTN_TOOL_DOUBLETAP, true, 1_010_000, &mut out);
    at(&mut p, 500, 300, 1020);
    let right = up(&mut p, BTN_TOOL_DOUBLETAP, 1100);
    assert_eq!(
        right,
        vec![InputEvent::Button { button: 1, pressed: true }, InputEvent::Button { button: 1, pressed: false }]
    );
}

#[test]
fn a_long_touch_or_one_that_moves_is_no_tap() {
    let mut p = pad();
    down(&mut p, BTN_TOOL_FINGER, 0);
    at(&mut p, 500, 300, 0);
    assert!(up(&mut p, BTN_TOOL_FINGER, 500).is_empty());
    down(&mut p, BTN_TOOL_FINGER, 1000);
    at(&mut p, 500, 300, 1000);
    at(&mut p, 600, 300, 1050);
    assert!(!up(&mut p, BTN_TOOL_FINGER, 1100).iter().any(|e| matches!(e, InputEvent::Button { .. })));
}

#[test]
fn the_pad_takes_its_tools_touch_and_click() {
    for code in [BTN_TOOL_FINGER, BTN_TOOL_DOUBLETAP, BTN_TOOL_TRIPLETAP, BTN_TOOL_QUADTAP, BTN_TOOL_QUINTTAP] {
        assert!(Touchpad::handles(code), "{code:#x}");
    }
    assert!(Touchpad::handles(BTN_TOUCH) && Touchpad::handles(keys::BTN_LEFT));
    assert!(!Touchpad::handles(keys::BTN_RIGHT) && !Touchpad::handles(keys::BTN_MIDDLE));
    // What it takes is what `key` takes.
    let mut p = pad();
    for code in 0..0x300 {
        let mut out = Vec::new();
        assert_eq!(p.key(code, false, 0, &mut out), Touchpad::handles(code), "{code:#x}");
    }
}

#[test]
fn a_click_with_two_fingers_is_the_right_button() {
    let mut p = pad();
    down(&mut p, BTN_TOOL_DOUBLETAP, 0);
    let mut out = Vec::new();
    p.key(keys::BTN_LEFT, true, 10_000, &mut out);
    // The fingers change before the release; the release is still the
    // right button's, and the touch no tap.
    p.key(BTN_TOOL_DOUBLETAP, false, 20_000, &mut out);
    p.key(BTN_TOOL_FINGER, true, 20_000, &mut out);
    p.key(keys::BTN_LEFT, false, 30_000, &mut out);
    out.extend(up(&mut p, BTN_TOOL_FINGER, 40));
    assert_eq!(
        out,
        vec![InputEvent::Button { button: 1, pressed: true }, InputEvent::Button { button: 1, pressed: false }]
    );
}
