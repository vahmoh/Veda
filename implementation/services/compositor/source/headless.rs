// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Headless processes: the applications the agent works in for the user in
//! the background (see `proto::display`), whose windows the screen does
//! not show.
//!
//! * **Tokens.** The agent alone asks for one ([`Wm::issue_headless_token`]):
//!   the compositor makes an event and keeps its kernel object's id, with
//!   the time it lapses ([`TOKEN_LAPSE_NS`]); at most [`TOKENS_MAX`] wait at
//!   once. The launcher hands the event to the application it starts for
//!   the agent, which presents it before it makes a window
//!   ([`Wm::run_headless`]): its process runs headless from then on. A
//!   token is good once, and only a process that holds the event can
//!   present it: a kernel object's id is the kernel's to give.
//! * **Headless windows.** Every normal or borderless window a headless
//!   process makes is headless ([`crate::window::Window::headless`]):
//!   placed, configured and presenting its frames as any window, but not
//!   drawn, and reached by neither the focus, the pointer nor the
//!   keyboard (so neither popups nor the clipboard are its); it keeps
//!   nothing awake and is on neither the taskbar nor the switcher. Its
//!   frames are acknowledged as a mirror of it is drawn ([`crate::mirrors`]),
//!   when it is asked to close (so that it draws its answer), and otherwise
//!   once a second at most ([`HEARTBEAT_NS`]): what its application does as
//!   it draws a frame still happens, as coming to the front when another
//!   instance hands it a file, for a frame a second at most while nobody
//!   watches.
//! * **Coming out of the background.** Activating a headless window
//!   ([`Wm::activate`]: the user in the agent's window, the agent through
//!   the shell, or the application itself as another instance hands it a
//!   file) brings it and the other windows of its process on the screen;
//!   the shell may hand them to the taskbar instead, minimised and without
//!   the focus ([`Wm::minimize`]): what the agent could not close (unsaved
//!   work) waits for the user there. Either way the process runs headless
//!   no more: the application is the user's.
//!
//! A process runs headless until then, or until its last connection goes.

use alloc::vec::Vec;

use proto::display::{DisplayError, WindowEvent, WindowState};

use crate::clients::Role;
use crate::window::AnimKind;
use crate::wm::{OPEN_NS, Wm};

/// How long a headless token waits to be presented before it lapses: an
/// application starts in a few seconds.
pub const TOKEN_LAPSE_NS: u64 = 60_000_000_000;
/// How many headless tokens wait at once: the agent starts one application
/// at a time.
pub const TOKENS_MAX: usize = 8;
/// How often a headless window that no mirror shows has its frames
/// acknowledged: often enough for what an application does in a frame to
/// happen (coming to the front, say), seldom enough to cost nothing.
pub const HEARTBEAT_NS: u64 = 1_000_000_000;

impl<M> Wm<M> {
    /// `client` asks for a headless token, the event whose kernel object is
    /// `token` (made for it): the agent alone may (`Denied`), with at most
    /// [`TOKENS_MAX`] waiting (`NoMemory`).
    pub fn issue_headless_token(&mut self, client: u64, token: u64, now: u64) -> Result<(), DisplayError> {
        if self.role(client) != Role::Agent {
            return Err(DisplayError::Denied);
        }
        self.headless_tokens.retain(|_, lapses| now < *lapses);
        if token == 0 || self.headless_tokens.len() >= TOKENS_MAX {
            return Err(DisplayError::NoMemory);
        }
        self.headless_tokens.insert(token, now.saturating_add(TOKEN_LAPSE_NS));
        Ok(())
    }

    /// `client`'s process runs headless, presenting the event whose kernel
    /// object is `token`: one the agent was given, not yet used or lapsed
    /// (`Denied` otherwise, as for a system service's process or an unknown
    /// one), before the process makes a window (`Invalid` once it has one).
    /// The token is used up whatever the answer.
    pub fn run_headless(&mut self, client: u64, token: u64, now: u64) -> Result<(), DisplayError> {
        let lapses = self.headless_tokens.remove(&token);
        let caller = self.clients.get(&client).ok_or(DisplayError::Denied)?;
        let (koid, service) = (caller.identity.koid, caller.identity.service);
        if token == 0 || koid == 0 || service || !lapses.is_some_and(|t| now < t) {
            return Err(DisplayError::Denied);
        }
        if self.windows.values().any(|w| self.clients.get(&w.client).is_some_and(|c| c.identity.koid == koid)) {
            return Err(DisplayError::Invalid);
        }
        self.headless.insert(koid);
        Ok(())
    }

    /// Whether process `koid` runs headless.
    pub fn runs_headless(&self, koid: u64) -> bool {
        self.headless.contains(&koid)
    }

    /// Acknowledges headless window `id`'s last frame, and its subsurfaces',
    /// at `now`, the next following `period` later at the earliest (a
    /// mirror's, or the heartbeat's).
    pub(crate) fn release_headless(&mut self, id: u32, now: u64, period: u64) {
        let Some(w) = self.windows.get_mut(&id).filter(|w| w.headless) else { return };
        w.heard = now;
        let shown = w.surface.frame_owed.take();
        self.owed.remove(&id);
        if let Some(shown) = shown {
            self.send(id, WindowEvent::FrameDone { shown, seen_ns: now, period_ns: period });
        }
        let owed: Vec<u32> = self
            .subsurfaces_owed
            .iter()
            .copied()
            .filter(|s| self.subsurfaces.get(s).is_some_and(|s| s.window == id))
            .collect();
        for s in owed {
            self.subsurfaces_owed.remove(&s);
            if let Some(sub) = self.subsurfaces.get_mut(&s)
                && core::mem::take(&mut sub.frame_owed)
            {
                if self.subsurfaces_blocked.contains(&s) {
                    sub.frame_unsent = true;
                } else {
                    self.subsurfaces_due.insert(s);
                }
            }
        }
    }

    /// The headless windows owing a frame, with when each hears of it by
    /// the heartbeat.
    fn beating(&self) -> impl Iterator<Item = (u32, u64)> + '_ {
        self.windows
            .values()
            .filter(move |w| w.headless && self.owes(w.id))
            .map(|w| (w.id, w.heard.saturating_add(HEARTBEAT_NS)))
    }

    /// Whether window `id`, or one of its subsurfaces, owes a frame to be
    /// acknowledged.
    fn owes(&self, id: u32) -> bool {
        self.owed.contains(&id)
            || self.subsurfaces_owed.iter().any(|s| self.subsurfaces.get(s).is_some_and(|s| s.window == id))
    }

    /// When the next headless window hears of its frame by the heartbeat
    /// ([`HEARTBEAT_NS`]), if one owes one.
    pub fn heartbeat_deadline(&self) -> Option<u64> {
        self.beating().map(|(_, at)| at).min()
    }

    /// Acknowledges the frames of the headless windows whose heartbeat is
    /// due at `now`.
    pub fn heartbeat(&mut self, now: u64) {
        let due: Vec<u32> = self.beating().filter(|&(_, at)| at <= now).map(|(id, _)| id).collect();
        for id in due {
            self.release_headless(id, now, HEARTBEAT_NS);
        }
    }

    /// The process of window `id`'s client (0 if unknown).
    pub(crate) fn window_process(&self, id: u32) -> u64 {
        self.windows.get(&id).and_then(|w| self.clients.get(&w.client)).map_or(0, |c| c.identity.koid)
    }

    /// Brings the process of headless window `id` out of the background
    /// (see the module's documentation): its headless windows come on the
    /// screen, opening, or on the taskbar alone (`minimized`), and it runs
    /// headless no more. `id` comes last, at the top, for the caller to
    /// focus; none is focused here.
    pub(crate) fn come_out(&mut self, id: u32, minimized: bool) {
        let koid = self.window_process(id);
        self.headless.remove(&koid);
        let mut ids: Vec<u32> = self
            .order
            .iter()
            .copied()
            .filter(|&w| w != id && self.windows.get(&w).is_some_and(|w| w.headless))
            .filter(|&w| self.window_process(w) == koid)
            .collect();
        ids.push(id);
        for w in ids {
            let Some(win) = self.windows.get_mut(&w) else { continue };
            if !win.headless {
                continue;
            }
            win.headless = false;
            if minimized && win.state != WindowState::Minimized {
                win.unminimized = win.state;
                win.state = WindowState::Minimized;
                self.configure(w);
            } else if win.state != WindowState::Minimized {
                self.animate(w, AnimKind::Open, OPEN_NS);
                self.raise(w);
            }
            self.damage_window(w);
        }
        self.restack();
        self.notify_shell();
    }
}
