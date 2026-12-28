// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `wifi::mlme`.

use rustix::event::{PollFd, PollFlags, poll};
use wlanmlme_ctl::Server;

use super::*;
use crate::nl80211::linux::{OURS, SILENT};

const HOME: [u8; 6] = [2, 0, 0, 0, 0, 1];

/// A radio that is on, with a stand-in for Linux.
fn radio() -> Radio {
    let dev = Interface {
        name: "wlan0".into(),
        index: 3,
        link_type: 1,
        mac: OURS,
        mtu: 1500,
        phy: Some("phy0".into()),
        wireless: true,
        driver: "test".into(),
        location: "virtual".into(),
    };
    let info = PhyInfo { driver: "test".into(), location: "virtual".into(), mac: OURS, channels: Vec::new(), caps: 0 };
    let nothing = File::open("/dev/null").expect("a file");
    let mut radio = Radio::new(dev, Nl80211::for_tests(), nothing, info, vec![2412], 4);
    radio.powered = true;
    radio
}

/// Takes in what Linux reports until the service has something to hear:
/// a frame of type `kind`, and nothing else.
fn hears_only(radio: &mut Radio, kind: u8) {
    while radio.out.is_empty() {
        for e in radio.nl.events().expect("events") {
            radio.linux_event(e);
        }
        if radio.out.is_empty() {
            let wait = guest_sys::poll_timeout(5000);
            let ready = poll(&mut [PollFd::new(&radio.nl, PollFlags::IN)], wait.as_ref());
            assert_eq!(ready, Ok(1), "Linux has nothing more to report");
        }
    }
    assert!(matches!(&radio.out[..], [Out::Frame(f, _)] if f[0] == kind), "something else than {kind:#x}");
    radio.out.clear();
}

/// Authenticates with `bssid`, and asks for the association.
fn join(radio: &mut Radio, bssid: [u8; 6]) {
    let ssid = || Bytes(b"Veda".to_vec());
    let open_system = Bytes(vec![0, 0, 1, 0, 0, 0]);
    radio.authenticate(bssid, Band::Ghz2, 1, ssid(), open_system).expect("an authentication");
    hears_only(radio, 0xB0);
    radio.associate(bssid, Band::Ghz2, 1, ssid(), Bytes(Vec::new()), false).expect("an association");
}

#[test]
fn joining_again_is_not_ended_by_the_last_time_s_end() {
    let mut radio = radio();
    // The network it is on already, again; and another access point's.
    for bssid in [HOME, HOME, [2, 0, 0, 0, 0, 2], HOME] {
        join(&mut radio, bssid);
        hears_only(&mut radio, 0x10);
        assert_eq!(radio.phase, Phase::Associated);
    }
    // One that does not answer the association is not waited for.
    for bssid in [SILENT, SILENT, HOME] {
        join(&mut radio, bssid);
    }
    hears_only(&mut radio, 0x10);
    assert_eq!(radio.phase, Phase::Associated);
}

#[test]
fn a_channel_is_its_frequency() {
    assert_eq!(channel_of(2412), Some((Band::Ghz2, 1)));
    assert_eq!(channel_of(2484), Some((Band::Ghz2, 14)));
    assert_eq!(channel_of(5180), Some((Band::Ghz5, 36)));
    assert_eq!(channel_of(5955), None);
    assert_eq!(channel_of(0), None);
    for (band, channel) in [(Band::Ghz2, 1), (Band::Ghz2, 13), (Band::Ghz2, 14), (Band::Ghz5, 36), (Band::Ghz5, 165)] {
        assert_eq!(channel_of(freq_of(band, channel)), Some((band, channel)));
    }
}

#[test]
fn what_a_scan_heard_is_a_beacon_or_a_probe_response() {
    let b = Bss {
        bssid: [2, 0, 0, 0, 0, 1],
        freq: 2412,
        signal_dbm: -40,
        tsf: 0x0102_0304_0506_0708,
        interval: 100,
        capability: 0x0431,
        age_ms: 0,
        probe_ies: None,
        beacon_ies: None,
    };
    let ies = [0, 4, b'V', b'e', b'd', b'a'];
    let beacon = scan_frame(&b, [0xFF; 6], &ies, false);
    assert_eq!(beacon[0], 0x80);
    assert_eq!((&beacon[4..10], &beacon[10..16], &beacon[16..22]), (&[0xFF; 6][..], &b.bssid[..], &b.bssid[..]));
    assert_eq!(&beacon[24..32], &b.tsf.to_le_bytes());
    assert_eq!(&beacon[32..34], &100u16.to_le_bytes());
    assert_eq!(&beacon[34..36], &0x0431u16.to_le_bytes());
    assert_eq!(&beacon[36..], &ies);
    let probe = scan_frame(&b, [2, 0, 0, 0, 0, 9], &ies, true);
    assert_eq!((probe[0], &probe[4..10]), (0x50, &[2, 0, 0, 0, 0, 9][..]));
}
