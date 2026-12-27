// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Applications in the background: where an action runs, and when the agent
//! is done with the applications it started there.
//!
//! An application that is not open when the agent needs one starts in the
//! background: its windows are headless (`proto::display`), the screen
//! does not show them, and the user watches it in the agent's window. An
//! action that is for the user to see ([`Presentation::Foreground`]), or
//! a call that asks to show the application, brings it to the front
//! ([`presentation`]); so does the user, from the agent's window or by
//! opening the application. It is the user's then, an ordinary one.
//!
//! The agent tidies up after itself ([`Background`]): an application it
//! started in the background that it has not used for [`KEEP_NS`] (or the
//! time the kernel command line sets, `agent.keep-background=SECONDS`, for
//! tests), with no conversation going on, is asked to close, as its close
//! button would. One
//! that does not close within [`CLOSE_NS`] holds something it will not
//! lose without the user (work not saved, a command still running): it
//! goes to the taskbar, where the user finds it. Nothing the agent did in
//! the background is lost, and nothing lingers there unseen.

use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

use proto::agent::{ActionSpec, Presentation};

/// How long the agent keeps an application in the background after it last
/// used it, once no conversation goes on: long enough for the next question
/// ("now run it again") to find it as it was.
pub const KEEP_NS: u64 = 180_000_000_000;
/// How long an application asked to close has before it goes to the
/// taskbar instead.
pub const CLOSE_NS: u64 = 5_000_000_000;

/// Where action `spec` of an application runs, `show` saying whether the
/// call asked to show the application (the user wants to see it): in front
/// if either says so, otherwise wherever the application is, the
/// background if it is not open. An action not known yet (the application
/// has not described itself) starts it in the background, which brings it
/// to the front once its action turns out to be for the user to see.
pub fn presentation(spec: Option<&ActionSpec>, show: bool) -> Presentation {
    match spec {
        _ if show => Presentation::Foreground,
        Some(a) => a.presentation,
        None => Presentation::Background,
    }
}

/// Whether a conversation goes on, and when the last ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Conversation {
    pub active: bool,
    /// When the last conversation ended (0: none has).
    pub ended: u64,
}

/// An application the agent started in the background.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instance {
    /// Its id.
    pub app: String,
    /// When the agent last used it.
    pub used: u64,
    /// When it was asked to close, if it was.
    pub asked: Option<u64>,
}

/// What to do now with an application in the background, by its process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Ask it to close: the agent is done with it.
    Close(u64),
    /// Hand it to the user, on the taskbar: it would not close.
    HandOver(u64),
}

/// The applications the agent started in the background, by process (see
/// the module's documentation).
#[derive(Debug, Clone)]
pub struct Background {
    instances: BTreeMap<u64, Instance>,
    /// How long one is kept once the agent is done with it.
    keep_ns: u64,
}

impl Default for Background {
    fn default() -> Background {
        Background::keeping(KEEP_NS)
    }
}

impl Background {
    /// None yet, each kept `keep_ns` once the agent is done with it.
    pub fn keeping(keep_ns: u64) -> Background {
        Background { instances: BTreeMap::new(), keep_ns }
    }

    /// Application `app` started in the background as process `koid` at
    /// `now` (or was found there, the agent having started again).
    pub fn started(&mut self, koid: u64, app: &str, now: u64) {
        self.instances.entry(koid).or_insert_with(|| Instance { app: app.into(), used: now, asked: None });
    }

    /// The agent used process `koid` at `now`, if it is in the background.
    pub fn used(&mut self, koid: u64, now: u64) {
        if let Some(i) = self.instances.get_mut(&koid) {
            i.used = i.used.max(now);
        }
    }

    /// Process `koid` is no longer in the background: it came to the front
    /// (it is the user's), or it is gone.
    pub fn forget(&mut self, koid: u64) {
        self.instances.remove(&koid);
    }

    /// Whether process `koid` is one of the agent's in the background.
    pub fn holds(&self, koid: u64) -> bool {
        self.instances.contains_key(&koid)
    }

    /// The processes in the background, with their applications.
    pub fn instances(&self) -> impl Iterator<Item = (u64, &Instance)> {
        self.instances.iter().map(|(&k, i)| (k, i))
    }

    /// When instance `i` is next due a step: asked to close once the agent
    /// has been done with it for the time it keeps one (not while a
    /// conversation goes on: it may be wanted again), handed over once it
    /// has had [`CLOSE_NS`] to close.
    fn due(&self, i: &Instance, c: Conversation) -> Option<u64> {
        match i.asked {
            Some(at) => Some(at.saturating_add(CLOSE_NS)),
            None if c.active => None,
            None => Some(i.used.max(c.ended).saturating_add(self.keep_ns)),
        }
    }

    /// When the next step is due, if any is to come.
    pub fn deadline(&self, c: Conversation) -> Option<u64> {
        self.instances.values().filter_map(|i| self.due(i, c)).min()
    }

    /// The steps due at `now`, noting them: an instance asked to close is
    /// asked once, and one handed over is forgotten.
    pub fn steps(&mut self, now: u64, c: Conversation) -> Vec<Step> {
        let mut steps = Vec::new();
        let keep = Background::keeping(self.keep_ns);
        self.instances.retain(|&koid, i| {
            if !keep.due(i, c).is_some_and(|at| now >= at) {
                return true;
            }
            if i.asked.is_some() {
                steps.push(Step::HandOver(koid));
                return false;
            }
            i.asked = Some(now);
            steps.push(Step::Close(koid));
            true
        });
        steps
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/agent/background/tests.rs"]
mod tests;
