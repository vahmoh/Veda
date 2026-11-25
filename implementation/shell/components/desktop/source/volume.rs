// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The volume flyout opened from the speaker icon on the taskbar, and the
//! indicator the volume keys show ([`Indicator`]).

use gfx::{Align, Rect};
use proto::display::{WindowKind, WindowSpec};
use runtime::println;
use shell_common::volume::{self as volume_keys, Level};
use ui::window::Display;
use ui::{Font, Host, Ui, status};

use crate::{Action, Model, chrome, taskbar};

const WIDTH: i32 = 340;
const HEIGHT: i32 = 128;
const PAD: i32 = 20;
/// How far above the taskbar the indicator is: clear of the tooltips.
const INDICATOR_GAP: i32 = 56;

/// Where the flyout appears: above the tray, at the right edge.
pub fn placement(screen: Rect) -> Rect {
    Rect::new(screen.w - WIDTH - 12, screen.h - taskbar::HEIGHT - 12 - HEIGHT, WIDTH, HEIGHT)
}

pub struct VolumeFlyout {
    origin: (i32, i32),
}

impl VolumeFlyout {
    pub fn new(origin: (i32, i32)) -> VolumeFlyout {
        VolumeFlyout { origin }
    }

    pub fn update(&mut self, ui: &mut Ui, m: &mut Model) {
        let t = ui.theme().clone();
        let w = ui.width;
        chrome::popup_background(&mut ui.canvas, &m.wallpaper.blurred, self.origin);
        if ui.input.key(proto::input::keys::ESC) {
            ui.close_window();
        }
        let Some(audio) = m.audio.clone() else {
            ui.label(
                Rect::new(PAD, 0, w - 2 * PAD, HEIGHT),
                "No sound device",
                Font::Regular,
                14.0,
                t.text_dim,
                Align::Center,
            );
            chrome::popup_frame(&mut ui.canvas);
            return;
        };
        ui.label(Rect::new(PAD, 14, 200, 24), "Volume", Font::Bold, 14.0, t.text, Align::Left);
        let detail = format!("{} \u{00b7} {} kHz", audio.device, audio.rate / 1000);
        ui.label(Rect::new(PAD, 14, w - 2 * PAD, 24), &detail, Font::Regular, 12.0, t.text_faint, Align::Right);

        // Mute button, slider and percentage.
        let row = Rect::new(PAD, 56, w - 2 * PAD, 40);
        let mute_r = Rect::new(row.x - 6, row.y, 40, 40);
        let mut muted = audio.muted;
        let tip = if muted { "Unmute" } else { "Mute" };
        if ui.glyph_button(mute_r, tip, |c, r, color| status::draw_volume(c, r, audio.master_volume, muted, color)) {
            muted = !muted;
        }
        let mut volume = audio.master_volume;
        let slider = Rect::new(mute_r.right() + 8, row.y, row.w - 40 - 8 - 52, 40);
        if ui.slider(slider, "master-volume", &mut volume, 0.0, 1.0) && volume > 0.0 {
            muted = false;
        }
        let pct = format!("{}", (volume * 100.0 + 0.5) as u32);
        let color = if muted { t.text_faint } else { t.text };
        ui.label(Rect::new(slider.right() + 8, row.y, 44, 40), &pct, Font::Bold, 15.0, color, Align::Right);
        if (volume, muted) != (audio.master_volume, audio.muted) {
            m.push(Action::SetVolume(volume, muted));
        }
        chrome::popup_frame(&mut ui.canvas);
    }
}

/// Where the volume keys' indicator appears: above the taskbar, in the
/// middle.
fn indicator_placement(screen: Rect) -> Rect {
    let y = screen.h - taskbar::HEIGHT - INDICATOR_GAP - volume_keys::HEIGHT;
    Rect::new((screen.w - volume_keys::WIDTH) / 2, y, volume_keys::WIDTH, volume_keys::HEIGHT)
}

/// What the volume keys show: the volume, for a moment after each press
/// (`shell_common::volume`), in a small window of the notification layer,
/// which never takes the focus.
pub struct Indicator {
    /// Its window, and until when it shows.
    shown: Option<(Host, u64)>,
}

impl Indicator {
    pub fn new() -> Indicator {
        Indicator { shown: None }
    }

    /// Shows the volume as it is now from `now` on, for a moment.
    pub fn show(&mut self, display: &Display, screen: Rect, now: u64) {
        let until = now + volume_keys::SHOWN_NS;
        if let Some((host, shown_until)) = &mut self.shown {
            *shown_until = until;
            host.invalidate();
            return;
        }
        let r = indicator_placement(screen);
        let mut spec = WindowSpec::new("Volume", r.w as u32, r.h as u32);
        spec.kind = WindowKind::Notification;
        spec.x = r.x;
        spec.y = r.y;
        spec.resizable = false;
        spec.app_id = "shell".into();
        match Host::new(display, spec) {
            Ok(host) => self.shown = Some((host, until)),
            Err(e) => println!("cannot show the volume: {:?}", e),
        }
    }

    /// Draws it as `m` has the volume, or takes it away once its moment is
    /// over at `now`.
    pub fn pump(&mut self, m: &Model, now: u64) {
        let Some((host, until)) = &mut self.shown else { return };
        if now >= *until || host.window.closed {
            self.shown = None;
            return;
        }
        let r = indicator_placement(m.screen);
        let level = m.audio.as_ref().map(|a| Level::new(a.master_volume, a.muted));
        host.pump(|ui| {
            let t = ui.theme().clone();
            chrome::popup_background(&mut ui.canvas, &m.wallpaper.blurred, (r.x, r.y));
            volume_keys::draw(ui, ui.rect(), level, 1.0, t.text, t.accent);
            chrome::popup_frame(&mut ui.canvas);
        });
    }

    pub fn host(&self) -> Option<&Host> {
        self.shown.as_ref().map(|(host, _)| host)
    }

    /// When it goes.
    pub fn deadline(&self) -> u64 {
        self.shown.as_ref().map_or(abi::DEADLINE_INFINITE, |(_, until)| *until)
    }
}
