// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `models::patience`.

use super::*;

const SILENCE: Duration = Duration::from_secs(600);
const ENDING: Duration = Duration::from_secs(15);

#[test]
fn a_program_that_says_nothing_is_told_to_stop_then_ended() {
    let start = Instant::now();
    let at = |seconds| start + Duration::from_secs(seconds);
    let mut patience = Patience::new(SILENCE, ENDING, start);
    assert_eq!(patience.next(at(599), true), Next::Hear);
    // It says something, and has as long again for the next.
    patience.said(at(599));
    assert_eq!(patience.next(at(1198), true), Next::Hear);
    assert_eq!(patience.next(at(1199), true), Next::Stop);
    patience.stop(at(1199));
    assert!(patience.is_stopped());
    assert_eq!(patience.next(at(1213), true), Next::Hear);
    assert_eq!(patience.next(at(1214), true), Next::End);
}

#[test]
fn a_program_that_does_not_stop_talking_is_ended() {
    let start = Instant::now();
    let mut patience = Patience::new(SILENCE, ENDING, start);
    assert_eq!(patience.next(start, false), Next::Stop);
    patience.stop(start);
    // It says more of the answer without a pause, and is told again.
    let mut now = start;
    while patience.next(now, false) == Next::Hear {
        patience.said(now);
        patience.stop(now);
        now += Duration::from_millis(1);
    }
    assert_eq!((patience.next(now, false), now - start), (Next::End, ENDING));
}
