// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `agent::gap`.

use alloc::vec::Vec;

use super::*;

const RATE: u32 = 24_000;

/// Sound of the lengths and loudnesses given (ms, amplitude).
fn sound(parts: &[(u32, f32)]) -> Vec<i16> {
    let mut said = Vec::new();
    for &(ms, loud) in parts {
        for i in 0..RATE * ms / 1_000 {
            said.push((loud * (i as f32 * core::f32::consts::TAU * 200.0 / RATE as f32).sin()) as i16);
        }
    }
    said
}

/// Where it goes on, in ms before it was stopped.
fn back(parts: &[(u32, f32)]) -> u32 {
    let said = sound(parts);
    (said.len() - last(&said, RATE)) as u32 * 1_000 / RATE
}

#[test]
fn it_goes_on_where_it_drew_breath() {
    // A pause between two sentences, though it is quieter between two
    // words after it, and right before the words.
    let at = back(&[(900, 9_000.0), (200, 10.0), (300, 9_000.0), (40, 600.0), (300, 9_000.0)]);
    assert!((640..=680).contains(&at), "{at} ms");
    // Two of them: the later one.
    let at = back(&[(300, 9_000.0), (100, 0.0), (200, 9_000.0), (100, 20.0), (300, 9_000.0)]);
    assert!((300..=340).contains(&at), "{at} ms");
}

#[test]
fn or_between_two_words() {
    let at = back(&[(1_500, 9_000.0), (40, 600.0), (350, 9_000.0)]);
    assert!((350..=390).contains(&at), "{at} ms");
    // Not in the last moment, which was talked over ...
    let at = back(&[(600, 9_000.0), (40, 900.0), (300, 9_000.0), (40, 600.0), (50, 9_000.0)]);
    assert!((390..=430).contains(&at), "{at} ms");
    // ... nor long ago.
    let at = back(&[(500, 9_000.0), (200, 0.0), (1_200, 9_000.0)]);
    assert!((100..=1_000).contains(&at), "{at} ms");
}

#[test]
fn what_was_only_just_begun_is_said_again() {
    for ms in [0, 5, 20, 90, 120] {
        assert_eq!(last(&sound(&[(ms, 9_000.0)]), RATE), 0, "{ms} ms");
    }
}
