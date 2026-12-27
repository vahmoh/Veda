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
#[path = "../../../../../verification/unit/shell/components/screensaver/tests.rs"]
mod tests;
