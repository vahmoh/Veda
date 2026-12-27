// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `wlan::policy`.

use super::*;
use alloc::string::String;
use alloc::vec;

fn bss(n: u8, ssid: &str, security: Security, channel: u8, signal_dbm: i8) -> Bss {
    Bss {
        bssid: [2, 0, 0, 0, 0, n],
        ssid: ssid.as_bytes().to_vec(),
        channel,
        signal_dbm,
        beacon_interval: 100,
        capability: 0,
        rates: vec![],
        rsne: None,
        rsnx: None,
        security,
        pmf: 0,
        h2e: false,
        seen_ms: 0,
    }
}

fn profile(ssid: &str, security: Security) -> Profile {
    Profile {
        ssid: ssid.as_bytes().to_vec(),
        security,
        passphrase: (security != Security::Open).then(|| String::from("password123")),
        auto_connect: true,
        hidden: false,
        sae_used: false,
        last_connected: 0,
    }
}

#[test]
fn security_downgrades_are_refused() {
    use Security::*;
    // Open profiles only match open networks and vice versa.
    assert!(security_compatible(Open, false, Open));
    assert!(!security_compatible(Open, false, Wpa2Personal));
    for saved in [Wpa2Personal, Wpa3Personal, Wpa2Wpa3Personal] {
        assert!(!security_compatible(saved, false, Open), "{saved:?} via open");
        assert!(!security_compatible(saved, false, Wep));
        assert!(!security_compatible(saved, false, WpaTkip));
        assert!(!security_compatible(saved, false, Enterprise));
    }
    // WPA2 profiles accept transition mode; WPA3 profiles refuse WPA2.
    assert!(security_compatible(Wpa2Personal, false, Wpa2Personal));
    assert!(security_compatible(Wpa2Personal, false, Wpa2Wpa3Personal));
    assert!(!security_compatible(Wpa2Personal, false, Wpa3Personal));
    assert!(security_compatible(Wpa3Personal, false, Wpa3Personal));
    assert!(security_compatible(Wpa3Personal, false, Wpa2Wpa3Personal));
    assert!(!security_compatible(Wpa3Personal, false, Wpa2Personal));
    // Once WPA3 has been used, WPA2-only access points are refused.
    assert!(security_compatible(Wpa2Wpa3Personal, false, Wpa2Personal));
    assert!(!security_compatible(Wpa2Wpa3Personal, true, Wpa2Personal));
    assert!(!security_compatible(Wpa2Personal, true, Wpa2Personal));
    assert!(security_compatible(Wpa2Personal, true, Wpa2Wpa3Personal));
}

#[test]
fn the_strongest_compatible_access_point_is_chosen() {
    let p = profile("Home", Security::Wpa2Personal);
    let seen = vec![
        bss(1, "Home", Security::Wpa2Personal, 1, -70),
        bss(2, "Home", Security::Wpa2Personal, 36, -64),
        bss(3, "Home", Security::Open, 6, -30),
        bss(4, "Other", Security::Wpa2Personal, 11, -20),
        bss(5, "Home", Security::Wpa2Personal, 11, -90),
    ];
    assert_eq!(best_for(&p, &seen).unwrap().bssid[5], 2);
    // 5 GHz gets a small bonus: -66 at 5 GHz beats -63 at 2.4 GHz.
    let seen2 = vec![bss(1, "Home", Security::Wpa2Personal, 1, -63), bss(2, "Home", Security::Wpa2Personal, 36, -66)];
    assert_eq!(best_for(&p, &seen2).unwrap().bssid[5], 2);
    // Too weak.
    assert!(best_for(&p, &seen[4..]).is_none());
}

#[test]
fn hidden_networks_match_hidden_access_points() {
    let mut p = profile("Secret", Security::Wpa2Personal);
    let seen = vec![bss(1, "", Security::Wpa2Personal, 6, -60), bss(2, "", Security::Open, 1, -40)];
    assert!(best_for(&p, &seen).is_none());
    p.hidden = true;
    assert_eq!(best_for(&p, &seen).unwrap().bssid[5], 1);
}

#[test]
fn choice_respects_auto_connect_backoff_and_recency() {
    let mut a = profile("A", Security::Wpa2Personal);
    let mut b = profile("B", Security::Open);
    let seen = vec![bss(1, "A", Security::Wpa2Personal, 1, -70), bss(2, "B", Security::Open, 6, -50)];
    let mut backoff = BTreeMap::new();
    // Equal recency: the better access point wins.
    assert_eq!(choose(&[a.clone(), b.clone()], &seen, &backoff, 0).unwrap().0, 1);
    // The more recently used network wins.
    a.last_connected = 100;
    assert_eq!(choose(&[a.clone(), b.clone()], &seen, &backoff, 0).unwrap().0, 0);
    // A network that just failed waits for its retry time.
    let mut bo = Backoff::default();
    bo.failed(1000);
    backoff.insert(a.ssid.clone(), bo);
    assert_eq!(choose(&[a.clone(), b.clone()], &seen, &backoff, 1500).unwrap().0, 1);
    assert_eq!(choose(&[a.clone(), b.clone()], &seen, &backoff, 3000).unwrap().0, 0);
    // Networks without auto-connect are never chosen.
    b.auto_connect = false;
    assert_eq!(choose(&[b.clone()], &seen, &BTreeMap::new(), 0), None);
}

#[test]
fn a_passphrase_never_goes_to_an_open_access_point() {
    use Security::*;
    // The user picked a protected network and typed its password: an
    // open access point of the same name is an evil twin.
    for wanted in [None, Some(Wpa2Personal), Some(Wpa3Personal), Some(Wpa2Wpa3Personal)] {
        assert!(!may_join(wanted, false, true, Open), "{wanted:?}");
        assert!(may_join(wanted, false, true, Wpa2Wpa3Personal), "{wanted:?}");
    }
    assert!(may_join(None, false, true, Wpa2Personal));
    assert!(may_join(None, false, true, Wpa3Personal));
    assert!(!may_join(Some(Wpa3Personal), false, true, Wpa2Personal));
    // Without a password only open networks.
    assert!(may_join(None, false, false, Open));
    assert!(may_join(Some(Open), false, false, Open));
    assert!(!may_join(None, false, false, Wpa2Personal));
    assert!(!may_join(Some(Open), false, true, Open));
    assert!(!may_join(None, false, true, Wep) && !may_join(None, false, false, Owe));
}

#[test]
fn refusals_wait_longer_but_not_for_ever() {
    let mut b = Backoff::default();
    b.refused(0);
    assert!(!b.ready(59_999) && b.ready(60_000));
    for _ in 0..10 {
        b.refused(0);
    }
    assert_eq!(b.next_ms, 3_600_000);
    // Other failures never shorten the wait.
    b.failed(0);
    assert_eq!(b.next_ms, 3_600_000);
}

#[test]
fn backoff_grows_and_is_capped() {
    let mut b = Backoff::default();
    let mut delays = vec![];
    for _ in 0..10 {
        b.failed(0);
        delays.push(b.next_ms);
    }
    assert_eq!(&delays[..6], &[2_000, 4_000, 8_000, 16_000, 32_000, 60_000]);
    assert!(delays[6..].iter().all(|&d| d == 60_000));
    assert!(!b.ready(59_999) && b.ready(60_000));
}

#[test]
fn roaming_needs_a_weak_signal_and_a_clearly_better_access_point() {
    let p = profile("Home", Security::Wpa2Personal);
    let me = [2, 0, 0, 0, 0, 1];
    let seen = vec![
        bss(1, "Home", Security::Wpa2Personal, 1, -80),
        bss(2, "Home", Security::Wpa2Personal, 11, -71),
        bss(3, "Home", Security::Wpa2Personal, 6, -65),
        bss(4, "Home", Security::Open, 36, -40),
    ];
    assert!(roam_target(&p, &me, -60, &seen).is_none(), "signal still good");
    assert_eq!(roam_target(&p, &me, -80, &seen).unwrap().bssid[5], 3);
    assert!(roam_target(&p, &me, -74, &seen[..2]).is_none(), "not 10 dB better");
}
