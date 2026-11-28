// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The lock screen's window: what it draws, and what keys and clicks do
//! there. Its states, what moves it from one to the next and where
//! everything goes are its library's (`screen`, `layout`); this draws
//! them.
//!
//! * **Resting**: the wallpaper under a veil, the time large in its upper
//!   part and the date under it, and at the bottom how to unlock or sign
//!   in.
//! * **Choosing**: with several accounts to sign in, the card rises with
//!   them in a list, each with its picture and full name, one at a time
//!   chosen: Up and Down move, Enter or a click chooses, the wheel scrolls
//!   a long list.
//! * **Asking**: the wallpaper blurs and dims, and the card rises: the
//!   account's picture in the ring of Veda's figure (OS1's, as the agent
//!   and the splash have it), its full name, the password field with its
//!   button, and a line under it for what the user should know (the wait
//!   after wrong passwords, a wrong password, Caps Lock).
//! * **Checking**: a light runs round the ring, and round the button.
//! * **Unlocking**: the ring swells and fades and everything lifts away;
//!   then the whole lock screen fades out over the desktop.
//!
//! The field takes what is typed at the keyboard alone: nothing is copied
//! from it, and nothing pasted into it (`ui`'s `secret_input`). What is
//! typed is wiped from memory as it goes to be checked, and the field
//! keeps room for the longest password, so that its text is never moved
//! (and left behind) as it grows.
//!
//! The volume keys work here as on the desktop, and wake nothing: the
//! volume they set shows for a moment where the hint is
//! (`shell_common::volume`).

use core::f32::consts::FRAC_PI_2;

use gfx::{Align, Color, Rect};
use lock::layout::Layout;
use lock::screen::{Due, Phase, Screen, Submit, Tone};
use lock::signin::{For, Person};
use proto::accounts::MAX_PASSWORD;
use proto::display::{Cursor, WindowKind, WindowSpec, modifiers};
use proto::input::keys;
use runtime::time::DateTime;
use shell_common::{presence, volume};
use ui::window::{Display, WindowError};
use ui::{Font, Host, Icon, Ui};
use zeroize::{Zeroize, Zeroizing};

use crate::backdrop::Backdrop;

/// The resting screen's hint, unlocking a session and signing in.
const HINT: &str = "Press any key or click to unlock";
const HINT_SIGN_IN: &str = "Press any key or click to sign in";
/// What the card says while the accounts are not known.
const UNKNOWN: &str = "The accounts cannot be read now. Try again in a moment.";
/// The colours of the line under the field: a warning (Caps Lock) and an
/// error (a wrong password, the wait), light enough to read on the dimmed
/// wallpaper.
const AMBER: Color = Color::hex(0xFFD27A);
const ROSE: Color = Color::hex(0xFFA3A6);
/// What the ring turns as a wrong password comes back.
const DANGER: Color = Color::hex(0xFF5A63);

/// How long a wallpaper chosen anew takes to come in over the one shown.
const CROSS_FADE_NS: u64 = 450_000_000;

/// What the window asks of the lock service.
pub enum Request {
    /// The password typed (taken out of the field; empty for an account
    /// without one) is to be checked: as account `uid`'s, to sign it in, or
    /// (`None`) as the session account's, to unlock it.
    Check { uid: Option<u32>, password: Zeroizing<String> },
    /// The dissolve is over: the screen is to be unlocked (for an account
    /// whose `password` was typed, or one without).
    Unlock { password: bool },
    /// The fade is over: the window may close.
    Close,
    /// A volume key was pressed, or Volume Down or Up is held, its step
    /// this many percent: the volume is to move.
    Volume(volume::Key, u32),
}

/// The Unix time, in seconds.
fn unix_s() -> u64 {
    runtime::time::unix_time_ns() / 1_000_000_000
}

/// White, `a` opaque (0 to 1).
fn white(a: f32) -> Color {
    Color::rgba(255, 255, 255, (a.clamp(0.0, 1.0) * 255.0 + 0.5) as u8)
}

/// `c` with its opacity multiplied by `a` (0 to 1).
fn faded(c: Color, a: f32) -> Color {
    let alpha = ((c.0 >> 24) as f32 * a.clamp(0.0, 1.0) + 0.5) as u32;
    Color((c.0 & 0x00FF_FFFF) | alpha << 24)
}

/// Text centred in `r`, with a soft shadow under it, legible on any
/// picture.
fn shadowed(ui: &mut Ui, r: Rect, text: &str, font: Font, size: f32, color: Color) {
    let f = ui.ctx.font(font);
    let shadow = faded(Color::rgba(0, 0, 0, 120), (color.0 >> 24) as f32 / 255.0);
    let drop = (size / 28.0).max(1.0) as i32;
    ui.ctx.text.draw_in(&mut ui.canvas, f, size, r.translate(0, drop), text, shadow, Align::Center);
    ui.ctx.text.draw_in(&mut ui.canvas, f, size, r, text, color, Align::Center);
}

/// What the window draws from, beside its host.
struct Face {
    screen: Screen,
    /// Who it is for, as the accounts service last said, and when (Unix
    /// time, s), from which the accounts' waits count down.
    who: For,
    who_at: u64,
    /// The account chosen to sign in (with several to choose from); the one
    /// marked in the list, and the first shown of a list longer than shows.
    chosen: Option<u32>,
    marked: usize,
    first_row: usize,
    /// Why the accounts service refused the last password, other than its
    /// being wrong, while the line says so.
    refusal: Option<String>,
    /// Where everything goes, on a screen of `size`.
    layout: Layout,
    size: (i32, i32),
    /// What is typed.
    field: Zeroizing<String>,
    /// How many characters went to be checked (shown as bullets meanwhile).
    sent: usize,
    caps_lock: bool,
    /// The volume the volume keys set (`None`: there is no sound to set),
    /// and until when it shows.
    volume: Option<(Option<volume::Level>, u64)>,
}

/// The lock screen's window.
pub struct View {
    host: Host,
    face: Face,
    /// When it was opened, and whether it has drawn itself since.
    opened: u64,
    drawn: bool,
}

impl View {
    /// Opens the lock screen on a `w` x `h` screen, for `who`.
    pub fn open(display: &Display, w: i32, h: i32, who: For) -> Result<View, WindowError> {
        let mut spec = WindowSpec::new("Lock screen", w as u32, h as u32);
        spec.kind = WindowKind::Lock;
        spec.x = 0;
        spec.y = 0;
        spec.resizable = false;
        spec.app_id = "lock".into();
        let mut host = Host::new(display, spec)?;
        // The backdrop covers every pixel.
        host.clear = false;
        let now = runtime::time::now_ns();
        let face = Face {
            screen: Screen::new(now, who.ask(None)),
            who,
            who_at: unix_s(),
            chosen: None,
            marked: 0,
            first_row: 0,
            refusal: None,
            layout: Layout::new(w, h),
            size: (w, h),
            field: Zeroizing::new(String::with_capacity(MAX_PASSWORD + 4)),
            sent: 0,
            caps_lock: false,
            volume: None,
        };
        Ok(View { host, face, opened: now, drawn: false })
    }

    /// When it was opened, and whether it has drawn itself since.
    pub fn opened(&self) -> (u64, bool) {
        (self.opened, self.drawn)
    }

    pub fn host(&self) -> &Host {
        &self.host
    }

    /// Whether the window system closed the window (it went away).
    pub fn closed(&self) -> bool {
        self.host.window.closed
    }

    pub fn phase(&self) -> Phase {
        self.face.screen.phase()
    }

    /// Draws it again at the next opportunity (what it shows changed).
    pub fn invalidate(&mut self) {
        self.host.invalidate();
    }

    /// The password sent at `now` was `right`, or not.
    pub fn checked(&mut self, now: u64, right: bool) {
        self.face.screen.checked(now, right);
        self.face.sent = 0;
        self.face.refusal = None;
        self.host.invalidate();
    }

    /// The accounts service took no password at `now`, for `why` (other
    /// than its being wrong): the field asks again, and the line says why.
    pub fn refused(&mut self, now: u64, why: String) {
        self.checked(now, false);
        self.face.refusal = Some(why);
    }

    /// Who the lock screen is for, as the accounts service now says: it
    /// starts again resting if that offers something else than it did, but
    /// while it checks or unlocks; the waits and the passwords of the same
    /// accounts change in place.
    pub fn set_for(&mut self, who: For, now: u64) {
        let face = &mut self.face;
        let busy = matches!(face.screen.phase(), Phase::Checking | Phase::Unlocking | Phase::Fading | Phase::Gone);
        if !face.who.offers_same(&who) && !busy {
            face.chosen = None;
            face.marked = 0;
            face.first_row = 0;
            face.field.zeroize();
            face.screen = Screen::relocked(now, who.ask(None));
        } else {
            face.screen.set_password(who.ask(face.chosen).password);
        }
        face.who = who;
        face.who_at = unix_s();
        self.host.invalidate();
    }

    /// The volume keys set the volume to `level` at `now` (`None`: there is
    /// no sound to set): it shows for a moment.
    pub fn show_volume(&mut self, level: Option<volume::Level>, now: u64) {
        self.face.volume = Some((level, now + volume::SHOWN_NS));
        self.host.invalidate();
    }

    /// The screen was locked again at `now` as it unlocked: the lock screen
    /// rests again, at once.
    pub fn relock(&mut self, now: u64) {
        let face = &mut self.face;
        face.chosen = None;
        face.screen = Screen::relocked(now, face.who.ask(None));
        face.field.zeroize();
        face.sent = 0;
        face.refusal = None;
        self.host.invalidate();
    }

    /// Takes its events and draws over `backdrop` (and `previous`, the one
    /// it replaced, and since when): what it asks of the service.
    pub fn pump(&mut self, backdrop: &Backdrop, previous: Option<(&Backdrop, u64)>) -> Vec<Request> {
        if !self.drawn {
            // It appears from its first frame, which may have waited for the
            // wallpaper.
            self.drawn = true;
            self.face.screen = Screen::new(runtime::time::now_ns(), self.face.who.ask(None));
        }
        let mut out = Vec::new();
        let View { host, face, .. } = self;
        host.pump(|ui| face.update(ui, backdrop, previous, &mut out));
        out
    }
}

impl Face {
    /// The account the card is for: the one chosen, or the only one.
    fn person(&self) -> Option<&Person> {
        self.chosen.and_then(|uid| self.who.person(uid)).or_else(|| self.who.only())
    }

    /// Seconds until another password is taken for the account the card is
    /// for.
    fn wait_s(&self) -> u64 {
        let wait = self.person().map_or(0, |p| p.wait_s as u64);
        wait.saturating_sub(unix_s().saturating_sub(self.who_at))
    }

    fn update(&mut self, ui: &mut Ui, backdrop: &Backdrop, previous: Option<(&Backdrop, u64)>, out: &mut Vec<Request>) {
        let now = ui.now();
        let wait_s = self.wait_s();
        // The window is the screen's size, which the window system says.
        if (ui.width, ui.height) != self.size {
            self.size = (ui.width, ui.height);
            self.layout = Layout::new(ui.width, ui.height);
        }
        self.input(ui, now, wait_s, out);
        if let Some(due) = self.screen.tick(now, self.field.is_empty()) {
            out.push(match due {
                Due::Unlock => Request::Unlock { password: self.screen.password() },
                Due::Close => Request::Close,
            });
        }

        let card = self.screen.card(now);
        let gone = self.screen.unlocking(now);
        // A wallpaper chosen anew comes in over the one it replaces.
        match previous.filter(|(_, since)| now.saturating_sub(*since) < CROSS_FADE_NS) {
            Some((old, since)) => {
                old.draw(&mut ui.canvas, card);
                let t = now.saturating_sub(since) as f32 / CROSS_FADE_NS as f32;
                backdrop.draw_over(&mut ui.canvas, card, lock::screen::ease_in_out(t));
                ui.repaint_at(now + lock::screen::FRAME_NS);
            }
            None => backdrop.draw(&mut ui.canvas, card),
        }
        self.clock(ui, gone);
        // The volume the keys set takes the hint's place for a moment.
        let volume = self.volume.filter(|&(_, until)| now < until);
        self.volume = volume;
        let hint = (1.0 - card) * (1.0 - gone);
        if hint > 0.01 && volume.is_none() {
            self.hint(ui, hint);
        }
        // Drawn from the frame the screen wakes in (unseen as yet), so that
        // the field takes the key that woke it.
        if card > 0.01 || self.screen.phase() != Phase::Resting {
            self.card(ui, now, card, gone, wait_s, out);
        }
        if let Some((level, until)) = volume {
            self.indicator(ui, level, 1.0 - gone);
            ui.repaint_at(until);
        }
        // Fading in over the window system's backdrop, or out over the
        // desktop.
        let opacity = self.screen.opacity(now);
        if opacity < 0.999 {
            let a = (opacity.clamp(0.0, 1.0) * 255.0) as u32;
            let (pixels, _) = ui.canvas.pixels_mut();
            for px in pixels.iter_mut() {
                *px = gfx::color::scale(*px, a);
                gfx::color::keep_scalar();
            }
        }

        if let Some(t) = self.screen.next_frame(now, self.field.is_empty()) {
            ui.repaint_at(t);
        }
        // The clock's next minute, and the wait's next second.
        let wall = runtime::time::unix_time_ns();
        ui.repaint_at(now + 60_000_000_000 - wall % 60_000_000_000);
        if wait_s > 0 {
            ui.repaint_at(now + 1_000_000_000 - wall % 1_000_000_000);
        }
    }

    /// What the keys and the clicks of this frame do (the field takes its
    /// own as it is drawn).
    fn input(&mut self, ui: &mut Ui, now: u64, wait_s: u64, out: &mut Vec<Request>) {
        if let Some(k) = ui.input.keys.last() {
            self.caps_lock = k.modifiers & modifiers::CAPS_LOCK != 0;
        }
        // The volume keys are the sound's, and wake nothing.
        for k in &ui.input.keys {
            if let Some(key) = volume::Key::of(k.code) {
                out.push(Request::Volume(key, volume::step(k.modifiers)));
            }
        }
        // Any other key but Esc, or a click, asks a resting screen for the
        // password: a key that types a character types its first, as the
        // field is drawn in this frame.
        let key = ui.input.keys.iter().any(|k| k.code != keys::ESC && volume::Key::of(k.code).is_none());
        let click = ui.input.pressed.iter().any(|p| *p);
        if key || click {
            self.screen.input(now);
        }
        let enter = ui.input.key(keys::ENTER) || ui.input.key(keys::KPENTER);
        if self.screen.choosing() {
            return self.choose_keys(ui, now, enter);
        }
        if !self.screen.takes_keys() {
            return;
        }
        if ui.input.key(keys::ESC) {
            if self.field.is_empty() {
                self.screen.back(now);
                if self.screen.choosing() {
                    self.chosen = None;
                    self.refusal = None;
                }
            } else {
                self.field.zeroize();
                self.screen.typed(now);
            }
        }
        // With no password set, Enter signs in or unlocks (the field is not
        // there to take it).
        if !self.screen.password() && enter {
            self.submit(now, wait_s, out);
        }
    }

    /// The keys of a frame in which the user chooses an account: Up and
    /// Down (and Home and End) mark one, Enter chooses it, Esc rests.
    fn choose_keys(&mut self, ui: &mut Ui, now: u64, enter: bool) {
        let count = self.who.choices().len();
        if count == 0 {
            return;
        }
        for k in &ui.input.keys {
            match k.code {
                keys::UP => self.marked = self.marked.saturating_sub(1),
                keys::DOWN => self.marked = (self.marked + 1).min(count - 1),
                keys::HOME => self.marked = 0,
                keys::END => self.marked = count - 1,
                _ => {}
            }
        }
        if ui.input.key(keys::ESC) {
            self.screen.rest(now);
        } else if enter {
            self.choose(now, self.marked);
        }
    }

    /// The user chose the account at `index` of the list at `now`.
    fn choose(&mut self, now: u64, index: usize) {
        let Some(p) = self.who.choices().get(index) else { return };
        let (uid, password) = (p.uid, p.password);
        self.marked = index;
        self.chosen = Some(uid);
        self.refusal = None;
        self.screen.choose(now, password);
    }

    /// Enter, or the button: the password (or none, for an account without
    /// one) goes to be checked, to sign the account in or to unlock.
    fn submit(&mut self, now: u64, wait_s: u64, out: &mut Vec<Request>) {
        let Some(person) = self.person() else { return };
        let uid = self.who.signs_in().then_some(person.uid);
        if self.screen.submit(now, !self.field.is_empty(), wait_s) == Submit::Check {
            self.sent = self.field.chars().count();
            self.refusal = None;
            let mut password = Zeroizing::new(String::with_capacity(self.field.len()));
            password.push_str(&self.field);
            self.field.zeroize();
            out.push(Request::Check { uid, password });
        }
    }

    /// The volume the keys set (`None`: there is no sound to set), `a`
    /// opaque, on a veil of its own.
    fn indicator(&self, ui: &mut Ui, level: Option<volume::Level>, a: f32) {
        let l = &self.layout;
        let r = l.volume;
        ui.canvas.fill_rounded_rect(r, r.h as f32 / 2.0, faded(Color::rgba(0, 0, 0, 120), a));
        volume::draw(ui, r, level, l.unit, white(0.95 * a), white(a));
    }

    /// The time and the date, lifting away as the screen unlocks.
    fn clock(&self, ui: &mut Ui, gone: f32) {
        let l = &self.layout;
        let lift = -(gone * l.rise as f32 * 1.6) as i32;
        let a = 1.0 - gone;
        let t = DateTime::now();
        let time = format!("{:02}:{:02}", t.hour, t.minute);
        shadowed(ui, l.clock.translate(0, lift), &time, Font::Regular, l.clock_size, white(0.97 * a));
        let date = format!("{} {} {}", t.weekday_name(), t.day, t.month_name());
        shadowed(ui, l.date.translate(0, lift), &date, Font::Regular, l.date_size, white(0.86 * a));
    }

    /// How to unlock or sign in, at the bottom of a resting screen.
    fn hint(&self, ui: &mut Ui, a: f32) {
        let l = &self.layout;
        let size = l.hint_size;
        let hint = if self.who.signs_in() { HINT_SIGN_IN } else { HINT };
        let icon = (size * 1.2) as i32;
        let gap = (8.0 * l.unit) as i32;
        let text_w = ui.measure(hint, Font::Regular, size) as i32;
        let x = (ui.width - (icon + gap + text_w)) / 2;
        let glyph = Rect::new(x, l.hint.y + (l.hint.h - icon) / 2, icon, icon);
        Icon::Lock.draw(&mut ui.canvas, glyph.translate(0, 1), icon as f32, faded(Color::rgba(0, 0, 0, 110), a));
        Icon::Lock.draw(&mut ui.canvas, glyph, icon as f32, white(0.82 * a));
        let text = Rect::new(x + icon + gap, l.hint.y, text_w + 2, l.hint.h);
        let f = ui.ctx.font(Font::Regular);
        ui.ctx.text.draw_in(
            &mut ui.canvas,
            f,
            size,
            text.translate(0, 1),
            hint,
            faded(Color::rgba(0, 0, 0, 120), a),
            Align::Left,
        );
        ui.ctx.text.draw_in(&mut ui.canvas, f, size, text, hint, white(0.82 * a), Align::Left);
    }

    /// The card: the ring and the account's picture, its name, the field
    /// and the line under it (or the accounts to choose from), `card` of the
    /// way into view and `gone` of the way out.
    fn card(&mut self, ui: &mut Ui, now: u64, card: f32, gone: f32, wait_s: u64, out: &mut Vec<Request>) {
        let l = self.layout;
        let rise = ((1.0 - card) * l.rise as f32) as i32 - (gone * l.rise as f32) as i32;
        let a = card * (1.0 - gone);
        if self.screen.choosing() {
            self.chooser(ui, now, rise, a);
            self.message(ui, now, rise, a, wait_s);
            return;
        }
        let th = ui.theme().clone();
        let (cx, cy, r) = l.avatar;
        let (fx, fy) = (cx as f32, (cy + rise) as f32);

        // A soft light around the ring while it asks; the ring itself,
        // turning red for a wrong password, swelling as it unlocks, with a
        // light running round it while the password is checked.
        presence::glow(&mut ui.canvas, fx, fy, l.ring, l.ring_width, l.ring * 0.34, 0.16 * a);
        match self.screen.checking(now) {
            Some((angle, strength)) => {
                let peak = (255.0 * a) as u8;
                let base = (90.0 * a + 60.0 * a * (1.0 - strength)) as u8;
                let w = l.ring_width * 1.6;
                presence::ring_with_light(&mut ui.canvas, fx, fy, l.ring, w, angle - FRAC_PI_2, base, peak);
            }
            None => {
                let flash = self.screen.flash(now);
                let color = white(1.0).lerp(DANGER, flash);
                let swell = 1.0 + 0.32 * gone;
                let ring = faded(color, (0.78 + 0.22 * flash) * a * (1.0 - gone * 0.4));
                let w = l.ring_width * (1.0 + 0.6 * flash + gone);
                presence::ring(&mut ui.canvas, fx, fy, l.ring * swell, w, 0.0, 0.0, ring);
            }
        }

        // The user's picture: the accent's gradient and the user's glyph, as
        // in the start menu.
        let pic = Rect::new(cx - r, cy + rise - r, 2 * r, 2 * r);
        let unit = l.unit;
        ui.canvas.draw_shadow(
            pic.translate(0, (6.0 * unit) as i32),
            r,
            (10.0 * unit) as i32,
            faded(Color::BLACK, 0.22 * a),
        );
        ui.canvas.fill_rounded_rect_gradient(pic, r as f32, faded(th.accent, a), faded(th.accent2, a));
        Icon::User.draw(&mut ui.canvas, pic, r as f32 * 1.05, white(a));

        let Some(name) = self.person().map(|p| p.full_name.clone()) else {
            // No one to sign in or unlock for, until the accounts service says.
            shadowed(ui, l.message.translate(0, rise), UNKNOWN, Font::Regular, l.message_size, faded(AMBER, a));
            return;
        };
        shadowed(ui, l.name.translate(0, rise), &name, Font::Bold, l.name_size, white(a));
        if self.screen.password() {
            self.field(ui, now, rise, a, wait_s, out);
        } else {
            self.unlock_button(ui, now, rise, a, wait_s, out);
        }
        self.message(ui, now, rise, a, wait_s);
    }

    /// The line under the field (or the list), if it says anything.
    fn message(&self, ui: &mut Ui, now: u64, rise: i32, a: f32, wait_s: u64) {
        let l = self.layout;
        let said = match (&self.refusal, self.screen.message(now, wait_s, self.caps_lock)) {
            // Why the last password was refused, in place of its being wrong.
            (Some(why), Some((Tone::Error, _))) if wait_s == 0 => Some((Tone::Error, why.clone())),
            (_, said) => said,
        };
        if let Some((tone, text)) = said {
            let color = match tone {
                Tone::Info => white(0.82),
                Tone::Warning => AMBER,
                Tone::Error => ROSE,
            };
            shadowed(ui, l.message.translate(0, rise), &text, Font::Regular, l.message_size, faded(color, a));
        }
    }

    /// The accounts to choose from: a row each, the one marked lit, as many
    /// as fit, scrolled to keep the marked one in view.
    fn chooser(&mut self, ui: &mut Ui, now: u64, rise: i32, a: f32) {
        let l = self.layout;
        let count = self.who.choices().len();
        if count == 0 {
            return;
        }
        let area = l.chooser.translate(0, rise);
        // The wheel moves the mark a row a notch.
        let (_, wheel) = ui.input.scroll;
        if wheel != 0 && ui.hovered(area) {
            let moved = self.marked as i64 - wheel.signum() as i64;
            self.marked = moved.clamp(0, count as i64 - 1) as usize;
        }
        self.marked = self.marked.min(count - 1);
        let rows = l.rows.min(count);
        if self.marked < self.first_row {
            self.first_row = self.marked;
        } else if self.marked >= self.first_row + rows {
            self.first_row = self.marked + 1 - rows;
        }
        self.first_row = self.first_row.min(count - rows);
        // Centred where the card is, however few.
        let top = area.y + (l.rows - rows) as i32 * l.row_h / 2;
        let th = ui.theme().clone();
        let mut chosen = None;
        for (i, person) in self.who.choices().iter().enumerate().skip(self.first_row).take(rows) {
            let row = Rect::new(area.x, top + (i - self.first_row) as i32 * l.row_h, area.w, l.row_h);
            let resp = ui.interact(ui.id(&format!("account-{}", person.uid)), row.inset(0, 2, 0, 2));
            if resp.hovered {
                ui.set_cursor(Cursor::Hand);
            }
            let lit = i == self.marked || resp.hovered;
            let pill = row.inset(0, (4.0 * l.unit) as i32, 0, (4.0 * l.unit) as i32);
            let radius = pill.h as f32 / 2.0;
            ui.canvas.fill_rounded_rect(pill, radius, faded(Color::rgba(255, 255, 255, if lit { 46 } else { 20 }), a));
            if i == self.marked {
                ui.canvas.stroke_rounded_rect(pill, radius, (1.5 * l.unit).max(1.0), white(0.55 * a));
            }
            // The account's picture, as on the card, then its full name.
            let r = l.row_avatar;
            let pic =
                Rect::new(pill.x + (pill.h - 2 * r) / 2 + (4.0 * l.unit) as i32, pill.y + pill.h / 2 - r, 2 * r, 2 * r);
            ui.canvas.fill_rounded_rect_gradient(pic, r as f32, faded(th.accent, a), faded(th.accent2, a));
            Icon::User.draw(&mut ui.canvas, pic, r as f32 * 1.05, white(a));
            let gap = (12.0 * l.unit) as i32;
            let text = Rect::new(pic.right() + gap, pill.y, pill.right() - pic.right() - 2 * gap, pill.h);
            let font = ui.ctx.font(Font::Bold);
            let shown = ui.ctx.text.ellipsize(font, l.row_size, &person.full_name, text.w as f32);
            ui.ctx.text.draw_in(&mut ui.canvas, font, l.row_size, text, &shown, white(a), Align::Left);
            if resp.clicked {
                chosen = Some(i);
            }
        }
        // More above or below: a hint of them at the list's edges.
        let more = |ui: &mut Ui, y: i32, icon: Icon| {
            let s = (14.0 * l.unit) as i32;
            icon.draw(&mut ui.canvas, Rect::new(area.x + (area.w - s) / 2, y - s / 2, s, s), s as f32, white(0.6 * a));
        };
        if self.first_row > 0 {
            more(ui, top - (6.0 * l.unit) as i32, Icon::ChevronUp);
        }
        if self.first_row + rows < count {
            more(ui, top + rows as i32 * l.row_h + (6.0 * l.unit) as i32, Icon::ChevronDown);
        }
        if let Some(i) = chosen {
            self.choose(now, i);
        }
    }

    /// The password field, a pill of frosted glass, with its button.
    fn field(&mut self, ui: &mut Ui, now: u64, rise: i32, a: f32, wait_s: u64, out: &mut Vec<Request>) {
        let l = self.layout;
        let shake = (self.screen.shake(now) * l.shake as f32) as i32;
        let f = l.field.translate(shake, rise);
        let radius = f.h as f32 / 2.0;
        let asking = self.screen.takes_keys() && wait_s == 0;
        let checking = self.screen.phase() == Phase::Checking;
        ui.canvas.draw_shadow(
            f.translate(0, (3.0 * l.unit) as i32),
            f.h / 2,
            (12.0 * l.unit) as i32,
            faded(Color::BLACK, 0.22 * a),
        );
        ui.canvas.fill_rounded_rect(f, radius, faded(Color::rgba(255, 255, 255, 34), a));
        let border = if asking { 0.62 } else { 0.28 };
        ui.canvas.stroke_rounded_rect(f, radius, (1.5 * l.unit).max(1.0), white(border * a));

        let submit = l.submit.translate(shake, rise);
        let pad = (12.0 * l.unit) as i32;
        let text = Rect::new(f.x + pad, f.y, submit.x - f.x - pad - (4.0 * l.unit) as i32, f.h);
        if asking {
            // The toolkit's text box, made see-through: the pill is its box.
            let theme = ui.ctx.theme.clone();
            {
                let t = &mut ui.ctx.theme;
                for c in [&mut t.bg, &mut t.control, &mut t.control_hover, &mut t.border, &mut t.accent] {
                    *c = Color::TRANSPARENT;
                }
                t.text = white(a);
                t.text_faint = white(0.5 * a);
                t.selection = Color::rgba(255, 255, 255, 56);
                t.font_size = l.text_size;
                t.radius = 0.0;
            }
            ui.focus_text_input("password");
            let resp = ui.secret_input(text, "password", &mut self.field, "Password");
            ui.ctx.theme = theme;
            if resp.changed {
                self.screen.typed(now);
            }
            if resp.submitted {
                self.submit(now, wait_s, out);
            }
        } else {
            // Being checked: the bullets that went; waiting: nothing taken.
            let bullets: String = core::iter::repeat_n('\u{2022}', if checking { self.sent } else { 0 }).collect();
            let (shown, color) =
                if bullets.is_empty() { ("Password", white(0.32 * a)) } else { (bullets.as_str(), white(0.75 * a)) };
            let font = ui.ctx.font(Font::Regular);
            let inner = text.inset((10.0 * l.unit).min(10.0) as i32, 0, 0, 0);
            ui.ctx.text.draw_in(&mut ui.canvas, font, l.text_size, inner, shown, color, Align::Left);
        }

        // The button: bright once there is something to check.
        let resp = ui.interact(ui.id("submit"), submit);
        let ready = asking && !self.field.is_empty();
        let (scx, scy) = (submit.x as f32 + submit.w as f32 / 2.0, submit.y as f32 + submit.h as f32 / 2.0);
        let th = ui.theme().clone();
        let bg = match (ready, resp.hovered) {
            (true, true) => th.accent_hover,
            (true, false) => th.accent,
            (false, _) => Color::rgba(255, 255, 255, 30),
        };
        ui.canvas.fill_circle(scx, scy, submit.w as f32 / 2.0, faded(bg, a));
        match self.screen.checking(now) {
            Some((angle, _)) => {
                let (r, w) = (submit.w as f32 * 0.24, (2.0 * l.unit).max(1.5));
                presence::ring_with_light(
                    &mut ui.canvas,
                    scx,
                    scy,
                    r,
                    w,
                    angle - FRAC_PI_2,
                    (60.0 * a) as u8,
                    (255.0 * a) as u8,
                );
            }
            None => {
                let glyph = white(if ready { 1.0 } else { 0.55 } * a);
                Icon::ChevronRight.draw(&mut ui.canvas, submit, submit.w as f32 * 0.55, glyph);
            }
        }
        if resp.hovered && ready {
            ui.set_cursor(Cursor::Hand);
        }
        if resp.clicked && ready {
            self.submit(now, wait_s, out);
        }
    }

    /// With no password set: a button that signs in or unlocks (Enter does
    /// too).
    fn unlock_button(&mut self, ui: &mut Ui, now: u64, rise: i32, a: f32, wait_s: u64, out: &mut Vec<Request>) {
        let l = self.layout;
        let w = l.field.w.min((220.0 * l.unit) as i32);
        let r = Rect::new(l.field.x + (l.field.w - w) / 2, l.field.y + rise, w, l.field.h);
        let resp = ui.interact(ui.id("unlock"), r);
        let th = ui.theme().clone();
        let (top, bottom) = if resp.hovered { (th.accent_hover, th.accent2) } else { (th.accent, th.accent2) };
        ui.canvas.draw_shadow(
            r.translate(0, (3.0 * l.unit) as i32),
            r.h / 2,
            (12.0 * l.unit) as i32,
            faded(Color::BLACK, 0.25 * a),
        );
        ui.canvas.fill_rounded_rect_gradient(r, r.h as f32 / 2.0, faded(top, a), faded(bottom, a));
        let label = if self.who.signs_in() { "Sign in" } else { "Unlock" };
        ui.label(r, label, Font::Bold, l.text_size, white(a), Align::Center);
        if resp.hovered {
            ui.set_cursor(Cursor::Hand);
        }
        if resp.clicked {
            self.submit(now, wait_s, out);
        }
    }
}
