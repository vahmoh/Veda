// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The Lock screen page: how long the screen waits without input before it
//! locks by itself, through the lock service (`proto::lock`). The password
//! that unlocks it is the account's own, which the Users page changes.

use proto::lock::{DEFAULT_IDLE_S, IDLE_CHOICES_S, LinkError, LockLink, LockReply, LockStatus};
use ui::{Align, ButtonKind, Color, Font, Icon, Rect, Ui};

/// The times the screen may lock after, as the page names them, in the
/// order of [`IDLE_CHOICES_S`].
const IDLE_LABELS: [&str; IDLE_CHOICES_S.len()] = ["Never", "1 minute", "5 minutes", "15 minutes", "30 minutes"];

/// The Lock screen page.
pub struct LockPage {
    link: Option<LockLink>,
    /// What the lock service said of the lock screen (`None` until it
    /// answers).
    status: Option<Result<LockStatus, LinkError>>,
    /// How long the screen waits without input before it locks (s), as
    /// the lock service said (`None` until it answers); the time being
    /// chosen, until it is taken; why the last one was not.
    idle: Option<Result<u32, LinkError>>,
    choosing: Option<u32>,
    idle_refused: Option<String>,
}

impl LockPage {
    pub fn new() -> LockPage {
        let link = LockLink::start();
        if let Some(l) = &link {
            l.request_status();
            l.request_idle_timeout();
        }
        LockPage { link, status: None, idle: None, choosing: None, idle_refused: None }
    }

    /// Signalled when the lock service has answered.
    pub fn wait_handle(&self) -> Option<abi::RawHandle> {
        self.link.as_ref().map(LockLink::event_handle)
    }

    /// Takes the lock service's answers.
    pub fn poll(&mut self) {
        let Some(link) = &self.link else { return };
        for reply in link.take() {
            match reply {
                LockReply::Status(s) => self.status = Some(s),
                LockReply::IdleTimeout(idle) => self.idle = Some(idle),
                LockReply::IdleTimeoutSet(result) => {
                    self.choosing = None;
                    match result {
                        Ok(seconds) => self.idle = Some(Ok(seconds)),
                        Err(e) => self.idle_refused = Some(e.to_string()),
                    }
                }
            }
        }
    }

    /// Chooses how long the screen waits without input before it locks.
    fn choose_idle(&mut self, seconds: u32, label: &str) {
        let Some(link) = &self.link else { return };
        link.set_idle_timeout(seconds);
        self.choosing = Some(seconds);
        self.idle_refused = None;
        println!("lock screen: locking automatically: {}", label.to_lowercase());
    }

    /// Draws the page in `r`; returns the height used.
    pub fn draw(&mut self, ui: &mut Ui, r: Rect) -> i32 {
        let t = ui.theme().clone();
        let mut y = crate::Settings::page_header(ui, r, "Lock screen", "When the screen locks, and how to lock it.");
        if let Some(Err(e)) = &self.status {
            let e = e.to_string();
            ui.icon(Rect::new(r.x, y, 20, 24), Icon::Warning, 16.0, t.warning);
            ui.label(Rect::new(r.x + 30, y, r.w - 30, 24), &e, Font::Regular, t.font_size, t.text_dim, Align::Left);
            if ui.button(Rect::new(r.x, y + 40, 120, 34), "Try again")
                && let Some(l) = &self.link
            {
                self.status = None;
                self.idle = None;
                l.request_status();
                l.request_idle_timeout();
            }
            return y + 90 - r.y;
        }
        let password = matches!(self.status, Some(Ok(s)) if s.password);

        // What a locked screen asks for.
        let card = Rect::new(r.x, y, r.w, 96);
        ui.card(card);
        let badge = Rect::new(card.x + 22, card.y + 24, 48, 48);
        let (top, bottom) = if password { (t.accent, t.accent2) } else { (Color::hex(0x6E6E7A), Color::hex(0x45454F)) };
        ui.canvas.fill_rounded_rect_gradient(badge, 24.0, top, bottom);
        ui.icon(badge, Icon::Lock, 22.0, Color::WHITE);
        let (title, detail) = if password {
            ("Your password unlocks the screen", "The lock screen asks for it whenever the screen is locked.")
        } else {
            (
                "Your account has no password",
                "Anyone at this computer can unlock the screen. Set a password on the Users page to keep your files to yourself.",
            )
        };
        let tx = badge.right() + 18;
        ui.label(
            Rect::new(tx, card.y + 18, card.right() - tx - 20, 24),
            title,
            Font::Bold,
            t.font_size + 1.0,
            t.text,
            Align::Left,
        );
        ui.paragraph(Rect::new(tx, card.y + 46, card.right() - tx - 22, 44), detail, t.font_size - 1.0, t.text_dim);
        y = card.bottom() + 28;

        // When the screen locks by itself.
        crate::Settings::section_heading(ui, r.x, y, r.w, "Lock automatically after");
        y += 36;
        y = self.draw_idle(ui, r, y);

        // How to lock.
        y += 10;
        ui.icon(Rect::new(r.x, y, 20, 24), Icon::Info, 16.0, t.text_faint);
        ui.paragraph(
            Rect::new(r.x + 30, y + 3, r.w - 30, 44),
            "Lock the screen at any time with Super+L, from the start menu, or by asking the agent. Wrong passwords make the lock screen wait before it takes another.",
            t.font_size - 1.0,
            t.text_dim,
        );
        y + 60 - r.y
    }

    /// The choice of how long the screen waits without input before it
    /// locks, from `y`; returns the y below it.
    fn draw_idle(&mut self, ui: &mut Ui, r: Rect, mut y: i32) -> i32 {
        let t = ui.theme().clone();
        let shown = match &self.idle {
            None => {
                let wait = "Asking the lock screen\u{2026}";
                ui.label(Rect::new(r.x, y, r.w, 24), wait, Font::Regular, t.font_size, t.text_dim, Align::Left);
                return y + 34;
            }
            Some(Err(e)) => {
                let e = e.to_string();
                ui.icon(Rect::new(r.x, y, 20, 24), Icon::Warning, 16.0, t.warning);
                ui.label(Rect::new(r.x + 30, y, r.w - 30, 24), &e, Font::Regular, t.font_size, t.text_dim, Align::Left);
                return y + 34;
            }
            Some(Ok(seconds)) => *seconds,
        };
        // The time being chosen shows as chosen while the lock service
        // takes it.
        let selected = self.choosing.unwrap_or(shown);
        let mut x = r.x;
        for (seconds, label) in IDLE_CHOICES_S.into_iter().zip(IDLE_LABELS) {
            let w = ui.measure(label, Font::Bold, t.font_size) as i32 + 32;
            // On the next row, where there is no room.
            if x > r.x && x + w > r.right() {
                x = r.x;
                y += 44;
            }
            let kind = if seconds == selected { ButtonKind::Primary } else { ButtonKind::Secondary };
            let clicked = ui.button_full(Rect::new(x, y, w, 36), None, label, kind);
            if clicked && seconds != selected && self.choosing.is_none() {
                self.choose_idle(seconds, label);
            }
            x += w + 8;
        }
        y += 50;
        if let Some(e) = &self.idle_refused {
            ui.icon(Rect::new(r.x, y, 20, 24), Icon::Warning, 16.0, t.warning);
            let used = ui.paragraph(Rect::new(r.x + 30, y + 3, r.w - 30, 48), e, t.font_size - 0.5, t.text);
            y += used.max(24) + 12;
        }
        let detail = format!(
            "The screen locks by itself once the keyboard and the pointer have rested this long, but not while a \
             video, a slideshow or a game plays in view. Until you choose, it locks after {} minutes when your \
             account has a password, and never when it has none.",
            DEFAULT_IDLE_S / 60
        );
        let used = ui.paragraph(Rect::new(r.x, y, r.w, 66), &detail, t.font_size - 1.0, t.text_dim);
        y + used.max(24) + 18
    }
}
