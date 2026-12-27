// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `proto::lock`.

use alloc::string::ToString;
use alloc::vec::Vec;

use ipc::{Decode, Decoder, Encode, Encoder};

use super::*;
use crate::display::LockNotice;

fn roundtrip<T: Encode + Decode>(v: T) -> T {
    let mut e = Encoder::new();
    v.encode(&mut e);
    let mut d = Decoder::new(&e.bytes, Vec::new());
    let out = T::decode(&mut d).unwrap();
    d.finish().unwrap();
    out
}

#[test]
fn the_lock_says_what_it_is_on_the_wire() {
    let s = LockStatus { password: true, locked: true };
    assert_eq!(roundtrip(s), s);
    for locked in [false, true] {
        assert_eq!(roundtrip(LockNotice::Changed { locked }), LockNotice::Changed { locked });
    }
    let refused: Result<(), LockError> = Err(LockError::Unavailable);
    assert_eq!(roundtrip(refused), refused);
    for idle in [Ok(1800), Err(LockError::Denied), Err(LockError::Invalid)] {
        let idle: Result<u32, LockError> = idle;
        assert_eq!(roundtrip(idle), idle);
    }
}

#[test]
fn the_default_time_is_one_settings_offers() {
    assert!(IDLE_CHOICES_S.contains(&DEFAULT_IDLE_S));
    // Never, then shortest first, as Settings shows them.
    assert_eq!(IDLE_CHOICES_S[0], 0);
    assert!(IDLE_CHOICES_S.windows(2).all(|w| w[0] < w[1]));
}

#[test]
fn refusals_say_what_to_do() {
    assert!(LockError::Invalid.to_string().contains("Settings offers"));
    let e = LinkError::Lock(LockError::Denied);
    assert_eq!(e.to_string(), LockError::Denied.to_string());
}
