// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The lock screen's states, what moves it from one to the next, and how
//! what it shows moves with time.
//!
//! ```text
//!            key or click            Enter              right
//!  Resting ─────┬───────────▶ Asking ─────▶ Checking ─────────▶ Unlocking ──▶ Fading ──▶ Gone
//!     ▲         │  several      ▲  │  ▲          │                 (locked)     (unlocked)
//!     │         └─▶ Choosing ───┘  │  └─ wrong ──┘
//!     │              ▲    choose   │
//!     │              └───── Esc ───┘
//!     └─ left alone, empty, or Esc
//! ```
//!
//! * **Resting**: the time and the date over the wallpaper. A key or a
//!   click asks for the password, and a key that types a character types
//!   the password's first; with several accounts to sign in, it asks which
//!   first (**Choosing**).
//! * **Choosing**: the accounts that may sign in, one of which the user
//!   chooses (`crate::signin`); then the screen asks for its password.
//! * **Asking**: the wallpaper blurs and dims, and the account's ring, the
//!   field and the line under it rise into view. With no password set,
//!   Enter (or the button) signs in or unlocks. Left alone with nothing
//!   typed for [`REST_AFTER_NS`], or Esc on an empty field, it rests again,
//!   or goes back to the accounts, if it chose one.
//! * **Checking**: the accounts service is checking the password. A light
//!   runs round the ring and nothing typed is taken. A wrong password shakes
//!   the field and says so; too many make the next wait (the accounts
//!   service's `throttle`).
//! * **Unlocking**: the ring swells and fades and the words lift away,
//!   the screen still locked; then the window system unlocks it
//!   ([`Due::Unlock`]) and the lock screen fades out over the desktop
//!   (**Fading**), and closes ([`Due::Close`]).
//!
//! A lock screen fades in over the window system's backdrop as it appears
//! ([`APPEAR_NS`]), but for one shown again over its own fading self.
//! Every animation is a function of the time, so that a frame drawn late
//! (under emulation) shows what it should then, rather than lagging.

use alloc::format;
use alloc::string::String;
use core::f32::consts::TAU;

/// How long a lock screen takes to fade in as it appears.
pub const APPEAR_NS: u64 = 240_000_000;
/// How long the card takes to rise into view (and the wallpaper to blur).
pub const ASK_NS: u64 = 320_000_000;
/// How long the card stays with nothing typed before the screen rests.
pub const REST_AFTER_NS: u64 = 30_000_000_000;
/// How long the field shakes after a wrong password, and how long the
/// line under it says so (unless the user types again first).
pub const SHAKE_NS: u64 = 480_000_000;
pub const WRONG_SHOWN_NS: u64 = 6_000_000_000;
/// How long the dissolve takes before the screen is unlocked, and the fade
/// over the desktop after.
pub const UNLOCK_NS: u64 = 420_000_000;
pub const FADE_NS: u64 = 380_000_000;
/// The pace of frames while something moves.
pub const FRAME_NS: u64 = 16_000_000;
/// How fast the light runs round the ring while a password is checked
/// (turns a second).
const CHECK_TURNS: f32 = 0.9;

/// Where the lock screen is (see the module's comment).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Resting,
    Choosing,
    Asking,
    Checking,
    Unlocking,
    Fading,
    Gone,
}

/// What Enter (or the button) does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Submit {
    /// The password typed (or none, for an account without one) is to be
    /// checked.
    Check,
    /// Nothing: no password is taken now (the screen is not asking for
    /// one, nothing is typed, or too many were wrong).
    Nothing,
}

/// Whom the lock screen asks for, and what for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Ask {
    /// The account it asks for has a password.
    pub password: bool,
    /// The user chooses an account first: several may sign in.
    pub chooses: bool,
    /// It signs the account in, rather than unlocking its session.
    pub signs_in: bool,
}

/// What is due as time passes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Due {
    /// The dissolve is over: the window system unlocks the screen.
    Unlock,
    /// The fade is over: the lock screen closes.
    Close,
}

/// How a line under the field reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Info,
    Warning,
    Error,
}

/// `t` (0 to 1) eased out: fast, then settling.
pub fn ease_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    1.0 - (1.0 - t) * (1.0 - t) * (1.0 - t)
}

/// `t` (0 to 1) eased in and out.
pub fn ease_in_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// How far `now` is through `duration` from `since`, 0 to 1.
fn progress(now: u64, since: u64, duration: u64) -> f32 {
    (now.saturating_sub(since) as f32 / duration.max(1) as f32).clamp(0.0, 1.0)
}

/// A wait as the line under the field says it: "28 seconds", "5 minutes".
pub fn duration(seconds: u64) -> String {
    match seconds {
        0 | 1 => String::from("1 second"),
        2..=59 => format!("{seconds} seconds"),
        _ => match seconds.div_ceil(60) {
            1 => String::from("1 minute"),
            m => format!("{m} minutes"),
        },
    }
}

/// The lock screen (see the module's comment).
#[derive(Debug, Clone)]
pub struct Screen {
    phase: Phase,
    /// When the phase began (ns).
    since: u64,
    /// How far the card has risen when it last changed direction, where it
    /// goes (0 resting, 1 asking), and since when.
    card_from: f32,
    card_to: f32,
    card_since: u64,
    /// When the user last pressed a key or clicked.
    last_input: u64,
    /// When the last wrong password came back, while the line says so.
    wrong_at: Option<u64>,
    /// Whom it asks for.
    ask: Ask,
    /// When it appeared, fading in (`None`: shown at once).
    appeared: Option<u64>,
}

impl Screen {
    /// A lock screen appearing at `now`, resting, that asks as `ask` says.
    pub fn new(now: u64, ask: Ask) -> Screen {
        Screen {
            phase: Phase::Resting,
            since: now,
            card_from: 0.0,
            card_to: 0.0,
            card_since: now,
            last_input: now,
            wrong_at: None,
            ask,
            appeared: Some(now),
        }
    }

    /// The lock screen shown again at `now` (the screen was locked again as
    /// it unlocked): resting, at once.
    pub fn relocked(now: u64, ask: Ask) -> Screen {
        Screen { appeared: None, ..Screen::new(now, ask) }
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// Whom it asks for.
    pub fn ask(&self) -> Ask {
        self.ask
    }

    /// Whether the account asked for has a password (the screen asks for
    /// it).
    pub fn password(&self) -> bool {
        self.ask.password
    }

    /// A password was set or removed meanwhile.
    pub fn set_password(&mut self, password: bool) {
        self.ask.password = password;
    }

    /// Whether the field takes what is typed.
    pub fn takes_keys(&self) -> bool {
        self.phase == Phase::Asking
    }

    /// Whether the user is choosing an account.
    pub fn choosing(&self) -> bool {
        self.phase == Phase::Choosing
    }

    /// The user chose an account at `now`, whose password it now asks for
    /// (`password`, if it has one).
    pub fn choose(&mut self, now: u64, password: bool) {
        self.last_input = now;
        if self.phase == Phase::Choosing {
            self.ask.password = password;
            self.wrong_at = None;
            self.enter(Phase::Asking, now);
        }
    }

    fn enter(&mut self, phase: Phase, now: u64) {
        self.phase = phase;
        self.since = now;
    }

    fn card_towards(&mut self, to: f32, now: u64) {
        if to != self.card_to {
            self.card_from = self.card(now);
            self.card_to = to;
            self.card_since = now;
        }
    }

    /// The user pressed a key or clicked at `now`: a resting screen asks
    /// for the password, or which account first.
    pub fn input(&mut self, now: u64) {
        self.last_input = now;
        if self.phase == Phase::Resting {
            self.enter(if self.ask.chooses { Phase::Choosing } else { Phase::Asking }, now);
            self.card_towards(1.0, now);
        }
    }

    /// The user typed into the field (or emptied it) at `now`: the line no
    /// longer says the last password was wrong.
    pub fn typed(&mut self, now: u64) {
        self.input(now);
        self.wrong_at = None;
    }

    /// The screen rests at `now`: left alone, or Esc where there is
    /// nothing to go back to.
    pub fn rest(&mut self, now: u64) {
        if matches!(self.phase, Phase::Asking | Phase::Choosing) {
            self.enter(Phase::Resting, now);
            self.card_towards(0.0, now);
            self.wrong_at = None;
        }
    }

    /// Esc on an empty field at `now`: back to the accounts, if it chose
    /// one, or the screen rests.
    pub fn back(&mut self, now: u64) {
        self.last_input = now;
        match self.phase {
            Phase::Asking if self.ask.chooses => {
                self.wrong_at = None;
                self.enter(Phase::Choosing, now);
            }
            _ => self.rest(now),
        }
    }

    /// Enter (or the button) at `now`, with something `typed` (or not) and
    /// `wait_s` seconds left before another password is taken.
    pub fn submit(&mut self, now: u64, typed: bool, wait_s: u64) -> Submit {
        self.last_input = now;
        if self.phase != Phase::Asking || wait_s > 0 || (self.ask.password && !typed) {
            return Submit::Nothing;
        }
        self.enter(Phase::Checking, now);
        Submit::Check
    }

    /// The password checked came back at `now`, `right` or not.
    pub fn checked(&mut self, now: u64, right: bool) {
        if self.phase != Phase::Checking {
            return;
        }
        if right {
            self.wrong_at = None;
            self.enter(Phase::Unlocking, now);
        } else {
            self.wrong_at = Some(now);
            self.last_input = now;
            self.enter(Phase::Asking, now);
        }
    }

    /// Moves on to `now` (the field `empty` or not): what is due.
    pub fn tick(&mut self, now: u64, empty: bool) -> Option<Due> {
        match self.phase {
            Phase::Asking | Phase::Choosing if empty && now.saturating_sub(self.last_input) >= REST_AFTER_NS => {
                self.rest(now);
                None
            }
            Phase::Unlocking if now.saturating_sub(self.since) >= UNLOCK_NS => {
                self.enter(Phase::Fading, now);
                Some(Due::Unlock)
            }
            Phase::Fading if now.saturating_sub(self.since) >= FADE_NS => {
                self.enter(Phase::Gone, now);
                Some(Due::Close)
            }
            _ => None,
        }
    }

    /// When a frame is next wanted at `now` (`None`: nothing moves until
    /// the user does something), the field `empty` or not.
    pub fn next_frame(&self, now: u64, empty: bool) -> Option<u64> {
        let card_moving = self.card_from != self.card_to && now.saturating_sub(self.card_since) < ASK_NS;
        let moving = card_moving
            || self.appeared.is_some_and(|at| now.saturating_sub(at) < APPEAR_NS)
            || self.wrong_at.is_some_and(|at| now.saturating_sub(at) < SHAKE_NS)
            || matches!(self.phase, Phase::Checking | Phase::Unlocking | Phase::Fading);
        if moving {
            return Some(now + FRAME_NS);
        }
        let mut due: Option<u64> = None;
        let mut at = |t: u64| due = Some(due.map_or(t, |d| d.min(t)));
        if let Some(w) = self.wrong_at {
            at(w + WRONG_SHOWN_NS);
        }
        if matches!(self.phase, Phase::Asking | Phase::Choosing) && empty {
            at(self.last_input + REST_AFTER_NS);
        }
        due
    }

    /// How far the card has risen into view (0 resting, 1 asking).
    pub fn card(&self, now: u64) -> f32 {
        let k = ease_out(progress(now, self.card_since, ASK_NS));
        self.card_from + (self.card_to - self.card_from) * k
    }

    /// The field's sideways offset after a wrong password, as a fraction of
    /// how far it shakes (-1 to 1): a few swings, dying away.
    pub fn shake(&self, now: u64) -> f32 {
        let Some(at) = self.wrong_at else { return 0.0 };
        let t = progress(now, at, SHAKE_NS);
        if t >= 1.0 {
            return 0.0;
        }
        libm::sinf(t * 3.0 * TAU) * (1.0 - t) * (1.0 - t)
    }

    /// How strongly the ring shows that the last password was wrong (1 as
    /// it comes back, dying away with the shake).
    pub fn flash(&self, now: u64) -> f32 {
        let Some(at) = self.wrong_at else { return 0.0 };
        let t = progress(now, at, SHAKE_NS);
        (1.0 - t) * (1.0 - t)
    }

    /// Whether the line says the last password was wrong at `now`.
    pub fn wrong(&self, now: u64) -> bool {
        self.wrong_at.is_some_and(|at| now.saturating_sub(at) < WRONG_SHOWN_NS)
    }

    /// Where the light running round the ring is while a password is
    /// checked (radians, from the top, clockwise), and how bright (0 to 1,
    /// coming up as it starts).
    pub fn checking(&self, now: u64) -> Option<(f32, f32)> {
        if self.phase != Phase::Checking {
            return None;
        }
        let s = now.saturating_sub(self.since) as f32 / 1e9;
        let turns = s * CHECK_TURNS;
        Some(((turns - libm::floorf(turns)) * TAU, ease_out(s / 0.25)))
    }

    /// How far the dissolve has gone (0 to 1).
    pub fn unlocking(&self, now: u64) -> f32 {
        match self.phase {
            Phase::Unlocking => ease_in_out(progress(now, self.since, UNLOCK_NS)),
            Phase::Fading | Phase::Gone => 1.0,
            _ => 0.0,
        }
    }

    /// How opaque the lock screen is: fading in as it appears, then 1 until
    /// it fades out over the desktop.
    pub fn opacity(&self, now: u64) -> f32 {
        let shown = self.appeared.map_or(1.0, |at| ease_out(progress(now, at, APPEAR_NS)));
        match self.phase {
            Phase::Fading => shown.min(1.0 - ease_in_out(progress(now, self.since, FADE_NS))),
            Phase::Gone => 0.0,
            _ => shown,
        }
    }

    /// What the line under the field says at `now`, if anything, with
    /// `wait_s` seconds left before another password is taken and Caps Lock
    /// on or not: which account to choose, the wait, that the last password
    /// was wrong, that Caps Lock is on, or that no password is set (in that
    /// order).
    pub fn message(&self, now: u64, wait_s: u64, caps_lock: bool) -> Option<(Tone, String)> {
        if self.phase == Phase::Choosing {
            return Some((Tone::Info, String::from("Choose your account")));
        }
        if !matches!(self.phase, Phase::Asking | Phase::Checking) {
            return None;
        }
        if wait_s > 0 {
            return Some((Tone::Error, format!("Too many tries. Try again in {}.", duration(wait_s))));
        }
        if !self.ask.password {
            let what = if self.ask.signs_in { "sign in" } else { "unlock" };
            return Some((Tone::Info, format!("No password is set. Press Enter to {what}.")));
        }
        if self.wrong(now) {
            return Some((Tone::Error, String::from("That password isn't right. Try again.")));
        }
        if caps_lock {
            return Some((Tone::Warning, String::from("Caps Lock is on")));
        }
        None
    }
}

#[cfg(test)]
#[path = "../../../../../verification/unit/shell/components/lock/screen/tests.rs"]
mod tests;
