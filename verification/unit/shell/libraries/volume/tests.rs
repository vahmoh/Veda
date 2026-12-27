// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `shell_common::volume`.

use super::*;

const fn level(percent: u32, muted: bool) -> Level {
    Level { percent, muted }
}

#[test]
fn the_keys_are_evdevs() {
    assert_eq!(Key::of(113), Some(Key::Mute));
    assert_eq!(Key::of(114), Some(Key::Down));
    assert_eq!(Key::of(115), Some(Key::Up));
    assert_eq!(Key::of(keys::SPACE), None);
    assert_eq!((step(0), step(modifiers::SHIFT), step(modifiers::CTRL | modifiers::SUPER)), (5, 1, 5));
}

#[test]
fn mute_mutes_and_unmutes_leaving_the_volume() {
    assert_eq!(press(level(40, false), Key::Mute, STEP), level(40, true));
    assert_eq!(press(level(40, true), Key::Mute, STEP), level(40, false));
}

#[test]
fn volume_up_and_down_move_a_step_and_unmute() {
    assert_eq!(press(level(40, false), Key::Up, STEP), level(45, false));
    assert_eq!(press(level(40, false), Key::Down, STEP), level(35, false));
    assert_eq!(press(level(37, false), Key::Up, FINE_STEP), level(38, false));
    // Volume Down unmutes what was muted, a step lower.
    assert_eq!(press(level(40, true), Key::Down, STEP), level(35, false));
    // Never past either end.
    assert_eq!(press(level(98, false), Key::Up, STEP), level(100, false));
    assert_eq!(press(level(100, false), Key::Up, STEP), level(100, false));
}

#[test]
fn volume_up_unmuting_brings_the_sound_back_as_it_was() {
    assert_eq!(press(level(40, true), Key::Up, STEP), level(40, false));
    // Then it rises.
    assert_eq!(press(level(40, false), Key::Up, STEP), level(45, false));
    // Muted at nothing, it rises at once.
    assert_eq!(press(level(0, true), Key::Up, STEP), level(5, false));
}

#[test]
fn volume_down_to_the_bottom_mutes() {
    assert_eq!(press(level(5, false), Key::Down, STEP), level(0, true));
    assert_eq!(press(level(3, false), Key::Down, STEP), level(0, true));
    assert_eq!(press(level(0, true), Key::Down, STEP), level(0, true));
    assert_eq!(press(level(6, false), Key::Down, STEP), level(1, false));
}

#[test]
fn levels_are_whole_percents_of_the_master_volume() {
    assert_eq!(Level::new(0.374, false), level(37, false));
    assert_eq!(Level::new(0.375, true), level(38, true));
    assert_eq!(Level::new(1.7, false), level(100, false));
    assert_eq!(Level::new(-0.2, false), level(0, false));
    assert_eq!(Level::new(f32::NAN, false), level(0, false));
    assert_eq!(level(45, false).volume(), 0.45);
    assert_eq!(format!("{}", level(45, false)), "45%");
    assert_eq!(format!("{}", level(0, true)), "0%, muted");
    // A step from a level read back is a step.
    let mut l = level(50, false);
    for _ in 0..20 {
        l = Level::new(press(l, Key::Down, STEP).volume(), false);
    }
    assert_eq!(l, level(0, false));
}
