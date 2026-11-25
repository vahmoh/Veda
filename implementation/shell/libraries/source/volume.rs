// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The volume keys (Mute, Volume Down and Volume Up), as the desktop and the
//! lock screen both take them: what a press makes of the sound's master
//! volume ([`press`]), and the indicator that shows it for a moment
//! ([`draw`]).
//!
//! They do what they do on other systems, Linux's desktops (GNOME's rules)
//! and Windows alike: Mute mutes the sound, or unmutes it; Volume Down and
//! Up move the volume a step ([`STEP`], [`FINE_STEP`] with Shift, as on
//! KDE's), unmuting it, and keep moving it while held. Where the systems
//! differ, GNOME's rules hold: Volume Up, unmuting, brings the sound back as
//! it was before it raises it, and Volume Down to the bottom mutes it.
//!
//! The window system gives the keys to the desktop shell, whichever window
//! has the focus (`proto::display::WindowEvent::VolumeKey`), and to the lock
//! screen while the screen is locked, as it gives it every key.

use alloc::format;

use gfx::{Align, Color, Rect};
use proto::display::modifiers;
use proto::input::keys;
use ui::{Font, Icon, Ui};

/// A step of Volume Down and Up, in percent.
pub const STEP: u32 = 5;
/// A step with Shift held: a fine one.
pub const FINE_STEP: u32 = 1;
/// How long the indicator stays after the last press.
pub const SHOWN_NS: u64 = 1_500_000_000;
/// The indicator's size, in units (pixels on the desktop).
pub const WIDTH: i32 = 280;
pub const HEIGHT: i32 = 52;

/// A volume key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Mute,
    Down,
    Up,
}

impl Key {
    /// The volume key of evdev's `code`, if it is one.
    pub fn of(code: u16) -> Option<Key> {
        match code {
            keys::MUTE => Some(Key::Mute),
            keys::VOLUMEDOWN => Some(Key::Down),
            keys::VOLUMEUP => Some(Key::Up),
            _ => None,
        }
    }
}

/// The step of a volume key pressed with the modifiers `held`
/// (`proto::display::modifiers`).
pub fn step(held: u32) -> u32 {
    if held & modifiers::SHIFT != 0 { FINE_STEP } else { STEP }
}

/// How loud the sound is: the master volume in whole percent (as the
/// volume control shows it), and whether it is muted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Level {
    pub percent: u32,
    pub muted: bool,
}

impl Level {
    /// The level of a master volume (0 to 1, as the audio service has it).
    pub fn new(volume: f32, muted: bool) -> Level {
        // (Not a number: nothing.)
        Level { percent: (volume.clamp(0.0, 1.0) * 100.0 + 0.5) as u32, muted }
    }

    /// Its master volume (0 to 1).
    pub fn volume(self) -> f32 {
        self.percent.min(100) as f32 / 100.0
    }
}

/// As the log says it: "45%", or "45%, muted".
impl core::fmt::Display for Level {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{}%", self.percent)?;
        if self.muted { f.write_str(", muted") } else { Ok(()) }
    }
}

/// What pressing `key` makes of `level`, Volume Down and Up moving it
/// `step` percent.
pub fn press(level: Level, key: Key, step: u32) -> Level {
    let Level { percent, muted } = level;
    match key {
        Key::Mute => Level { percent, muted: !muted },
        // Unmuted, the sound comes back as it was.
        Key::Up if muted && percent > 0 => Level { percent, muted: false },
        Key::Up => Level { percent: percent.saturating_add(step).min(100), muted: false },
        Key::Down if percent <= step => Level { percent: 0, muted: true },
        Key::Down => Level { percent: percent - step, muted: false },
    }
}

/// Draws what the indicator shows within `r`, each of its units `unit`
/// pixels (the caller draws what is behind it): the speaker, the level as a
/// bar in `accent` and in figures, faint while the sound is muted; or, for
/// a level of `None`, that there is no sound to change.
pub fn draw(ui: &mut Ui, r: Rect, level: Option<Level>, unit: f32, color: Color, accent: Color) {
    let px = |units: f32| (units * unit + 0.5) as i32;
    let pad = px(18.0);
    let icon = Rect::new(r.x + pad, r.y + (r.h - px(24.0)) / 2, px(24.0), px(24.0));
    let after_icon = icon.right() + px(14.0);
    let Some(level) = level else {
        Icon::Mute.draw(&mut ui.canvas, icon, 24.0 * unit, color.fade(0.45));
        let text = Rect::new(after_icon, r.y, r.right() - pad - after_icon, r.h);
        ui.label(text, "No sound device", Font::Regular, 14.0 * unit, color.fade(0.7), Align::Left);
        return;
    };
    let (ink, fill) = if level.muted { (color.fade(0.45), accent.fade(0.45)) } else { (color, accent) };
    let glyph = if level.muted || level.percent == 0 { Icon::Mute } else { Icon::Volume };
    glyph.draw(&mut ui.canvas, icon, 24.0 * unit, ink);
    let figures = Rect::new(r.right() - pad - px(36.0), r.y, px(36.0), r.h);
    ui.label(figures, &format!("{}", level.percent), Font::Bold, 15.0 * unit, ink, Align::Right);
    let thick = px(4.0).max(2);
    let track = Rect::new(after_icon, r.y + (r.h - thick) / 2, figures.x - px(14.0) - after_icon, thick);
    let radius = thick as f32 / 2.0;
    ui.canvas.fill_rounded_rect(track, radius, color.fade(0.18));
    let filled = (track.w as f32 * level.volume() + 0.5) as i32;
    if filled > 0 {
        ui.canvas.fill_rounded_rect(Rect::new(track.x, track.y, filled, thick), radius, fill);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn level(percent: u32, muted: bool) -> Level {
        Level { percent, muted }
    }

    #[test]
    fn the_keys_are_evdevs() {
        assert_eq!(Key::of(113), Some(Key::Mute));
        assert_eq!(Key::of(114), Some(Key::Down));
        assert_eq!(Key::of(115), Some(Key::Up));
        assert_eq!(Key::of(keys::SPACE), None);
        assert_eq!((step(0), step(modifiers::SHIFT), step(modifiers::CTRL | modifiers::SUPER)), (5, 1, 5));
    }

    #[test]
    fn mute_mutes_and_unmutes_leaving_the_volume() {
        assert_eq!(press(level(40, false), Key::Mute, STEP), level(40, true));
        assert_eq!(press(level(40, true), Key::Mute, STEP), level(40, false));
    }

    #[test]
    fn volume_up_and_down_move_a_step_and_unmute() {
        assert_eq!(press(level(40, false), Key::Up, STEP), level(45, false));
        assert_eq!(press(level(40, false), Key::Down, STEP), level(35, false));
        assert_eq!(press(level(37, false), Key::Up, FINE_STEP), level(38, false));
        // Volume Down unmutes what was muted, a step lower.
        assert_eq!(press(level(40, true), Key::Down, STEP), level(35, false));
        // Never past either end.
        assert_eq!(press(level(98, false), Key::Up, STEP), level(100, false));
        assert_eq!(press(level(100, false), Key::Up, STEP), level(100, false));
    }

    #[test]
    fn volume_up_unmuting_brings_the_sound_back_as_it_was() {
        assert_eq!(press(level(40, true), Key::Up, STEP), level(40, false));
        // Then it rises.
        assert_eq!(press(level(40, false), Key::Up, STEP), level(45, false));
        // Muted at nothing, it rises at once.
        assert_eq!(press(level(0, true), Key::Up, STEP), level(5, false));
    }

    #[test]
    fn volume_down_to_the_bottom_mutes() {
        assert_eq!(press(level(5, false), Key::Down, STEP), level(0, true));
        assert_eq!(press(level(3, false), Key::Down, STEP), level(0, true));
        assert_eq!(press(level(0, true), Key::Down, STEP), level(0, true));
        assert_eq!(press(level(6, false), Key::Down, STEP), level(1, false));
    }

    #[test]
    fn levels_are_whole_percents_of_the_master_volume() {
        assert_eq!(Level::new(0.374, false), level(37, false));
        assert_eq!(Level::new(0.375, true), level(38, true));
        assert_eq!(Level::new(1.7, false), level(100, false));
        assert_eq!(Level::new(-0.2, false), level(0, false));
        assert_eq!(Level::new(f32::NAN, false), level(0, false));
        assert_eq!(level(45, false).volume(), 0.45);
        assert_eq!(format!("{}", level(45, false)), "45%");
        assert_eq!(format!("{}", level(0, true)), "0%, muted");
        // A step from a level read back is a step.
        let mut l = level(50, false);
        for _ in 0..20 {
            l = Level::new(press(l, Key::Down, STEP).volume(), false);
        }
        assert_eq!(l, level(0, false));
    }
}
