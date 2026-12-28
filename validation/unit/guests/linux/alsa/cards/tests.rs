// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `alsa::cards`.

use super::*;

/// As Linux lists a card with an audio DSP (SOF's, on an Alder Lake
/// laptop), after a GPU's HDMI audio.
const SOF: &str = "\
00-03: HDMI 0 : HDMI 0 : playback 1
01-00: HDA Analog (*) :  : playback 1 : capture 1
01-03: HDMI1 (*) : HDMI 1 : playback 1
01-06: DMIC (*) :  : capture 1
01-07: DMIC16kHz (*) :  : capture 1
01-31: HDA Analog Deep Buffer (*) :  : playback 1
";

#[test]
fn devices_are_read_as_listed() {
    let d = devices(SOF);
    assert_eq!(d.len(), 6);
    assert_eq!(d[1], Device { card: 1, device: 0, id: "HDA Analog (*)".into(), playback: true, capture: true });
    assert_eq!(d[3], Device { card: 1, device: 6, id: "DMIC (*)".into(), playback: false, capture: true });
    assert!(!d[5].capture && d[5].playback);
}

#[test]
fn the_pcs_own_sound_comes_before_a_displays() {
    let d = devices(SOF);
    // The GPU's HDMI card 0, the DSP's card 1: the DSP's codec plays.
    assert_eq!(output(&d, &[0, 1], false).map(|o| (o.card, o.device)), Some((1, 0)));
    // The GPU's alone: only once displays may play.
    assert_eq!(output(&d, &[0], false), None);
    assert_eq!(output(&d, &[0], true).map(|o| (o.card, o.device)), Some((0, 3)));
    // A card is taken once it is listed.
    assert_eq!(output(&d, &[], true), None);
}

#[test]
fn the_microphones_are_the_dsps_digital_ones() {
    let d = devices(SOF);
    assert_eq!(microphones(&d, 1).map(|m| m.device), Some(6));
    // A card without them: its first capture device; none, without.
    let hda = devices("00-00: ALC294 Analog : ALC294 Analog : playback 1 : capture 1\n");
    assert_eq!(microphones(&hda, 0).map(|m| m.device), Some(0));
    assert_eq!(microphones(&d, 0), None);
}
