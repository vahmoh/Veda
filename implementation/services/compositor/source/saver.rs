// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The screensaver: once no input has come for the time the screensaver
//! service sets (`display::set_saver_timeout`; never until it does), the
//! window system shows the service's windows (`WindowKind::Saver`) over
//! everything, the lock screen too, until input comes.
//!
//! * **When.** The time counts as the idle lock's does ([`crate::idle`]):
//!   from the last input, the last unlock, or the moment the screen
//!   stopped being kept awake, and it comes on only while no window keeps
//!   the screen awake. It also counts from the moment it last ended,
//!   however it did, so that neither a service that ends it nor one that
//!   keeps restarting brings it straight back. The service may start it at
//!   once ([`Wm::start_saver`], a preview) and end it ([`Wm::stop_saver`]);
//!   only it may, and only while it is connected does the screensaver come
//!   on: its last connection going ends it, and the time with it.
//! * **How it looks.** The service draws opaque pictures, and the window
//!   system fades them: in over what the screen shows, smoothly, from the
//!   first frame composed after one of its windows has drawn itself
//!   ([`FADE_IN_NS`]); out, quickly, from wherever the fade was as it
//!   ends ([`FADE_OUT_NS`]), so that the screen answers at once. Once it
//!   has faded in, it alone is shown: the windows behind it are neither
//!   drawn nor told that their frames were shown, as behind the lock, so
//!   that nothing draws for a screen nobody sees; but for the lock screen,
//!   which draws rarely, and is so ready (faded in, its clock right) when
//!   the screensaver goes. The pointer is hidden.
//! * **Input.** The screensaver takes neither the focus nor the pointer:
//!   the keyboard stays with the window that had it, popups stay open, and
//!   everything else as the user left it, but for the Alt+Tab switcher,
//!   which closes without a choice (Alt's release, which ends nothing,
//!   would choose a window behind it), and Super held, whose release opens
//!   no start menu. The window system takes the first press of a key or a
//!   button, a turn of the wheel, or the pointer moving more than
//!   [`WAKE_DISTANCE`] pixels from where it was: the screensaver ends, and
//!   the press goes no further, nor its repeats or its release, so that
//!   waking the screen types nothing, clicks nothing and opens no start
//!   menu. Movement goes on as usual once the pointer has ended it. The
//!   media keys are the player's, as ever ([`crate::media`]), and leave it
//!   on: pausing the music needs no screen. A preview ignores the pointer
//!   in its first second ([`PREVIEW_GRACE_NS`]), so that the hand that
//!   asked for it may leave the mouse.
//! * **The agent** saying that the user is there (`display::user_active`)
//!   ends it as input would (but a preview, which the agent may show at the
//!   user's word and then talk over, lasts until input).
//! * **The lock** goes on beneath it: the idle lock locks the screen on
//!   time, and the screensaver ending then shows the lock screen, which
//!   has the keyboard.
//!
//! The compositor waits until [`Wm::saver_deadline`], calls
//! [`Wm::check_saver`] after everything it does, and tells the service
//! whether the screensaver is on (`display::watch_saver`); the fades move
//! on as frames are composed ([`Wm::advance`]).

use proto::display::{DisplayError, WindowKind};

use crate::clients::Role;
use crate::wm::Wm;

/// How long the screensaver takes to fade in, from its first frame.
pub const FADE_IN_NS: u64 = 1_200_000_000;
/// How long it takes to fade out, from wherever its fade was.
pub const FADE_OUT_NS: u64 = 280_000_000;
/// How far the pointer may move (pixels) before it ends the screensaver:
/// a mouse nudged on the desk does not.
pub const WAKE_DISTANCE: i32 = 8;
/// How long a preview lets the pointer move.
pub const PREVIEW_GRACE_NS: u64 = 1_000_000_000;

/// Where the screensaver is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Phase {
    /// Coming on: fading in from opacity `from`, from `drawn` (the first
    /// frame composed after one of its windows had drawn itself; `None`
    /// until then).
    In { drawn: Option<u64>, from: f32 },
    /// On, faded in: it alone is shown.
    On,
    /// Going: fading out from opacity `from`, from `since`.
    Out { since: u64, from: f32 },
}

/// The screensaver, from the moment it comes on until it has faded out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Saver {
    pub phase: Phase,
    /// Its service started it (a preview), rather than the want of input.
    pub preview: bool,
    /// When it came on.
    pub started: u64,
    /// Where the pointer was as it came on (or last moved, in a preview's
    /// grace): how far it moves is measured from there.
    pub anchor: (i32, i32),
}

/// How far `now` is through `duration` from `since`, 0 to 1.
fn progress(now: u64, since: u64, duration: u64) -> f32 {
    (now.saturating_sub(since) as f32 / duration.max(1) as f32).clamp(0.0, 1.0)
}

/// `t` (0 to 1) eased in and out.
fn smoothstep(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

/// `t` (0 to 1) eased out: fast, then settling.
fn ease_out(t: f32) -> f32 {
    1.0 - (1.0 - t) * (1.0 - t) * (1.0 - t)
}

impl<M> Wm<M> {
    // ---- the screensaver service ----------------------------------------------

    /// `client` sets how long the screen waits without input before the
    /// screensaver comes on: `seconds` (0: never). Only the screensaver
    /// service may.
    pub fn set_saver_timeout(&mut self, client: u64, seconds: u32) -> Result<(), DisplayError> {
        if self.role(client) != Role::Saver {
            return Err(DisplayError::Denied);
        }
        self.saver_timeout = u64::from(seconds) * 1_000_000_000;
        Ok(())
    }

    /// How long the screen waits without input before the screensaver
    /// comes on (ns; 0: never).
    pub fn saver_timeout(&self) -> u64 {
        self.saver_timeout
    }

    /// `client` starts the screensaver at `now` (a preview): only the
    /// screensaver service may.
    pub fn start_saver(&mut self, client: u64, now: u64) -> Result<(), DisplayError> {
        self.now = now;
        if self.role(client) != Role::Saver {
            return Err(DisplayError::Denied);
        }
        if !self.saver_on() {
            self.come_on(now, true);
        }
        Ok(())
    }

    /// `client` ends the screensaver at `now`: only the screensaver service
    /// may.
    pub fn stop_saver(&mut self, client: u64, now: u64) -> Result<(), DisplayError> {
        self.now = now;
        if self.role(client) != Role::Saver {
            return Err(DisplayError::Denied);
        }
        self.end_saver(now);
        Ok(())
    }

    /// Whether `client` may hear whether the screensaver is on
    /// (`display::watch_saver`): the screensaver service may.
    pub fn may_watch_saver(&self, client: u64) -> Result<(), DisplayError> {
        if self.role(client) == Role::Saver { Ok(()) } else { Err(DisplayError::Denied) }
    }

    // ---- what it is now ---------------------------------------------------------

    /// The screensaver, from the moment it comes on until it has faded out.
    pub fn saver(&self) -> Option<&Saver> {
        self.saver.as_ref()
    }

    /// Whether the screensaver is on: coming on or faded in (input ends
    /// it), not fading out.
    pub fn saver_on(&self) -> bool {
        self.saver.is_some_and(|s| matches!(s.phase, Phase::In { .. } | Phase::On))
    }

    /// Whether its windows are shown: on, or fading out.
    pub fn saver_shown(&self) -> bool {
        self.saver.is_some()
    }

    /// Whether it hides everything else: faded in, one of its windows
    /// having drawn itself.
    pub fn saver_covers(&self) -> bool {
        self.saver.is_some_and(|s| s.phase == Phase::On) && self.saver_drawn()
    }

    /// Whether it is fading in or out, which every frame shows.
    pub fn saver_fading(&self) -> bool {
        self.saver.is_some_and(|s| matches!(s.phase, Phase::In { drawn: Some(_), .. } | Phase::Out { .. }))
    }

    /// How opaque its windows are at `now` (0 to 1).
    pub fn saver_opacity(&self, now: u64) -> f32 {
        match self.saver.map(|s| s.phase) {
            None => 0.0,
            Some(Phase::In { drawn: None, from }) => from,
            Some(Phase::In { drawn: Some(at), from }) => {
                from + (1.0 - from) * smoothstep(progress(now, at, FADE_IN_NS))
            }
            Some(Phase::On) => 1.0,
            Some(Phase::Out { since, from }) => from * (1.0 - ease_out(progress(now, since, FADE_OUT_NS))),
        }
    }

    /// Whether the screensaver service is connected.
    fn saver_connected(&self) -> bool {
        self.clients.values().any(|c| c.role == Role::Saver)
    }

    /// Whether one of its windows has drawn itself.
    fn saver_drawn(&self) -> bool {
        self.windows.values().any(|w| w.kind == WindowKind::Saver && w.surface.size().is_some())
    }

    // ---- coming on and ending ------------------------------------------------------

    /// When the screensaver comes on for want of input, unless input comes
    /// first: none while it never does, is on, is kept from coming (no
    /// service, or a window keeps the screen awake: whatever ends that wakes
    /// the compositor); at once when the screen is no longer kept awake,
    /// for [`Wm::check_saver`] to note when that was.
    pub fn saver_deadline(&self) -> Option<u64> {
        if self.saver_timeout == 0 || self.saver_on() || !self.saver_connected() || self.kept_awake() {
            None
        } else if self.idle_held {
            Some(0)
        } else {
            Some(self.idle_since.max(self.saver_ended).saturating_add(self.saver_timeout))
        }
    }

    /// Starts the screensaver if no input has come for its timeout by
    /// `now`, nor has it ended since, and nothing keeps the screen awake;
    /// whether it did.
    pub fn check_saver(&mut self, now: u64) -> bool {
        if self.saver_timeout == 0 || self.saver_on() || !self.saver_connected() {
            return false;
        }
        if self.kept_awake() {
            self.idle_held = true;
            return false;
        }
        if core::mem::take(&mut self.idle_held) {
            // It stopped being kept awake since the last look: the time
            // counts from now (as the idle lock's).
            self.active(now);
            return false;
        }
        if now < self.idle_since.max(self.saver_ended).saturating_add(self.saver_timeout) {
            return false;
        }
        self.now = now;
        self.come_on(now, false);
        true
    }

    /// The screensaver comes on at `now`, by its service's word (`preview`)
    /// or for want of input: it fades in from where it is (nothing, or what
    /// is left of its fading out). The focus, popups and the windows stay
    /// as they are, and input is the window system's to take (see the
    /// module's comment).
    fn come_on(&mut self, now: u64, preview: bool) {
        let from = self.saver_opacity(now);
        let drawn = self.saver_drawn().then_some(now);
        self.saver = Some(Saver { phase: Phase::In { drawn, from }, preview, started: now, anchor: self.pointer });
        // A key held as it comes on repeats no more for anyone, Super held
        // opens no start menu as it is released, and the switcher closes.
        self.keyboard.reset_repeat();
        self.keyboard.forget_tap();
        self.close_switcher(false);
        let screen = self.screen();
        self.damage.add(screen);
    }

    /// The screensaver ends at `now` (input came, the agent said the user
    /// is there, or its service ended it): it fades out from where it is.
    pub(crate) fn end_saver(&mut self, now: u64) {
        if !self.saver_on() {
            return;
        }
        let from = self.saver_opacity(now);
        self.saver_ended = now;
        self.saver = match self.saver {
            Some(s) if from > 0.0 => Some(Saver { phase: Phase::Out { since: now, from }, ..s }),
            _ => None,
        };
        let screen = self.screen();
        self.damage.add(screen);
    }

    /// The screensaver service's last connection went: the screensaver ends
    /// at once (its windows are gone), and does not come on again until it
    /// is back and says when.
    pub(crate) fn saver_gone(&mut self) {
        if self.saver.take().is_some() {
            let screen = self.screen();
            self.damage.add(screen);
        }
        self.saver_timeout = 0;
        self.saver_ended = self.saver_ended.max(self.now);
    }

    /// Moves the fades on to `now`, a frame's time: the fade in starts with
    /// the first frame after one of its windows has drawn itself, and the
    /// screensaver is gone once it has faded out. While it fades, every
    /// frame shows it.
    pub(crate) fn advance_saver(&mut self, now: u64) {
        let fading = self.saver_fading();
        let drawn = self.saver_drawn();
        let Some(s) = &mut self.saver else { return };
        match s.phase {
            Phase::In { drawn: None, from } if drawn => s.phase = Phase::In { drawn: Some(now), from },
            Phase::In { drawn: Some(at), .. } if now >= at.saturating_add(FADE_IN_NS) => s.phase = Phase::On,
            Phase::Out { since, .. } if now >= since.saturating_add(FADE_OUT_NS) => self.saver = None,
            _ => {}
        }
        if fading || self.saver_fading() {
            let screen = self.screen();
            self.damage.add(screen);
        }
    }

    // ---- input --------------------------------------------------------------------

    /// Key `code` went down or up at `now`: whether the screensaver took it
    /// (a press that ends it, or the release of one), which no window hears.
    pub(crate) fn saver_key(&mut self, code: u16, pressed: bool, now: u64) -> bool {
        if !pressed {
            return self.woken_keys.remove(&code);
        }
        if !self.saver_on() {
            return false;
        }
        self.woken_keys.insert(code);
        // Nor does it repeat.
        self.keyboard.reset_repeat();
        self.end_saver(now);
        true
    }

    /// Whether key `code`'s press ended the screensaver: its repeats go
    /// nowhere either.
    pub(crate) fn woke_with(&self, code: u16) -> bool {
        self.woken_keys.contains(&code)
    }

    /// Button `button` (at most 7) went down or up at `now`: whether the
    /// screensaver took it (a press that ends it, or the release of one).
    pub(crate) fn saver_button(&mut self, button: u8, pressed: bool, now: u64) -> bool {
        let bit = 1u8 << button.min(7);
        if !pressed {
            let woke = self.woken_buttons & bit != 0;
            self.woken_buttons &= !bit;
            return woke;
        }
        if !self.saver_on() {
            return false;
        }
        self.woken_buttons |= bit;
        self.end_saver(now);
        true
    }

    /// The wheel turned: whether the screensaver took it, ending.
    pub(crate) fn saver_scroll(&mut self) -> bool {
        if !self.saver_on() {
            return false;
        }
        self.end_saver(self.now);
        true
    }

    /// The pointer moved to (`x`, `y`): whether the screensaver keeps the
    /// movement from everyone else (it ends it only once the pointer has
    /// gone [`WAKE_DISTANCE`] from where it was, or after a preview's
    /// grace).
    pub(crate) fn saver_motion(&mut self, x: i32, y: i32) -> bool {
        let now = self.now;
        let Some(s) = &mut self.saver else { return false };
        if !matches!(s.phase, Phase::In { .. } | Phase::On) {
            return false;
        }
        if s.preview && now < s.started.saturating_add(PREVIEW_GRACE_NS) {
            s.anchor = (x, y);
            return true;
        }
        let (dx, dy) = (i64::from(x - s.anchor.0), i64::from(y - s.anchor.1));
        let reach = i64::from(WAKE_DISTANCE);
        if dx * dx + dy * dy <= reach * reach {
            return true;
        }
        self.end_saver(now);
        false
    }

    /// The agent says the user is there at `now`: the screensaver ends as
    /// it would for input, but for a preview, which the agent may have
    /// started at the user's word and then talk over (its voice counts as
    /// the user there).
    pub(crate) fn saver_user_active(&mut self, now: u64) {
        if self.saver.is_some_and(|s| !s.preview) {
            self.end_saver(now);
        }
    }
}
