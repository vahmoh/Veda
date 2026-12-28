// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `proto::display`.

use alloc::vec::Vec;

use ipc::{Decode, Decoder, Encode, Encoder};

use super::*;

fn roundtrip<T: Encode + Decode>(v: T) -> T {
    let mut e = Encoder::new();
    v.encode(&mut e);
    let mut d = Decoder::new(&e.bytes, Vec::new());
    let out = T::decode(&mut d).unwrap();
    d.finish().unwrap();
    out
}

#[test]
fn the_workspace_says_what_it_is_on_the_wire() {
    assert_eq!(roundtrip(WindowKind::Workspace), WindowKind::Workspace);
    let mut spec = WindowSpec::new("Workspace", 1280, 800);
    spec.kind = WindowKind::Workspace;
    assert_eq!(roundtrip(spec.clone()), spec);
    assert_eq!(roundtrip(WindowEvent::ModeKey {}), WindowEvent::ModeKey {});
    assert_eq!(roundtrip(WindowEvent::Covered { covered: true }), WindowEvent::Covered { covered: true });
}

#[test]
fn the_screensaver_says_what_it_is_on_the_wire() {
    for on in [false, true] {
        assert_eq!(roundtrip(SaverNotice::Changed { on }), SaverNotice::Changed { on });
    }
    assert_eq!(roundtrip(WindowKind::Saver), WindowKind::Saver);
    let mut spec = WindowSpec::new("Screensaver", 1280, 800);
    spec.kind = WindowKind::Saver;
    assert_eq!(roundtrip(spec.clone()), spec);
}
