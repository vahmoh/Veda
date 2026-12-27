// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The keyboard into a driver's controls: keys are on or off, pedals and
//! steering are not, so presses ramp the controls in and releases ramp
//! them out, steering quicker to centre than to turn, and gentler at
//! speed. Down brakes, and once the car has stopped backs it up (up then
//! braking it, until it has stopped and drives it forward again).

use crate::vehicle::{Controls, STOPPED};

/// The keys held for driving.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Keys {
    pub up: bool,
    pub down: bool,
    pub left: bool,
    pub right: bool,
    pub handbrake: bool,
    /// The nitrous.
    pub boost: bool,
}

/// Ramps keys into controls.
#[derive(Clone, Copy, Debug, Default)]
pub struct Driver {
    controls: Controls,
}

impl Driver {
    /// The controls after `dt` seconds of `keys` at `speed` (m/s, negative
    /// backwards).
    pub fn update(&mut self, keys: Keys, speed: f32, dt: f32) -> Controls {
        let c = &mut self.controls;
        // Which way it goes changes once it has stopped, the key the other
        // way alone held.
        if c.reverse {
            if keys.up && !keys.down && speed > -STOPPED {
                c.reverse = false;
            }
        } else if keys.down && !keys.up && speed < STOPPED {
            c.reverse = true;
        }
        let (go, stop) = if c.reverse { (keys.down, keys.up) } else { (keys.up, keys.down) };
        let toward = |v: f32, target: f32, rate: f32| v + (target - v).clamp(-rate * dt, rate * dt);
        c.throttle = toward(c.throttle, f32::from(u8::from(go)), if go { 4.0 } else { 8.0 });
        c.brake = toward(c.brake, f32::from(u8::from(stop)), if stop { 6.0 } else { 10.0 });
        let want = f32::from(u8::from(keys.left)) - f32::from(u8::from(keys.right));
        // Turning in takes longer at speed; letting go centres quickly.
        let turn_rate = 3.5 / (1.0 + speed.abs() * 0.025);
        let rate = if want == 0.0 || want.signum() != c.steer.signum() { 6.0 } else { turn_rate };
        c.steer = toward(c.steer, want, rate);
        c.handbrake = keys.handbrake;
        *c
    }

    /// Lets go of everything at once (the window lost the keyboard).
    pub fn release(&mut self) {
        self.controls = Controls::default();
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/applications/interceptor/input/tests.rs"]
mod tests;
