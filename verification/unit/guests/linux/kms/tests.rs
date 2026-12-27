// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `kms`.

use super::*;

fn mode(width: u16, height: u16, hz: u32, preferred: bool) -> ModeInfo {
    let mut m = ModeInfo::default();
    (m.hdisplay, m.vdisplay, m.vrefresh) = (width, height, hz);
    if preferred {
        m.kind |= drm::MODE_TYPE_PREFERRED;
    }
    m
}

fn place(x: u32, y: u32, width: u32, height: u32) -> Place {
    Place { x, y, width, height }
}

#[test]
fn a_mode_of_the_pictures_size_shows_them_whole() {
    let modes = [mode(1920, 1080, 60, false), mode(1280, 800, 60, false), mode(1280, 800, 75, false)];
    let (m, at) = choose(&modes, (1280, 800)).unwrap();
    assert_eq!((m.size(), m.vrefresh, at), ((1280, 800), 75, place(0, 0, 1280, 800)));
    // The display's preferred one among them, before a faster one.
    let modes = [mode(1280, 800, 75, false), mode(1280, 800, 60, true)];
    assert_eq!(choose(&modes, (1280, 800)).unwrap().0.vrefresh, 60);
}

#[test]
fn else_the_displays_own_mode_with_the_pictures_scaled() {
    // A laptop's panel: its one mode, twice the pictures' width; their
    // proportions leave rows above and below.
    let panel = [mode(3840, 2400, 60, true), mode(3840, 2400, 48, false)];
    let (m, at) = choose(&panel, (1920, 1080)).unwrap();
    assert_eq!((m.size(), m.vrefresh, at), ((3840, 2400), 60, place(0, 120, 3840, 2160)));
    assert_eq!(choose(&panel, (1920, 1200)).unwrap().1, place(0, 0, 3840, 2400));
    // Columns left and right; smaller than the pictures (1366x768 is a
    // little wider than 16:9).
    assert_eq!(fit((1280, 800), (1920, 1080)), place(96, 0, 1728, 1080));
    assert_eq!(fit((1920, 1080), (1366, 768)), place(0, 0, 1365, 768));
    // No preferred mode: the largest.
    let monitor = [mode(1024, 768, 60, false), mode(2560, 1440, 60, false), mode(1920, 1080, 60, false)];
    assert_eq!(choose(&monitor, (1280, 800)).unwrap().0.size(), (2560, 1440));
}

#[test]
fn nothing_to_show_in_no_mode() {
    assert!(choose(&[], (1280, 800)).is_none());
    assert!(choose(&[mode(1280, 800, 60, true)], (0, 800)).is_none());
}
