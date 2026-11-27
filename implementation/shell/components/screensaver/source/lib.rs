// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The screensavers, and what the screensaver decides apart from how it
//! reaches the screen (the program, `main.rs`), so that it can be tested on
//! the host and drawn small in Settings.
//!
//! Each screensaver is a [`Saver`]: made for a screen's size and a seed, it
//! draws the whole screen as it is a given time after it started. What it
//! shows is a function of that time alone, so that a frame drawn late
//! (under emulation) shows what it should then rather than lagging, and so
//! that Settings' small preview of one moves as the screen would.
//!
//! The collection ([`KINDS`]) grows out of the system's own pictures: the
//! light of its wallpapers, set moving, and its figure.
//!
//! * [`ribbons`]: the desktop's light ribbons, weaving under a sky of
//!   stars and faint auroral rays.
//! * [`halo`]: OS1's coil from "Her", the system's figure, turning to face
//!   the viewer as the ring and back, on the splash's night.
//! * [`ridges`]: hills at dusk fading into haze, drifting past as from a
//!   train window, mist moving between them.
//! * [`waves`]: the pastel wallpaper's layers of colour, rising and falling
//!   as slow waves of paper.
//! * [`nebula`]: clouds of glowing gas turning slowly in deep space.
//! * [`drift`]: soft lights out of focus, rising slowly, as a city's seen
//!   through a lens at night.
//!
//! What they share: [`field`], the coarse picture that soft light is drawn
//! as, enlarged and dithered; [`stars`]; and [`noise`], randomness that
//! repeats. [`choice`] is what the user chose and its record; [`clock`],
//! where the time shows over a screensaver, when the user asks for it.

#![no_std]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod choice;
pub mod clock;
pub mod drift;
pub mod field;
pub mod halo;
pub mod nebula;
pub mod noise;
pub mod ribbons;
pub mod ridges;
pub mod stars;
pub mod waves;

use alloc::boxed::Box;

use gfx::Canvas;

/// A screensaver (see the crate's comment).
pub trait Saver {
    /// Draws every pixel of `canvas` (the size it was made for, its origin
    /// and clip the whole of it), opaque, as the screensaver is `t` seconds
    /// after it started.
    fn draw(&mut self, canvas: &mut Canvas, t: f64);
}

/// A screensaver as Settings lists it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Kind {
    /// Its name in the record of the choice and on the wire.
    pub id: &'static str,
    /// Its name as Settings shows it.
    pub name: &'static str,
    /// What it shows, in a line.
    pub about: &'static str,
}

/// The screensavers, in the order Settings shows them.
pub const KINDS: [Kind; 6] = [
    Kind { id: "ribbons", name: "Ribbons", about: "The desktop's ribbons of light, weaving under the stars" },
    Kind { id: "halo", name: "Halo", about: "Veda's figure, turning in the night" },
    Kind { id: "ridges", name: "Ridges", about: "Hills at dusk, drifting past in the haze" },
    Kind { id: "waves", name: "Waves", about: "Layers of pastel colour, rising and falling" },
    Kind { id: "nebula", name: "Nebula", about: "Glowing clouds turning in deep space" },
    Kind { id: "drift", name: "Drift", about: "Soft lights rising, out of focus" },
];

/// Screensaver `id`, if there is one.
pub fn kind(id: &str) -> Option<&'static Kind> {
    KINDS.iter().find(|k| k.id == id)
}

/// Makes screensaver `id` for a `w` x `h` screen, drawing from `seed`
/// (`None` for a name there is none of).
pub fn make(id: &str, w: i32, h: i32, seed: u64) -> Option<Box<dyn Saver>> {
    let (w, h) = (w.max(1), h.max(1));
    Some(match id {
        "ribbons" => Box::new(ribbons::Ribbons::new(w, h, seed)),
        "halo" => Box::new(halo::Halo::new(w, h, seed)),
        "ridges" => Box::new(ridges::Ridges::new(w, h, seed)),
        "waves" => Box::new(waves::Waves::new(w, h, seed)),
        "nebula" => Box::new(nebula::Nebula::new(w, h, seed)),
        "drift" => Box::new(drift::Drift::new(w, h, seed)),
        _ => return None,
    })
}

/// `t` seconds times `rate` (radians a second) as an angle from 0 to 2π:
/// worked out in `f64`, so that a screensaver left running for days moves
/// as smoothly as in its first minute (an `f32` second count loses its
/// milliseconds after a few hours).
#[inline]
pub fn phase(t: f64, rate: f64) -> f32 {
    wrap(t * rate, core::f64::consts::TAU) as f32
}

/// `t` seconds times `rate`, as a coordinate that repeats every `period`
/// units: for noise that drifts (noise repeats nowhere, so the period is
/// long, and the jump once in it far from the eye's notice).
#[inline]
pub fn drift(t: f64, rate: f64, period: f64) -> f32 {
    wrap(t * rate, period) as f32
}

/// `x` brought into 0 up to `period`.
fn wrap(x: f64, period: f64) -> f64 {
    let r = x % period;
    if r < 0.0 { r + period } else { r }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;
    use gfx::Bitmap;

    fn frame(id: &str, w: i32, h: i32, t: f64) -> Bitmap {
        let mut saver = make(id, w, h, 1).unwrap();
        let mut b = Bitmap::new(w, h);
        saver.draw(&mut Canvas::for_bitmap(&mut b), t);
        b
    }

    /// The average of each channel (0 to 255) and how much the picture
    /// varies (the standard deviation of its brightness).
    fn stats(b: &Bitmap) -> ([f32; 3], f32) {
        let n = b.pixels.len() as f32;
        let mut sum = [0.0f32; 3];
        let mut luma = Vec::with_capacity(b.pixels.len());
        for p in &b.pixels {
            let c = [(p >> 16) & 0xFF, (p >> 8) & 0xFF, p & 0xFF].map(|v| v as f32);
            for i in 0..3 {
                sum[i] += c[i];
            }
            luma.push(0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]);
        }
        let mean = luma.iter().sum::<f32>() / n;
        let var = luma.iter().map(|l| (l - mean) * (l - mean)).sum::<f32>() / n;
        (sum.map(|s| s / n), var.sqrt())
    }

    #[test]
    fn every_screensaver_fills_the_screen() {
        for k in KINDS {
            for (w, h) in [(1280, 800), (1366, 768), (640, 480), (320, 200), (97, 61), (1, 1)] {
                for t in [0.0, 0.4, 3600.0 * 30.0 + 0.7] {
                    let b = frame(k.id, w, h, t);
                    assert!(b.pixels.iter().all(|p| p >> 24 == 0xFF), "{} {w}x{h} at {t}", k.id);
                }
            }
        }
    }

    #[test]
    fn every_screensaver_moves_and_repeats_itself() {
        for k in KINDS {
            let a = frame(k.id, 320, 200, 10.0);
            assert_eq!(a.pixels, frame(k.id, 320, 200, 10.0).pixels, "{}", k.id);
            assert_ne!(a.pixels, frame(k.id, 320, 200, 11.0).pixels, "{}", k.id);
            // Another seed draws another picture.
            let mut other = make(k.id, 320, 200, 2).unwrap();
            let mut b = Bitmap::new(320, 200);
            other.draw(&mut Canvas::for_bitmap(&mut b), 10.0);
            assert_ne!(a.pixels, b.pixels, "{}", k.id);
        }
    }

    #[test]
    fn every_screensaver_is_a_picture() {
        // Neither black, nor blinding, nor flat.
        for k in KINDS {
            for t in [0.0, 37.0, 600.0] {
                let (mean, spread) = stats(&frame(k.id, 480, 300, t));
                let luma = 0.3 * mean[0] + 0.59 * mean[1] + 0.11 * mean[2];
                assert!((6.0..200.0).contains(&luma), "{} at {t}: {mean:?}", k.id);
                assert!(spread > 3.0, "{} at {t}: {spread}", k.id);
            }
        }
    }

    #[test]
    fn names_are_unique_and_known() {
        for (i, k) in KINDS.iter().enumerate() {
            assert!(KINDS[i + 1..].iter().all(|o| o.id != k.id && o.name != k.name));
            assert_eq!(kind(k.id), Some(k));
            assert!(k.id.len() <= proto::screensaver::MAX_NAME && k.id != proto::screensaver::SHUFFLE);
        }
        assert!(make("nonesuch", 10, 10, 0).is_none());
    }

    #[test]
    fn phases_stay_precise_for_days() {
        let week = 7.0 * 86_400.0;
        // A frame later is a frame's turn further, a week in as at first.
        let step = |t: f64| phase(t + 1.0 / 30.0, 0.5) - phase(t, 0.5);
        assert!((step(week) - step(0.0)).abs() < 1e-4);
        assert!((0.0..core::f32::consts::TAU).contains(&phase(-3.0, 1.0)));
        assert!((0.0..100.0).contains(&drift(week, 0.37, 100.0)));
    }
}
