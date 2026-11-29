// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The workspace: the shell's surface under the applications' windows (see
//! `proto::display`), which its Agentic Mode shows in the desktop's place.
//!
//! * **Under every window.** It fills the screen, over the desktop, which
//!   it hides (it is opaque), and under whatever an application shows
//!   ([`Wm::layer`]). Only the shell makes one.
//! * **It takes the keyboard**, unlike the desktop: when it is pressed
//!   (`crate::pointer`), as it comes, and whenever the window that had the
//!   focus goes and no other can take it ([`Wm::focus_top`]). What the user
//!   types with no window in front is the workspace's, so the shell can
//!   let them write to the agent from anywhere.
//! * **Its stage is where windows go.** The shell names a part of the
//!   screen ([`Wm::set_stage`]); while the workspace can be seen, that is
//!   the work area: where windows open, what they fill maximised, whose
//!   halves they snap to. The windows the window system placed, maximised
//!   or snapped move as the stage is set, and back as the workspace goes
//!   ([`Wm::update_work_area`]). The lock changes nothing of it: what is
//!   behind the lock is as it was once it is unlocked.
//! * **It hears the shell's keys**, as the taskbar does without it
//!   ([`Wm::send_to_shell`]).

use gfx::Rect;
use proto::display::{self as dp, DisplayError, WindowKind};

use crate::clients::Role;
use crate::limits;
use crate::window::TITLE_HEIGHT;
use crate::wm::Wm;

/// The least a stage is wide and high: room for a small window and its
/// title bar.
pub const STAGE_MIN_WIDTH: i32 = 320;
pub const STAGE_MIN_HEIGHT: i32 = 200 + TITLE_HEIGHT;

impl<M> Wm<M> {
    /// The shell's workspace that can be seen: the topmost, should it have
    /// made several.
    pub fn workspace(&self) -> Option<u32> {
        self.order
            .iter()
            .rev()
            .copied()
            .find(|id| self.windows.get(id).is_some_and(|w| w.kind == WindowKind::Workspace && w.interactive()))
    }

    /// `client`, the shell, names `stage` (of the screen) as the stage of
    /// its workspace `id` (see `display::set_stage`).
    pub fn set_stage(&mut self, client: u64, id: u32, stage: dp::Rect) -> Result<(), DisplayError> {
        if self.role(client) != Role::Shell {
            return Err(DisplayError::Denied);
        }
        if self.own(client, id)?.kind != WindowKind::Workspace {
            return Err(DisplayError::Invalid);
        }
        let stage = limits::rect(stage)?;
        if stage.w < STAGE_MIN_WIDTH || stage.h < STAGE_MIN_HEIGHT || !self.screen().contains_rect(&stage) {
            return Err(DisplayError::Invalid);
        }
        self.stage = Some((id, stage));
        self.update_work_area();
        Ok(())
    }

    /// The stage in force: the one set last, while its workspace is there
    /// to be seen.
    pub(crate) fn shown_stage(&self) -> Option<Rect> {
        let (id, stage) = self.stage?;
        self.windows.get(&id).filter(|w| w.kind == WindowKind::Workspace && w.visible()).map(|_| stage)
    }

    /// A workspace was made: the keyboard is its own unless a window has
    /// it.
    pub(crate) fn workspace_came(&mut self) {
        let held = self.focus_root().and_then(|f| self.windows.get(&f)).is_some_and(|w| w.interactive());
        if !held {
            self.focus_top();
        }
    }
}
