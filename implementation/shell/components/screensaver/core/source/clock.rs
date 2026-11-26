// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Where the time shows over a screensaver, when the user asks for it:
//! the time large and the date under it, as on the lock screen, but small
//! enough to leave the screensaver its screen, and moving.
//!
//! It stays in one place for a minute, as the minute it shows lasts, then
//! fades out as the minute ends and in again elsewhere as the next begins:
//! a clock that never moved would mark the screen where it stands (as
//! screensavers were first made to prevent), and one that crept along
//! would draw the eye. Each minute's place is drawn from the minute, well
//! inside the screen and away from the last.

use crate::noise::hash;

/// How long the time takes to fade out at the end of a minute, and in at
/// the start of the next (seconds).
pub const FADE_S: f32 = 0.8;

/// The size of the time's figures on an `h`-pixel screen (the date's is
/// [`DATE_SCALE`] of it).
pub fn size(h: i32) -> f32 {
    (h as f32 / 9.0).clamp(18.0, 220.0)
}

/// The date's size, relative to the time's.
pub const DATE_SCALE: f32 = 0.22;

/// Where the time shows on a `w` x `h` screen during `minute` (minutes
/// since the epoch): the centre of the time's line, kept well inside the
/// screen.
pub fn place(w: i32, h: i32, minute: u64) -> (f32, f32) {
    let spot = |m: u64| {
        let r = hash(m as u32 ^ (m >> 32) as u32 ^ 0x5EED_C10C);
        // A grid of 3 x 3 places, each moved a little: not the same one
        // two minutes running.
        let cell = r % 9;
        let jx = ((r >> 8) & 0xFF) as f32 / 255.0 - 0.5;
        let jy = ((r >> 16) & 0xFF) as f32 / 255.0 - 0.5;
        (cell, jx, jy)
    };
    let (mut cell, jx, jy) = spot(minute);
    let (last, ..) = spot(minute.wrapping_sub(1));
    if cell == last {
        cell = (cell + 4) % 9;
    }
    let (col, row) = ((cell % 3) as f32, (cell / 3) as f32);
    // From a quarter of the way in to three quarters across, and from a
    // quarter to two thirds down (the date goes under it).
    let u = 0.27 + col * 0.23 + jx * 0.06;
    let v = 0.26 + row * 0.2 + jy * 0.05;
    (u * w as f32, v * h as f32)
}

/// How much of the time shows `s` seconds into its minute (0 to 1): fading
/// in at its start and out at its end.
pub fn alpha(s: f32) -> f32 {
    let fade_in = (s / FADE_S).clamp(0.0, 1.0);
    let fade_out = ((60.0 - s) / FADE_S).clamp(0.0, 1.0);
    let a = fade_in.min(fade_out);
    a * a * (3.0 - 2.0 * a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_time_stays_well_inside_the_screen() {
        for (w, h) in [(1280, 800), (3840, 2160), (640, 480), (320, 200)] {
            let s = size(h);
            for minute in 0..2000u64 {
                let (x, y) = place(w, h, minute);
                let half = s * 1.6;
                assert!(x - half > 0.0 && x + half < w as f32, "{w}x{h} {minute}: {x}");
                assert!(y - s > 0.0 && y + s * (1.0 + DATE_SCALE * 2.0) < h as f32, "{w}x{h} {minute}: {y}");
            }
        }
    }

    #[test]
    fn it_moves_every_minute() {
        for minute in 0..2000u64 {
            assert_ne!(place(1280, 800, minute), place(1280, 800, minute + 1));
            assert_eq!(place(1280, 800, minute), place(1280, 800, minute));
        }
    }

    #[test]
    fn it_fades_between_minutes() {
        assert_eq!(alpha(0.0), 0.0);
        assert_eq!(alpha(30.0), 1.0);
        assert_eq!(alpha(60.0), 0.0);
        assert!(alpha(FADE_S / 2.0) > 0.2 && alpha(FADE_S / 2.0) < 0.8);
        assert!(alpha(60.0 - FADE_S / 2.0) < 0.8);
    }
}
