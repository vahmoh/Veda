// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `compositor::outbox`.

use super::*;
use alloc::string::String;
use alloc::vec::Vec;
use proto::display::WindowState;

fn key(code: u16, pressed: bool) -> WindowEvent {
    WindowEvent::Key { code, pressed, repeat: false, modifiers: 0, text: String::new() }
}

fn button(button: u8, pressed: bool) -> WindowEvent {
    WindowEvent::PointerButton { x: 0, y: 0, button, pressed, clicks: 1 }
}

fn drain(o: &mut Outbox) -> Vec<WindowEvent> {
    let mut out = Vec::new();
    assert!(o.flush(|e| {
        out.push(e.clone());
        Write::Sent
    }));
    out
}

#[test]
fn events_go_out_in_order_once_there_is_room() {
    let mut o = Outbox::default();
    o.push(key(30, true));
    o.push(key(30, false));
    assert!(!o.flush(|_| Write::Full));
    assert_eq!(o.len(), 2);
    assert_eq!(drain(&mut o), [key(30, true), key(30, false)]);
    assert!(o.is_empty());
}

#[test]
fn motion_and_state_are_merged() {
    let mut o = Outbox::default();
    o.push(WindowEvent::PointerMove { x: 1, y: 1 });
    o.push(WindowEvent::PointerMove { x: 2, y: 3 });
    o.push(WindowEvent::Configure { width: 10, height: 10, state: WindowState::Normal });
    o.push(WindowEvent::Scroll { dx: 0, dy: 1 });
    o.push(WindowEvent::Scroll { dx: 0, dy: 2 });
    o.push(WindowEvent::Configure { width: 20, height: 10, state: WindowState::Maximized });
    o.push(WindowEvent::CloseRequested {});
    o.push(WindowEvent::CloseRequested {});
    assert_eq!(
        drain(&mut o),
        [
            WindowEvent::PointerMove { x: 2, y: 3 },
            WindowEvent::Scroll { dx: 0, dy: 3 },
            WindowEvent::Configure { width: 20, height: 10, state: WindowState::Maximized },
            WindowEvent::CloseRequested {},
        ]
    );
}

#[test]
fn what_covers_a_window_is_known_before_each_press() {
    let mut o = Outbox::default();
    let covered = |covered| WindowEvent::Covered { covered };
    o.push(covered(true));
    o.push(WindowEvent::PointerMove { x: 1, y: 1 });
    o.push(covered(false));
    o.push(button(0, true));
    o.push(button(0, false));
    o.push(covered(true));
    o.push(covered(false));
    o.push(button(0, true));
    let moved = WindowEvent::PointerMove { x: 1, y: 1 };
    assert_eq!(
        drain(&mut o),
        [moved, covered(false), button(0, true), button(0, false), covered(false), button(0, true)]
    );
}

#[test]
fn a_client_far_behind_loses_presses_but_never_releases() {
    let mut o = Outbox::default();
    o.push(button(0, true));
    for i in 0..LIMIT as u16 {
        o.push(key(100 + i % 2, i % 2 == 0));
    }
    assert!(o.len() >= LIMIT);
    // Its queue is full: a new press is dropped, and its release too.
    o.push(key(30, true));
    o.push(key(30, false));
    // A release whose press went out still goes out.
    o.push(button(0, false));
    let out = drain(&mut o);
    assert!(!out.contains(&key(30, true)) && !out.contains(&key(30, false)));
    assert_eq!(out.last(), Some(&button(0, false)));
    // Room again: presses go out.
    o.push(key(30, true));
    assert_eq!(drain(&mut o), [key(30, true)]);
}

#[test]
fn repeats_wait_for_nobody() {
    let mut o = Outbox::default();
    let repeat = WindowEvent::Key { code: 30, pressed: true, repeat: true, modifiers: 0, text: "a".into() };
    o.push(repeat.clone());
    o.push(repeat.clone());
    assert_eq!(drain(&mut o), [repeat]);
}

#[test]
fn each_volume_key_is_a_step_but_its_repeats_wait_for_nobody() {
    let mut o = Outbox::default();
    let volume = |repeat| WindowEvent::VolumeKey { code: 115, repeat, modifiers: 0 };
    o.push(volume(false));
    o.push(volume(false));
    o.push(volume(true));
    assert_eq!(drain(&mut o), [volume(false), volume(false)]);
    o.push(volume(true));
    assert_eq!(drain(&mut o), [volume(true)]);
    // Far behind, a press goes as a key's does.
    for i in 0..LIMIT as u16 {
        o.push(key(100 + i % 2, i % 2 == 0));
    }
    o.push(volume(false));
    assert!(!drain(&mut o).contains(&volume(false)));
}

#[test]
fn nothing_goes_to_a_client_that_left() {
    let mut o = Outbox::default();
    o.push(key(30, true));
    assert!(o.flush(|_| Write::Gone));
    o.push(key(31, true));
    assert!(o.is_empty());
}
