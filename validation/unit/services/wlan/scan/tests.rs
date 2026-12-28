// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `wlan::scan`.

use super::*;
use crate::ap::ap_rsne;
use crate::frame::capab;

fn beacon(ssid: &[u8], channel: u8, rsne: Option<Vec<u8>>) -> Vec<u8> {
    let mut b = ie::Builder::new().ssid(ssid).rates(&ie::RATES_G).ds_channel(channel);
    let mut cap = capab::ESS;
    if let Some(r) = &rsne {
        b = b.raw(r);
        cap |= capab::PRIVACY;
    }
    let body = BeaconBody::build(1, 100, cap, &b.build());
    frame::management(mgmt::BEACON, &frame::BROADCAST, &[2, 0, 0, 0, 0, 9], &[2, 0, 0, 0, 0, 9], 1, &body)
}

#[test]
fn beacons_become_bss_descriptions() {
    let rsne = ap_rsne(Security::Wpa3Personal, false).unwrap().element();
    let b = parse_bss(&beacon(b"VedaNet", 6, Some(rsne.clone())), 1, -50, 10).unwrap();
    assert_eq!(b.ssid, b"VedaNet");
    assert_eq!((b.channel, b.signal_dbm, b.security, b.pmf), (6, -50, Security::Wpa3Personal, 2));
    assert_eq!(b.rsne, Some(rsne));
    let open = parse_bss(&beacon(b"Cafe", 11, None), 11, -70, 0).unwrap();
    assert_eq!(open.security, Security::Open);
    let hidden = parse_bss(&beacon(b"", 1, None), 1, -60, 0).unwrap();
    assert!(hidden.hidden());
    // An unparsable RSN element is not mistaken for an open network.
    let weird = parse_bss(&beacon(b"Odd", 1, Some(alloc::vec![48, 2, 9, 9])), 1, -60, 0).unwrap();
    assert!(!weird.security.supported());
    assert!(parse_bss(&probe_request(&[2; 6], None, 1, 1), 1, -40, 0).is_none());
}
