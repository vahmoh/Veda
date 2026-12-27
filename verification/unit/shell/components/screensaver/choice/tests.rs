// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `screensaver::choice`.

use super::*;

#[test]
fn a_choice_outlives_a_restart() {
    for k in KINDS.iter().map(|k| k.id).chain([SHUFFLE]) {
        for after_s in AFTER_CHOICES_S {
            for clock in [false, true] {
                let c = SaverChoice { saver: k.into(), after_s, clock };
                assert_eq!(acceptable(&c), Ok(()));
                assert_eq!(parse(&record(&c)), c);
            }
        }
    }
    assert_eq!(record(&default()), "saver=ribbons\nafter=600\nclock=0\n");
}

#[test]
fn only_what_is_offered_is_taken() {
    let c = |saver: &str, after_s| SaverChoice { saver: saver.into(), after_s, clock: false };
    assert_eq!(acceptable(&c("nonesuch", 600)), Err(SaverError::Invalid));
    assert_eq!(acceptable(&c("", 600)), Err(SaverError::Invalid));
    assert_eq!(acceptable(&c("ribbons", 601)), Err(SaverError::Invalid));
    assert_eq!(acceptable(&c("ribbons", u32::MAX)), Err(SaverError::Invalid));
    assert!(acceptable(&c(DEFAULT_SAVER, DEFAULT_AFTER_S)).is_ok());
}

#[test]
fn records_read_back_are_checked_part_by_part() {
    // Damaged: as by default.
    for damaged in ["", "\n", "garbage", "saver", "=", "saver=\nafter=\nclock=", "after=-1", "clock=yes"] {
        assert_eq!(parse(damaged), default(), "{damaged:?}");
    }
    // What can be read is kept, the rest is as by default.
    let c = parse("saver=nonesuch\nafter=60\nclock=1\n");
    assert_eq!((c.saver.as_str(), c.after_s, c.clock), (DEFAULT_SAVER, 60, true));
    let c = parse(" saver = halo \nafter=61\n");
    assert_eq!((c.saver.as_str(), c.after_s), ("halo", DEFAULT_AFTER_S));
}

#[test]
fn shuffle_never_shows_the_same_one_twice_running() {
    let mut rng = Rng::new(3);
    let mut last: Option<&str> = None;
    let mut seen = alloc::vec::Vec::new();
    for _ in 0..200 {
        let k = pick(SHUFFLE, last, &mut rng);
        assert_ne!(Some(k.id), last);
        last = Some(k.id);
        if !seen.contains(&k.id) {
            seen.push(k.id);
        }
    }
    // Each comes round.
    assert_eq!(seen.len(), KINDS.len());
    // A name shows itself; an unknown one the default.
    assert_eq!(pick("halo", Some("halo"), &mut rng).id, "halo");
    assert_eq!(pick("nonesuch", None, &mut rng).id, DEFAULT_SAVER);
}
