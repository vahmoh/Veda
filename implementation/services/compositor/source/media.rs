// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The media keys (Play/Pause, Play, Pause, Stop, Next and Previous): they
//! are for the media an application plays, whichever window has the focus,
//! as Linux's desktops (MPRIS) and Windows (its media sessions) give them
//! to the player rather than to the window in front.
//!
//! * **Players.** A window plays media while its client says so
//!   (`display::set_media`: playing or paused, from the moment it has
//!   something to play), until it says it plays nothing, or goes.
//! * **Whose the keys are**: the player that began playing last, of those
//!   playing; else the focused window, if it is a player (in front, it is
//!   the one the user means, as on Windows); else the player that played
//!   last, as it stopped, before those that never played.
//! * **What the player hears** is the press (`WindowEvent::MediaKey`), whose
//!   release goes nowhere; the keys do not repeat. It hears them while it is
//!   minimised or headless, and while the screen is locked too, as on the
//!   other systems: what plays is the user's to pause, and nothing of what
//!   the lock hides shows for it.
//! * **With no player**, they are keys like any other, for the focused
//!   window (the browser gives them to its pages); but nobody's on the lock
//!   screen, for which they mean nothing.

use proto::display::{DisplayError, MediaState, WindowEvent, WindowKind};
use proto::input::MediaKey;

use crate::wm::Wm;

/// A window that plays media.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Player {
    pub state: MediaState,
    /// When it began playing or stopped, or (if it never played) began to
    /// be a player.
    pub since: u64,
    /// Whether it has played.
    pub played: bool,
}

impl<M> Wm<M> {
    /// `client` says what its window `id` plays at `now` (`None`: nothing):
    /// its normal and borderless windows may.
    pub fn set_media(&mut self, client: u64, id: u32, state: Option<MediaState>, now: u64) -> Result<(), DisplayError> {
        let w = self.own(client, id)?;
        if !matches!(w.kind, WindowKind::Normal | WindowKind::Borderless) {
            return Err(DisplayError::Invalid);
        }
        let Some(state) = state else {
            self.players.remove(&id);
            return Ok(());
        };
        let p = self.players.entry(id).or_insert(Player { state, since: now, played: false });
        if p.state != state {
            p.state = state;
            p.since = now;
        }
        p.played |= state == MediaState::Playing;
        Ok(())
    }

    /// The window the media keys are for now, if any (see the module's
    /// comment).
    pub fn media_window(&self) -> Option<u32> {
        let players = || self.players.iter().filter(|(id, _)| self.windows.get(id).is_some_and(|w| !w.closing));
        let playing = players().filter(|(_, p)| p.state == MediaState::Playing).max_by_key(|(_, p)| p.since);
        if let Some((&id, _)) = playing {
            return Some(id);
        }
        if let Some(root) = self.focus_root()
            && players().any(|(&id, _)| id == root)
        {
            return Some(root);
        }
        players().max_by_key(|(_, p)| (p.played, p.since)).map(|(&id, _)| id)
    }

    /// Key `code` went down or up: whether it was a media key the player
    /// took (or, with none, the lock screen's, which takes none), which no
    /// window hears as a key.
    pub(crate) fn media_key(&mut self, code: u16, pressed: bool) -> bool {
        if MediaKey::of(code).is_none() {
            return false;
        }
        // The release of a press that went to a player, or nowhere.
        if !pressed {
            return self.media_held.remove(&code);
        }
        let player = self.media_window();
        if player.is_none() && !self.locked {
            return false;
        }
        self.media_held.insert(code);
        if let Some(id) = player {
            self.send(id, WindowEvent::MediaKey { code });
        }
        true
    }
}
