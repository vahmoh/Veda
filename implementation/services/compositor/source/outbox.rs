// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The events on their way to a window's client.
//!
//! A window's events go out on its event channel, which holds a few hundred
//! messages. A client that falls behind (busy, or hung) fills it; what does
//! not fit waits here, and goes out as the client reads, in order. Nothing
//! that carries state is lost meanwhile, and what waits stays small:
//!
//! * the latest size and state (`Configure`), focus and frame
//!   acknowledgement replace any of their kind still waiting, and a
//!   notification already waiting (`CloseRequested`, `WindowsChanged`, ...)
//!   is not queued twice;
//! * pointer motion and scrolling are merged into the motion or scroll
//!   waiting last;
//! * once [`LIMIT`] events wait, a key or button pressed is dropped, and its
//!   release with it, while a release whose press went out always follows
//!   it: a client never sees a key or a button held for ever, nor a release
//!   without its press. Repeats are dropped as soon as anything waits;
//! * whether a window is covered where it asks for consent (`Covered`) is
//!   known before each press that follows it: the latest replaces the one
//!   before it, unless a press waits between them;
//! * a volume key the shell hears is a step of the volume each time, kept
//!   as a press is (and dropped as one is), its repeats as a key's are; so
//!   is a media key a player hears.

use alloc::collections::{BTreeSet, VecDeque};

use proto::display::WindowEvent;

/// How many events wait before presses are dropped.
pub const LIMIT: usize = 128;

/// What became of an event written to the client's channel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Write {
    /// It is on the channel.
    Sent,
    /// The channel is full: it waits.
    Full,
    /// The client closed the channel: nothing more goes out.
    Gone,
}

/// A window's events that did not fit on its channel yet.
#[derive(Debug, Default)]
pub struct Outbox {
    queue: VecDeque<WindowEvent>,
    /// Keys and buttons whose presses were kept: their releases are too.
    keys: BTreeSet<u16>,
    buttons: BTreeSet<u8>,
    /// Keys and buttons whose presses were dropped: so are their releases.
    dropped_keys: BTreeSet<u16>,
    dropped_buttons: BTreeSet<u8>,
    /// The client closed its channel.
    gone: bool,
}

impl Outbox {
    /// Whether nothing waits.
    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    /// How many events wait.
    pub fn len(&self) -> usize {
        self.queue.len()
    }

    /// The events waiting, oldest first.
    pub fn events(&self) -> impl Iterator<Item = &WindowEvent> {
        self.queue.iter()
    }

    /// Queues `ev` behind what waits, as the module's comment says.
    pub fn push(&mut self, ev: WindowEvent) {
        if self.gone {
            return;
        }
        let full = self.queue.len() >= LIMIT;
        match ev {
            WindowEvent::Key { code, pressed: true, repeat, .. } => {
                if repeat {
                    if self.queue.is_empty() {
                        self.queue.push_back(ev);
                    }
                } else if full {
                    self.dropped_keys.insert(code);
                } else {
                    self.dropped_keys.remove(&code);
                    self.keys.insert(code);
                    self.queue.push_back(ev);
                }
            }
            WindowEvent::Key { code, pressed: false, .. } => {
                if !self.dropped_keys.remove(&code) {
                    self.keys.remove(&code);
                    self.queue.push_back(ev);
                }
            }
            // They have no release to follow them.
            WindowEvent::VolumeKey { repeat, .. } => {
                let room = if repeat { self.queue.is_empty() } else { !full };
                if room {
                    self.queue.push_back(ev);
                }
            }
            WindowEvent::MediaKey { .. } => {
                if !full {
                    self.queue.push_back(ev);
                }
            }
            WindowEvent::PointerButton { button, pressed: true, .. } => {
                if full {
                    self.dropped_buttons.insert(button);
                } else {
                    self.dropped_buttons.remove(&button);
                    self.buttons.insert(button);
                    self.queue.push_back(ev);
                }
            }
            WindowEvent::PointerButton { button, pressed: false, .. } => {
                if !self.dropped_buttons.remove(&button) {
                    self.buttons.remove(&button);
                    self.queue.push_back(ev);
                }
            }
            WindowEvent::PointerMove { .. } => match self.queue.back_mut() {
                Some(last @ WindowEvent::PointerMove { .. }) => *last = ev,
                _ if !full => self.queue.push_back(ev),
                _ => {}
            },
            WindowEvent::Scroll { dx, dy } => match self.queue.back_mut() {
                Some(WindowEvent::Scroll { dx: x, dy: y }) => {
                    *x = x.saturating_add(dx);
                    *y = y.saturating_add(dy);
                }
                _ if !full => self.queue.push_back(ev),
                _ => {}
            },
            WindowEvent::PointerLeave {} => {
                if self.queue.back() != Some(&ev) {
                    self.queue.push_back(ev);
                }
            }
            WindowEvent::Covered { .. } => {
                let press = |e: &WindowEvent| matches!(e, WindowEvent::PointerButton { pressed: true, .. });
                let last = self.queue.iter().rposition(|e| matches!(e, WindowEvent::Covered { .. }) || press(e));
                if let Some(i) = last.filter(|&i| !press(&self.queue[i])) {
                    self.queue.remove(i);
                }
                self.queue.push_back(ev);
            }
            WindowEvent::Configure { .. } | WindowEvent::Focus { .. } | WindowEvent::FrameDone { .. } => {
                let kind = core::mem::discriminant(&ev);
                self.queue.retain(|e| core::mem::discriminant(e) != kind);
                self.queue.push_back(ev);
            }
            WindowEvent::CloseRequested {}
            | WindowEvent::WindowsChanged {}
            | WindowEvent::StartMenuKey {}
            | WindowEvent::AgentKey {}
            | WindowEvent::ModeKey {}
            | WindowEvent::Appearing {} => {
                if !self.queue.contains(&ev) {
                    self.queue.push_back(ev);
                }
            }
        }
    }

    /// Writes what waits, oldest first, while `write` takes it. Whether all
    /// of it went out (or the client is gone).
    pub fn flush(&mut self, mut write: impl FnMut(&WindowEvent) -> Write) -> bool {
        while let Some(ev) = self.queue.front() {
            match write(ev) {
                Write::Sent => {
                    self.queue.pop_front();
                }
                Write::Full => return false,
                Write::Gone => {
                    self.gone = true;
                    self.queue.clear();
                }
            }
        }
        true
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/compositor/outbox/tests.rs"]
mod tests;
