// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `net::link`.

use std::cell::Cell;

use super::*;

/// The carrier rises while the attach waits for the service, as
/// virtio_net's does just after the card is switched on: the service
/// was told the link is down, and is told it is up as the session
/// starts.
#[test]
fn a_carrier_that_rises_while_the_card_attaches_is_told() {
    let carrier = Cell::new(false);
    let rise = |up| {
        carrier.set(true);
        Ok::<_, ()>(up)
    };
    let (attached_up, mut link) = Reported::attach(|| carrier.get(), rise).unwrap();
    assert!(!attached_up, "the attach told the service the link is down");
    assert_eq!(link.change(carrier.get()), Some(true), "the session tells it the link is up");
    assert_eq!(link.change(carrier.get()), None, "once");
}

#[test]
fn each_change_is_told_once() {
    let (attached_up, mut link) = Reported::attach(|| true, Ok::<_, ()>).unwrap();
    assert!(attached_up);
    let told = [true, false, false, true, true].map(|up| link.change(up));
    assert_eq!(told, [None, Some(false), None, Some(true), None]);
}

#[test]
fn a_failed_attach_has_no_session() {
    let failed = Reported::attach(|| true, |_| Err::<(), _>("no service"));
    assert!(matches!(failed, Err("no service")));
}
