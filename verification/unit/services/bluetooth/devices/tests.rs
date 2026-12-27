// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `bluetoothd::devices`.

use super::*;
use alloc::vec;

fn eir(name: Option<&str>, complete: bool) -> Eir {
    Eir {
        name: name.map(String::from),
        name_complete: complete,
        class: Some(Class(0x240404)),
        uuids: vec![bluetooth::uuid::Uuid::from_u16(service::AUDIO_SINK)],
        appearance: None,
        tx_power: None,
    }
}

#[test]
fn ids_stay_with_their_addresses() {
    let mut d = Devices::new();
    let a = d.id(&[1; 6]).unwrap();
    let b = d.id(&[2; 6]).unwrap();
    assert_ne!(a, b);
    assert_eq!(d.id(&[1; 6]), Some(a));
    assert_eq!(d.address(b), Some([2; 6]));
    assert_eq!(d.address(999), None);
}

#[test]
fn devices_found_say_more_as_they_answer() {
    let mut d = Devices::new();
    let (id, changed) = d.heard(&[1; 6], -50, &eir(None, false), false, 0).unwrap();
    assert!(changed);
    let f = d.found(&[1; 6]).unwrap();
    assert!(f.audio() && f.name.is_none());
    // Its name: a change; the same answer again with a signal a little
    // stronger: none.
    assert_eq!(d.heard(&[1; 6], -50, &eir(Some("WH-1000XM4"), true), false, 10), Some((id, true)));
    assert_eq!(d.heard(&[1; 6], -52, &eir(Some("WH-1000XM4"), true), false, 20), Some((id, false)));
    // A shortened name does not replace the complete one.
    d.heard(&[1; 6], -52, &eir(Some("WH"), false), false, 30);
    assert_eq!(d.found(&[1; 6]).unwrap().name.as_deref(), Some("WH-1000XM4"));
    // An unknown signal reads as very weak.
    d.heard(&[2; 6], 127, &eir(None, false), false, 0);
    assert_eq!(d.found(&[2; 6]).unwrap().rssi, -100);
}

#[test]
fn what_is_kept_is_bounded_and_ages() {
    let mut d = Devices::new();
    for i in 0..MAX_FOUND + 10 {
        let a = [0, 0, 0, 0, (i >> 8) as u8, i as u8];
        d.heard(&a, -60, &eir(None, false), false, i as u64).unwrap();
    }
    assert_eq!(d.all_found().count(), MAX_FOUND);
    // The oldest went first.
    assert!(d.found(&[0, 0, 0, 0, 0, 0]).is_none());
    let last = MAX_FOUND as u64 + 9;
    // All are too old by then, but the one kept.
    let gone = d.expire(last + FOUND_FOR_MS, |a| a[5] == 100);
    assert_eq!(gone.len(), MAX_FOUND - 1);
    assert!(d.found(&[0, 0, 0, 0, 0, 100]).is_some());
}

#[test]
fn a_flood_of_addresses_takes_no_one_s_id() {
    let mut d = Devices::new();
    // A paired device, listed now and then, and one met once.
    let (paired, once) = (d.id(&[1; 6]).unwrap(), d.id(&[2; 6]).unwrap());
    let mut last = once;
    for i in 0..5 * MAX_IDS {
        let id = d.id(&[3, 0, 0, 0, (i >> 8) as u8, i as u8]).expect("an id for each");
        // Never one that another had.
        assert!(id > last);
        last = id;
        if i % 100 == 0 {
            assert_eq!(d.id(&[1; 6]), Some(paired));
        }
    }
    assert_eq!(d.address(paired), Some([1; 6]));
    assert_eq!(d.address(once), None);
    assert!(d.ids.len() <= MAX_IDS);
    // Numbers do not come round.
    d.next_id = u32::MAX;
    assert_eq!(d.id(&[4; 6]), None);
    assert_eq!(d.id(&[1; 6]), Some(paired));
}

#[test]
fn names_hide_addresses() {
    let hidden = |name: &str| without_address(String::from(name));
    assert_eq!(hidden("Device 00:1B:66:AA:BB:CC"), "Unnamed device");
    assert_eq!(hidden("00:1b:66:aa:bb:cc"), "Unnamed device");
    for name in ["WH-1000XM4", "", "Kitchen 10:30:00", "00:1B:66:AA:BB", "Oreillettes d\u{2019}\u{c9}lodie"] {
        assert_eq!(hidden(name), name);
    }
}
