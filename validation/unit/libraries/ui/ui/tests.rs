// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `ui::ui`.

use alloc::rc::Rc;
use alloc::vec;

use super::*;

/// A window's context without fonts or a display: nothing in the tests
/// may call the compositor.
pub(crate) fn context() -> Context {
    let channel = runtime::object::Channel::from_handle(runtime::object::Handle::invalid());
    Context {
        text: SharedText::new(gfx::Text::new()),
        fonts: [0; 4],
        theme: Theme::dark(),
        display: Rc::new(proto::display::display::Client::new(channel)),
        window_id: 0,
    }
}

/// Draws a frame with `input`, and ends it, as a [`crate::Host`] does;
/// returns what `draw` returns.
pub(crate) fn frame<R>(
    ctx: &mut Context,
    state: &mut UiState,
    input: &mut Input,
    draw: impl FnOnce(&mut Ui) -> R,
) -> R {
    let mut pixels = vec![0u32; 480 * 360];
    let quiet = input.without_keys();
    let mut ui = Ui::for_frame(Canvas::new(&mut pixels, 480, 360, 480), ctx, state, input, &quiet);
    let out = draw(&mut ui);
    ui.finish();
    let unclaimed = ui.keys_unclaimed;
    drop(ui);
    input.end_frame(unclaimed);
    out
}

#[test]
fn a_frame_sees_every_position_the_pointer_passed() {
    let mut input = Input::default();
    let moved = |x, y| WindowEvent::PointerMove { x, y };
    for ev in [moved(1, 1), moved(5, 2), moved(5, 2), moved(9, 4)] {
        input.apply(&ev);
    }
    input.apply(&WindowEvent::PointerButton { x: 10, y: 4, button: 0, pressed: true, clicks: 1 });
    assert_eq!(input.moves, [(1, 1), (5, 2), (9, 4), (10, 4)], "in order, without repeats");
    assert_eq!(input.pointer, Some((10, 4)));
    assert_eq!(input.without_keys().moves, input.moves);
    input.end_frame(false);
    assert!(input.moves.is_empty());
    for i in 0..MAX_MOVES as i32 + 10 {
        input.apply(&moved(i, 0));
    }
    assert_eq!(input.moves.len(), MAX_MOVES);
    assert_eq!(input.pointer, Some((MAX_MOVES as i32 + 9, 0)), "the pointer itself follows on");
}

#[test]
fn a_frame_sees_its_events_in_order() {
    let mut input = Input::default();
    let key = |pressed| WindowEvent::Key { code: 30, pressed, repeat: false, modifiers: 0, text: "a".into() };
    let events = [
        WindowEvent::PointerMove { x: 3, y: 4 },
        key(true),
        WindowEvent::Scroll { dx: 0, dy: -1 },
        key(false),
        WindowEvent::FrameDone { shown: 0, seen_ns: 0, period_ns: 0 },
    ];
    for ev in &events {
        input.apply(ev);
    }
    // Input events only, key releases among them.
    assert_eq!(input.events, events[..4]);
    // While another has the keyboard, no keys.
    assert_eq!(input.without_keys().events, [events[0].clone(), events[2].clone()]);
    // Keys nobody claimed go on to the next frame, as typed text does.
    input.end_frame(true);
    assert_eq!(input.events, [events[1].clone(), events[3].clone()]);
    input.end_frame(false);
    assert!(input.events.is_empty());
    for _ in 0..MAX_EVENTS + 5 {
        input.apply(&events[0]);
    }
    assert_eq!(input.events.len(), MAX_EVENTS);
}

/// Applies `events`, which wait together, and draws their frames, as a
/// [`crate::Host`] does; returns what `draw` returns in each.
fn frames<R>(events: &[WindowEvent], mut draw: impl FnMut(&mut Ui) -> R) -> Vec<R> {
    let (mut ctx, mut state, mut input) = (context(), UiState::default(), Input::default());
    let mut out = Vec::new();
    for ev in events {
        if input.needs_flush_before(ev) {
            out.push(frame(&mut ctx, &mut state, &mut input, &mut draw));
        }
        input.apply(ev);
    }
    out.push(frame(&mut ctx, &mut state, &mut input, &mut draw));
    out
}

#[test]
fn what_the_pointer_did_last_is_seen_before_it_leaves() {
    let r = Rect::new(0, 0, 40, 20);
    let there = WindowEvent::PointerMove { x: 20, y: 10 };
    let button = |pressed| WindowEvent::PointerButton { x: 20, y: 10, button: 0, pressed, clicks: 1 };
    let leave = WindowEvent::PointerLeave {};
    let click = [there.clone(), button(true), button(false), leave.clone()];
    let seen = frames(&click, |ui| {
        let resp = ui.interact(1, r);
        (resp.clicked, resp.hovered)
    });
    assert_eq!(seen, [(false, true), (true, true), (false, false)]);
    let wheel = [there.clone(), WindowEvent::Scroll { dx: 0, dy: -1 }, leave.clone()];
    assert_eq!(frames(&wheel, |ui| ui.scroll_area(r, "area", 500, |_, offset| offset)), [48, 48]);
    // It did nothing: one frame, without it.
    assert_eq!(frames(&[there, leave], |ui| ui.hovered(r)), [false]);
}

/// Adds the keys `codes` and the typed `text` to `input`.
pub(crate) fn press(input: &mut Input, codes: &[u16], text: &str) {
    for &code in codes {
        input.keys.push(KeyPress { code, modifiers: 0, repeat: false, ch: None });
    }
    input.text.push_str(text);
}
