// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `posix::epoll`.

use super::*;
use crate::linux::epoll::{ET, HUP, IN, OUT};

#[test]
fn level_triggered_registrations_are_reported_while_ready() {
    assert!(reported(IN, IN, IN, false));
    assert!(reported(IN | OUT, OUT, OUT, false));
    assert!(!reported(IN, 0, IN, true));
}

#[test]
fn edge_triggered_ones_when_ready_anew_or_changed() {
    // Ready for the first time, or for something more.
    assert!(reported(ET | IN, IN, 0, false));
    assert!(reported(ET | IN | OUT, IN | OUT, IN, false));
    // A hang-up is news, whatever was asked.
    assert!(reported(ET | IN, IN | HUP, IN, false));
    // Still ready, and nothing changed: nothing to say.
    assert!(!reported(ET | IN, IN, IN, false));
    assert!(!reported(ET | IN | OUT, OUT, IN | OUT, false));
    // Ready, and changed since (an eventfd written to again, a program
    // met it not ready): reported again.
    assert!(reported(ET | IN, IN, IN, true));
    // Not ready: never.
    assert!(!reported(ET | IN, 0, 0, true));
}

#[test]
fn events_are_laid_out_as_linux_has_them() {
    let e = EpollEvent { events: IN | ET, data: 0x1122_3344_5566_7788 };
    // SAFETY: plain old data of its size.
    let bytes: [u8; 12] = unsafe { core::mem::transmute(e) };
    assert_eq!(&bytes[..4], &(IN | ET).to_ne_bytes());
    assert_eq!(&bytes[4..], &0x1122_3344_5566_7788u64.to_ne_bytes());
}
