// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `ui::app`.

use super::*;

#[test]
fn a_wait_wakes_for_the_signals_waited_for_alone() {
    let item = |signals, observed| WaitItem { handle: 0, signals, observed, ..Default::default() };
    let link = signals::READABLE | signals::PEER_CLOSED;
    // A channel with nothing to read is writable: no reason to wake.
    assert!(!woke(&item(link, signals::WRITABLE)));
    assert!(woke(&item(link, signals::WRITABLE | signals::READABLE)));
    assert!(woke(&item(link, signals::PEER_CLOSED)));
    assert!(!woke(&item(signals::SIGNALED, 0)));
}
