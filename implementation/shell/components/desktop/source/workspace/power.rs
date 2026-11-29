// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The workspace's power menu: what the start menu's foot offers on the
//! desktop, for a screen without one. Settings, locking the screen,
//! signing out, restarting and shutting down. A popup of the shell's, as
//! the tray's flyouts are, so that it shows over whatever application is on
//! the stage.

use gfx::{Align, Rect};
use ui::{Cursor, Font, Icon, Ui};

use super::white;
use crate::{Action, Model, PopupKind, chrome, power};

const WIDTH: i32 = 228;
const ROW: i32 = 40;
const PAD: i32 = 8;

/// What the menu offers: its glyph, how it reads, and whether a line
/// parts it from what is above it.
const ITEMS: [(Icon, &str, bool); 5] = [
    (Icon::Settings, "Settings", false),
    (Icon::Lock, "Lock", true),
    (Icon::User, "Sign out", false),
    (Icon::Restart, "Restart", true),
    (Icon::Power, "Shut down", false),
];

/// The menu's size.
pub fn size() -> Rect {
    Rect::new(0, 0, WIDTH, 2 * PAD + ITEMS.len() as i32 * ROW)
}

/// What choosing item `index` asks of the shell.
fn chosen(index: usize) -> Action {
    match index {
        0 => Action::Launch("settings".into(), Vec::new()),
        1 => Action::Lock,
        2 => Action::Power(power::SIGN_OUT),
        3 => Action::Power(proto::init::power::REBOOT),
        _ => Action::Power(proto::init::power::SHUTDOWN),
    }
}

/// The power menu.
pub struct PowerMenu {
    origin: (i32, i32),
}

impl PowerMenu {
    pub fn new(origin: (i32, i32)) -> PowerMenu {
        PowerMenu { origin }
    }

    pub fn update(&mut self, ui: &mut Ui, m: &mut Model) {
        let th = ui.theme().clone();
        let w = ui.width;
        chrome::popup_background(&mut ui.canvas, &m.wallpaper.blurred, self.origin);
        if ui.input.key(proto::input::keys::ESC) {
            ui.close_window();
        }
        for (i, &(icon, label, parted)) in ITEMS.iter().enumerate() {
            let r = Rect::new(PAD, PAD + i as i32 * ROW, w - 2 * PAD, ROW);
            if parted {
                ui.canvas.fill_rect(Rect::new(PAD + 6, r.y, r.w - 12, 1), white(0.08));
            }
            let id = ui.id(label);
            let resp = ui.interact(id, r);
            let hover = ui.animate(id, if resp.hovered { 1.0 } else { 0.0 }, 10.0);
            if hover > 0.0 {
                ui.canvas.fill_rounded_rect(r.inset(0, 2, 0, 2), 6.0, white(0.09 * hover));
            }
            icon.draw(&mut ui.canvas, Rect::new(r.x + 8, r.y, 24, r.h), 17.0, th.text_dim);
            ui.label(Rect::new(r.x + 42, r.y, r.w - 50, r.h), label, Font::Regular, 14.0, th.text, Align::Left);
            if resp.hovered {
                ui.set_cursor(Cursor::Hand);
            }
            if resp.clicked {
                m.push(Action::ClosePopup(PopupKind::Power));
                m.push(chosen(i));
            }
        }
        chrome::popup_frame(&mut ui.canvas);
    }
}
