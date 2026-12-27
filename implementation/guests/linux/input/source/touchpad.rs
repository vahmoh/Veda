// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Touchpads: where the fingers are on the pad, made a pointer's motion,
//! scrolling and clicks, as PCs' systems make them.
//!
//! * One finger moves the pointer by its own motion (the first report of a
//!   touch only places it), faster the faster it goes: millimetres on the
//!   pad, by its resolution, become pixels.
//! * Two fingers scroll; the content follows them.
//! * A short touch that hardly moves is a click: one finger's the left
//!   button, two fingers' the right one, three's the middle one.
//! * A physical click (a clickpad's) is the left button, or the right one
//!   with two fingers on the pad, the middle one with three.

use proto::input::{InputEvent, keys};

const BTN_TOOL_FINGER: u16 = 0x145;
const BTN_TOOL_QUINTTAP: u16 = 0x148;
const BTN_TOUCH: u16 = 0x14A;
const BTN_TOOL_DOUBLETAP: u16 = 0x14D;
const BTN_TOOL_TRIPLETAP: u16 = 0x14E;
const BTN_TOOL_QUADTAP: u16 = 0x14F;
const ABS_X: u16 = 0x00;
const ABS_Y: u16 = 0x01;

/// Pixels a millimetre of slow motion moves the pointer, and at most how
/// many times that a fast one does (at the speed, in millimetres a second,
/// where the gain grows by one).
const PX_PER_MM: f32 = 4.0;
const MAX_GAIN: f32 = 4.0;
const GAIN_SPEED: f32 = 60.0;
/// Millimetres of two fingers' motion a scroll step takes.
const MM_PER_STEP: f32 = 5.0;
/// A tap: a touch shorter than this (µs) that moves less (mm).
const TAP_US: u64 = 200_000;
const TAP_MM: f32 = 3.0;
/// A pad's size when it does not say its resolution (mm across).
const ASSUMED_WIDTH_MM: f32 = 100.0;

/// An axis of the pad: its range, and units a millimetre (0: unknown).
#[derive(Debug, Clone, Copy)]
pub struct Axis {
    pub min: i32,
    pub max: i32,
    pub resolution: i32,
}

/// A touch from the first finger down to the last one up.
struct Touch {
    start_us: u64,
    /// The most fingers it had, how far it went (mm), and whether the pad
    /// was clicked during it.
    fingers: u8,
    moved_mm: f32,
    clicked: bool,
}

pub struct Touchpad {
    /// Units of the pad a millimetre, across and down.
    per_mm: (f32, f32),
    /// Fingers on the pad, as the tools say, and whether it is touched.
    fingers: u8,
    touching: bool,
    /// Where the (first) finger is, and was at the last report, with the
    /// fingers then and when.
    at: (i32, i32),
    last: Option<((i32, i32), u8, u64)>,
    /// What is not given out yet: fractions of a pixel, of a scroll step.
    rest: (f32, f32),
    scroll_rest: (f32, f32),
    touch: Option<Touch>,
    /// The button the physical click pressed, which its release releases.
    pressed: Option<u8>,
}

impl Touchpad {
    pub fn new(x: Axis, y: Axis) -> Touchpad {
        let per_mm = |a: Axis, fallback: f32| if a.resolution > 0 { a.resolution as f32 } else { fallback };
        let assumed = ((x.max - x.min).max(1) as f32 / ASSUMED_WIDTH_MM).max(1.0);
        Touchpad {
            per_mm: (per_mm(x, assumed), per_mm(y, assumed)),
            fingers: 0,
            touching: false,
            at: (0, 0),
            last: None,
            rest: (0.0, 0.0),
            scroll_rest: (0.0, 0.0),
            touch: None,
            pressed: None,
        }
    }

    /// Whether key or button `code` is one the pad takes itself: its
    /// tools (how many fingers touch), its touch, its click (the left
    /// button); its other buttons are buttons as a mouse's.
    pub fn handles(code: u16) -> bool {
        matches!(
            code,
            BTN_TOOL_FINGER
                | BTN_TOOL_DOUBLETAP
                | BTN_TOOL_TRIPLETAP
                | BTN_TOOL_QUADTAP
                | BTN_TOOL_QUINTTAP
                | BTN_TOUCH
        ) || code == keys::BTN_LEFT
    }

    /// Takes key or button `code`; false if it is none of the pad's.
    pub fn key(&mut self, code: u16, pressed: bool, time_us: u64, out: &mut Vec<InputEvent>) -> bool {
        let tool = match code {
            BTN_TOOL_FINGER => Some(1),
            BTN_TOOL_DOUBLETAP => Some(2),
            BTN_TOOL_TRIPLETAP => Some(3),
            BTN_TOOL_QUADTAP => Some(4),
            BTN_TOOL_QUINTTAP => Some(5),
            _ => None,
        };
        match code {
            _ if tool.is_some() => {
                let n = tool.unwrap_or(1);
                if pressed {
                    self.fingers = n;
                    if let Some(t) = &mut self.touch {
                        t.fingers = t.fingers.max(n);
                    }
                } else if self.fingers == n {
                    self.fingers = 0;
                }
            }
            BTN_TOUCH => {
                self.touching = pressed;
                if pressed {
                    let fingers = self.fingers.max(1);
                    self.touch = Some(Touch { start_us: time_us, fingers, moved_mm: 0.0, clicked: false });
                } else if let Some(t) = self.touch.take() {
                    self.last = None;
                    if !t.clicked && time_us.saturating_sub(t.start_us) < TAP_US && t.moved_mm < TAP_MM {
                        let button = match t.fingers {
                            2 => 1,
                            3 => 2,
                            _ => 0,
                        };
                        out.push(InputEvent::Button { button, pressed: true });
                        out.push(InputEvent::Button { button, pressed: false });
                    }
                }
            }
            keys::BTN_LEFT => {
                if pressed {
                    let button = match self.fingers {
                        2 => 1,
                        3 => 2,
                        _ => 0,
                    };
                    if let Some(t) = &mut self.touch {
                        t.clicked = true;
                    }
                    self.pressed = Some(button);
                    out.push(InputEvent::Button { button, pressed: true });
                } else if let Some(button) = self.pressed.take() {
                    out.push(InputEvent::Button { button, pressed: false });
                }
            }
            _ => return false,
        }
        true
    }

    /// Takes where the (first) finger is.
    pub fn abs(&mut self, code: u16, value: i32) {
        match code {
            ABS_X => self.at.0 = value,
            ABS_Y => self.at.1 = value,
            _ => {}
        }
    }

    /// The end of a report: the motion, or the scrolling, since the last.
    pub fn report(&mut self, time_us: u64, out: &mut Vec<InputEvent>) {
        if !self.touching {
            self.last = None;
            return;
        }
        let now = (self.at, self.fingers, time_us);
        // A touch, or a change of fingers, only places the motion's start.
        let Some(((x, y), fingers, then_us)) = self.last.replace(now).filter(|l| l.1 == self.fingers) else {
            return;
        };
        let mm = ((self.at.0 - x) as f32 / self.per_mm.0, (self.at.1 - y) as f32 / self.per_mm.1);
        let distance = (mm.0 * mm.0 + mm.1 * mm.1).sqrt();
        if let Some(t) = &mut self.touch {
            t.moved_mm += distance;
        }
        match fingers {
            1 => {
                let seconds = (time_us.saturating_sub(then_us) as f32 / 1e6).max(0.001);
                let gain = PX_PER_MM * (1.0 + distance / seconds / GAIN_SPEED).min(MAX_GAIN);
                self.rest.0 += mm.0 * gain;
                self.rest.1 += mm.1 * gain;
                let (dx, dy) = (self.rest.0.trunc(), self.rest.1.trunc());
                self.rest = (self.rest.0 - dx, self.rest.1 - dy);
                if dx != 0.0 || dy != 0.0 {
                    out.push(InputEvent::Motion { dx: dx as i32, dy: dy as i32 });
                }
            }
            2 => {
                // The content follows the fingers: up, and the view goes
                // down the page (a wheel turned towards the user).
                self.scroll_rest.0 -= mm.0 / MM_PER_STEP;
                self.scroll_rest.1 += mm.1 / MM_PER_STEP;
                let (dx, dy) = (self.scroll_rest.0.trunc(), self.scroll_rest.1.trunc());
                self.scroll_rest = (self.scroll_rest.0 - dx, self.scroll_rest.1 - dy);
                if dx != 0.0 || dy != 0.0 {
                    out.push(InputEvent::Scroll { dx: dx as i32, dy: dy as i32 });
                }
            }
            _ => {}
        }
    }

    /// Linux dropped events: the next report only places the motion's
    /// start.
    pub fn dropped(&mut self) {
        self.last = None;
    }

    /// Lets go of the button it holds (the pad went away).
    pub fn let_go(&mut self) -> Option<InputEvent> {
        self.pressed.take().map(|button| InputEvent::Button { button, pressed: false })
    }
}

#[cfg(test)]
#[path = "../../../../../verification/unit/guests/linux/input/touchpad/tests.rs"]
mod tests;
