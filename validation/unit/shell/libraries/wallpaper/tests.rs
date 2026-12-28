// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `shell_common::wallpaper`.

use super::*;

#[test]
fn a_program_shows_pictures_it_reaches_itself() {
    let alice = "/home/alice";
    for ok in ["/home/alice/Pictures/a.jpg", "/system/wallpapers/dunes.jpg", "/tmp/x.png", PROCEDURAL] {
        assert!(may_show(false, alice, ok), "{ok}");
    }
    for not in [
        "/home/user/Pictures/private.jpg",
        "/home/alice/../user/Pictures/private.jpg",
        "/home/alicex/a.jpg",
        "/home/.private/agent/x",
        "/home/alice",
        "/system",
        "/elsewhere/a.jpg",
    ] {
        assert!(!may_show(false, alice, not), "{not}");
    }
    // A program of no account's home reaches no home's; a system
    // service shows any.
    assert!(!may_show(false, "", "/home/user/a.jpg") && may_show(false, "", "/system/wallpapers/a.jpg"));
    assert!(may_show(true, "", "/home/user/Pictures/a.jpg"));
}

#[test]
fn a_remembered_wallpaper_outside_what_the_account_reaches_is_passed_over() {
    let home = "/home/alex";
    let kept = |path: &str| chosen_path(home, path.as_bytes().to_vec());
    assert_eq!(kept("/home/alex/Pictures/sea.jpg").as_deref(), Some("/home/alex/Pictures/sea.jpg"));
    assert_eq!(kept("/system/wallpapers/hills.jpg").as_deref(), Some("/system/wallpapers/hills.jpg"));
    assert_eq!(kept(PROCEDURAL).as_deref(), Some(PROCEDURAL));
    // Another account's picture, and a way round to it.
    assert_eq!(kept("/home/sam/Pictures/private.jpg"), None);
    assert_eq!(kept("/home/alex/../sam/Pictures/private.jpg"), None);
    assert_eq!(chosen_path(home, [0xff, 0xfe].to_vec()), None);
}

#[test]
fn the_procedural_wallpaper_fills_the_screen_the_same_every_time() {
    let a = Wallpaper::procedural(64, 40);
    assert_eq!((a.image.width, a.image.height), (64, 40));
    assert_eq!((a.blurred.width, a.blurred.height), (64, 40));
    assert!(a.image.pixels.iter().all(|p| p >> 24 == 0xFF), "opaque");
    assert_eq!(a.path, PROCEDURAL);
    assert!(a.image.pixels == Wallpaper::procedural(64, 40).image.pixels);
}

#[test]
fn the_blurred_copy_is_the_pictures_size_and_soft() {
    // A white square on black: blurred, its edge spreads.
    let mut b = Bitmap::filled(80, 48, 0xFF00_0000);
    for y in 16..32 {
        for x in 32..48 {
            b.pixels[(y * 80 + x) as usize] = 0xFFFF_FFFF;
        }
    }
    let wp = Wallpaper::from_bitmap("square.png", b);
    assert_eq!((wp.blurred.width, wp.blurred.height), (80, 48));
    let level = |x: i32, y: i32| wp.blurred.get(x, y) & 0xFF;
    assert!(level(40, 24) > level(26, 24) && level(26, 24) > 0, "{} {}", level(40, 24), level(26, 24));
}
