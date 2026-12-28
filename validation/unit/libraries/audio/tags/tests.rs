// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `audio::tags`.

use super::*;

#[test]
fn trailer_roundtrip() {
    let mut t = Tags {
        title: "Neon\nHorizon".into(),
        artist: "Veda Studio".into(),
        album: "First Light".into(),
        genre: "Synthwave".into(),
        year: 2026,
        track: 1,
        duration_ms: 123_456,
        extra: Vec::new(),
    };
    t.set("bpm", "100");
    t.set("Bad Key", "x");
    let mut file = alloc::vec![1u8, 2, 3];
    file.extend(t.encode_trailer());
    let back = Tags::from_trailer(&file).unwrap();
    assert_eq!(back.title, "Neon Horizon");
    assert_eq!(back.artist, "Veda Studio");
    assert_eq!(back.duration_ms, 123_456);
    assert_eq!(back.year, 2026);
    assert_eq!(back.get("bpm"), Some("100"));
    assert_eq!(back.extra.len(), 1);
    assert_eq!(Tags::trailer_len(&file), Some(file.len() - 3));
}

#[test]
fn rejects_garbage() {
    assert!(Tags::from_trailer(b"").is_none());
    assert!(Tags::from_trailer(b"VTAG").is_none());
    let mut bad = alloc::vec![0u8; 4];
    bad.extend_from_slice(&1000u32.to_le_bytes());
    bad.extend_from_slice(b"VTAG");
    assert!(Tags::from_trailer(&bad).is_none());
}
