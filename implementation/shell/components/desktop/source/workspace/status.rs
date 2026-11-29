// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The workspace's status, at the top right: what the taskbar's tray shows
//! on the desktop, for a screen without a taskbar. The date and the time
//! (which open the calendar), the network and the sound (which open their
//! flyouts, placed under the status: [`super::flyout_placement`]), the
//! power menu ([`super::power`]), and the way back to the desktop. What
//! they open are the shell's popups, which show over an application on the
//! stage; the workspace itself is under it.

use gfx::{Align, Rect};
use proto::shell::Mode;
use shell::agentic::layout::Layout;
use ui::{Cursor, Font, Icon, Ui, status};

use super::white;
use crate::{Action, Model, PopupKind, wifi};

/// The status' buttons, which remember when each was pressed: a click that
/// dismissed its flyout must not open it again.
#[derive(Default)]
pub struct Status {
    pressed: [u64; 4],
}

/// The flyouts the status opens, in the order of [`Status::pressed`].
const FLYOUTS: [PopupKind; 4] = [PopupKind::Calendar, PopupKind::Wifi, PopupKind::Volume, PopupKind::Power];

impl Status {
    /// A button of the status that opens flyout `which`: `draw` draws it in
    /// its rectangle. Tells the shell to open or close the flyout as it is
    /// clicked.
    fn flyout(
        &mut self,
        ui: &mut Ui,
        m: &mut Model,
        which: usize,
        r: Rect,
        tip: &str,
        draw: impl FnOnce(&mut Ui, Rect, &Model),
    ) {
        let kind = FLYOUTS[which];
        // By its place, not its tip, which follows what it shows.
        let id = ui.id("flyout") ^ (which as u64 + 1) << 8;
        let resp = ui.interact(id, r);
        let open = m.popup == Some(kind);
        let hover = ui.animate(id, if resp.hovered || open { 1.0 } else { 0.0 }, 8.0);
        if hover > 0.0 {
            ui.canvas.fill_rounded_rect(r, 8.0, white(0.1 * hover));
        }
        draw(ui, r, m);
        if resp.pressed {
            self.pressed[which] = ui.now();
        }
        if resp.hovered {
            ui.set_cursor(Cursor::Hand);
            if !open {
                ui.tooltip(id, r, tip);
            }
        }
        if resp.clicked && !m.just_dismissed(kind, self.pressed[which]) {
            m.push(Action::TogglePopup(kind));
        }
    }

    pub fn draw(&mut self, ui: &mut Ui, m: &mut Model, l: &Layout) {
        let px = |units: f32| l.px(units);
        let row = l.status;
        let th = ui.theme().clone();
        let side = row.h;
        let mut right = row.right();

        // The way back to the desktop.
        let size = 13.0 * l.unit;
        let label = "Desktop";
        let w = px(46.0) + ui.measure(label, Font::Regular, size) as i32;
        let back = Rect::new(right - w, row.y, w, row.h);
        let id = ui.id("desktop-mode");
        let resp = ui.interact(id, back);
        let hover = ui.animate(id, if resp.hovered { 1.0 } else { 0.0 }, 8.0);
        let radius = back.h as f32 / 2.0;
        ui.canvas.fill_rounded_rect(back, radius, white(0.08 + 0.08 * hover));
        ui.canvas.stroke_rounded_rect(back, radius, 1.0, white(0.2 + 0.14 * hover));
        Icon::Monitor.draw(
            &mut ui.canvas,
            Rect::new(back.x + px(12.0), back.y, px(18.0), back.h),
            16.0 * l.unit,
            white(0.9),
        );
        let text = Rect::new(back.x + px(36.0), back.y, back.w - px(40.0), back.h);
        ui.label(text, label, Font::Regular, size, white(0.9), Align::Left);
        if resp.hovered {
            ui.set_cursor(Cursor::Hand);
            ui.tooltip(id, back, "Back to the desktop (Super+A)");
        }
        if resp.clicked {
            m.push(Action::SetMode(Mode::Desktop));
        }
        right = back.x - px(10.0);

        // Power: Settings, locking, signing out, restarting, shutting down.
        let power_at = Rect::new(right - side, row.y, side, side);
        let ink = th.text;
        self.flyout(ui, m, 3, power_at, "Power and settings", |ui, r, _| {
            Icon::Power.draw(&mut ui.canvas, r, 17.0 * l.unit, ink);
        });
        right = power_at.x - px(4.0);

        // The sound.
        let volume = Rect::new(right - side, row.y, side, side);
        let (level, muted) = m.audio.as_ref().map_or((0.0, true), |a| (a.master_volume, a.muted));
        let tip = match &m.audio {
            None => String::from("No sound device"),
            Some(_) if muted => String::from("Volume: muted"),
            Some(_) => format!("Volume: {}%", (level * 100.0 + 0.5) as u32),
        };
        let ink = if m.audio.is_some() { th.text } else { th.text_faint };
        self.flyout(ui, m, 2, volume, &tip, |ui, r, _| status::draw_volume(&mut ui.canvas, r, level, muted, ink));
        if ui.hovered(volume) && ui.input.scroll.1 != 0 && m.audio.is_some() {
            m.push(Action::SetVolume(level + ui.input.scroll.1 as f32 * 0.05, false));
        }
        right = volume.x - px(4.0);

        // The network.
        let network = Rect::new(right - side, row.y, side, side);
        let tip = wifi::tooltip(m).replace('\n', " \u{00b7} ");
        self.flyout(ui, m, 1, network, &tip, wifi::draw_icon);
        right = network.x - px(6.0);

        // The date and the time.
        let now = runtime::time::DateTime::now();
        let clock = format!(
            "{} {} {}  \u{00b7}  {:02}:{:02}",
            &now.weekday_name()[..3],
            now.day,
            &now.month_name()[..3],
            now.hour,
            now.minute
        );
        let w = ui.measure(&clock, Font::Regular, size) as i32 + px(24.0);
        let at = Rect::new((right - w).max(row.x), row.y, w.min(right - row.x), row.h);
        let full = format!("{}, {} {} {}", now.weekday_name(), now.day, now.month_name(), now.year);
        self.flyout(ui, m, 0, at, &full, |ui, r, _| {
            ui.label(r, &clock, Font::Regular, size, white(0.86), Align::Center);
        });
        // Drawn again as the minute changes.
        let into_minute = runtime::time::unix_time_ns() % 60_000_000_000;
        let at = ui.now() + 60_000_000_000 - into_minute;
        ui.repaint_at(at);
    }
}
