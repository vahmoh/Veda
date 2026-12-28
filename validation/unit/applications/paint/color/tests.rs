// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `paint::color`.

use super::*;

#[test]
fn hsv_round_trips() {
    for rgb in [0xFF0000, 0x00FF00, 0x0000FF, 0x123456, 0xFFFFFF, 0x000000, 0x808080, 0xFF8C00] {
        let c = Color::hex(rgb);
        assert_eq!(Hsv::of(c).to_color(255), c, "{rgb:06x}");
    }
    let h = Hsv::of(Color::hex(0x00FF00));
    assert_eq!((h.h, h.s, h.v), (120.0, 1.0, 1.0));
    assert_eq!(Hsv { h: 240.0, s: 1.0, v: 0.5 }.to_color(128), Color::rgba(0, 0, 128, 128));
    assert_eq!(Hsv { h: 360.0, s: 1.0, v: 1.0 }.to_color(255), Color::hex(0xFF0000));
}

#[test]
fn colours_by_name_and_number() {
    assert_eq!(parse("red"), Some(Color::hex(0xFF0000)));
    assert_eq!(parse("Dark Blue"), Some(Color::hex(0x00008B)));
    assert_eq!(parse("darkblue"), Some(Color::hex(0x00008B)));
    assert_eq!(parse("sky-blue"), Some(Color::hex(0x87CEEB)));
    assert_eq!(parse("#FFF"), Some(Color::WHITE));
    assert_eq!(parse("1e90ff"), Some(Color::hex(0x1E90FF)));
    assert_eq!(parse("#11223380"), Some(Color::rgba(0x11, 0x22, 0x33, 0x80)));
    assert_eq!(parse("rgb(10, 20, 30)"), Some(Color::rgb(10, 20, 30)));
    assert_eq!(parse("transparent"), Some(Color::TRANSPARENT));
    assert_eq!(parse("rgb(300, 0, 0)"), None);
    assert_eq!(parse("plaid"), None);
    assert_eq!(parse("#12345"), None);
    assert_eq!(hex(Color::hex(0x1E90FF)), "#1E90FF");
    assert_eq!(hex(Color::rgba(1, 2, 3, 4)), "#01020304");
    assert_eq!(name(Color::hex(0xFE0101)), "red");
    assert_eq!(name(Color::hex(0x05008A)), "dark blue");
    assert_eq!(name(Color::TRANSPARENT), "transparent");
}

#[test]
fn premultiplied_pixels() {
    assert_eq!(premultiplied(Color::hex(0xFF0000), 255), 0xFFFF_0000);
    assert_eq!(premultiplied(Color::hex(0xFF0000), 128), 0x8080_0000);
    for px in [0xFF12_3456, 0x8040_2010, 0x0000_0000, 0x0101_0101] {
        assert_eq!(gfx::color::premultiply(unpremultiply(px)), px, "{px:08x}");
    }
    assert_eq!(unpremultiply(0x8080_0000), 0x80FF_0000);
    assert_eq!(distance(0xFF10_2030, 0xFF10_2035), 5);
    assert_eq!(distance(0x0000_0000, 0xFF00_0000), 255);
}
