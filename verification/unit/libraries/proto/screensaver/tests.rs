// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `proto::screensaver`.

use alloc::string::ToString;
use alloc::vec::Vec;

use ipc::{Decode, Decoder, Encode, Encoder};

use super::*;

fn roundtrip<T: Encode + Decode>(v: T) -> T {
    let mut e = Encoder::new();
    v.encode(&mut e);
    let mut d = Decoder::new(&e.bytes, Vec::new());
    let out = T::decode(&mut d).unwrap();
    d.finish().unwrap();
    out
}

#[test]
fn the_choice_says_what_it_is_on_the_wire() {
    let c = SaverChoice { saver: "ribbons".into(), after_s: 900, clock: true };
    assert_eq!(roundtrip(c.clone()), c);
    for r in [Ok(c), Err(SaverError::Denied), Err(SaverError::Invalid)] {
        let r: Result<SaverChoice, SaverError> = r;
        assert_eq!(roundtrip(r.clone()), r);
    }
}

#[test]
fn the_default_time_is_one_settings_offers() {
    assert!(AFTER_CHOICES_S.contains(&DEFAULT_AFTER_S));
    // Never, then shortest first, as Settings shows them.
    assert_eq!(AFTER_CHOICES_S[0], 0);
    assert!(AFTER_CHOICES_S.windows(2).all(|w| w[0] < w[1]));
    // After the lock screen's, so that a locked screen rests first.
    const { assert!(DEFAULT_AFTER_S > crate::lock::DEFAULT_IDLE_S) };
}

#[test]
fn refusals_say_what_to_do() {
    let e = LinkError::Saver(SaverError::Invalid);
    assert_eq!(e.to_string(), SaverError::Invalid.to_string());
    assert!(LinkError::NotRunning.to_string().contains("not running"));
}
