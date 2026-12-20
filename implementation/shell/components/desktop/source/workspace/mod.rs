// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Agentic Mode's workspace: the surface the shell shows in the desktop's
//! place while the user works by talking to the agent (`proto::shell`).
//!
//! It is one window, the whole screen, under the applications' windows
//! (`WindowKind::Workspace`), and what it shows moves between three
//! compositions as the conversation and the work come and go
//! (`shell::agentic::layout`):
//!
//! * **The presence** ([`conversation`]): the agent's ring, which is OS1's
//!   as in its window on the desktop, a greeting or its name, and what it
//!   is doing.
//! * **The thread** ([`conversation`]): what was said, in words, and each
//!   thing the agent did about it as it does it; what it needs the user's
//!   consent for asks there.
//! * **The field** ([`composer`]): whatever is typed anywhere on the
//!   workspace is written to the agent; beside it, the microphone, the
//!   agent's voice, and stopping it. Escape stops it too.
//! * **The stage** ([`stage`]): live pictures of the applications the
//!   agent works in, which the window system draws, each a click away from
//!   being in front; and the shelf of everything open. An application in
//!   front is a window like any other, over the stage.
//! * **The status** ([`status`]): the time, the network and the sound, the
//!   power menu ([`power`]), and the way back to the desktop.
//!
//! Everything it does it asks of the shell as [`crate::Action`]s, as the
//! desktop's surfaces do.

mod backdrop;
mod composer;
mod conversation;
pub mod power;
mod stage;
mod status;

use gfx::{Color, Rect};
use proto::agent::AgentState;
use proto::input::keys;
use shell::agentic::layout::Layout;
use ui::Ui;
use ui::window::Display;

use crate::{Action, Model};

/// How fast the workspace moves between its compositions: all the way in
/// a little under half a second.
const PACE: f32 = 2.4;
/// How long the desktop takes to turn into the workspace as Agentic Mode
/// comes: the wallpaper steps back (blurred and dimmed) over the first
/// part of it, and the workspace comes forward over the rest.
const ARRIVAL_NS: u64 = 2_800_000_000;
const STEPPED_BACK: f32 = 0.45;
/// How often it is drawn while the agent's ring moves. At rest it is drawn
/// when something asks for it: the caret as it blinks, the clock as the
/// minute changes, a spinner as it turns.
const LIVELY_NS: u64 = 33_000_000;

/// White, `alpha` (0 to 1) of it.
fn white(alpha: f32) -> Color {
    Color::rgba(255, 255, 255, (alpha.clamp(0.0, 1.0) * 255.0) as u8)
}

/// Where the taskbar's flyouts appear in Agentic Mode: under the status,
/// at the top right, rather than over the taskbar.
pub fn flyout_placement(screen: Rect, flyout: Rect) -> Rect {
    let status = Layout::new(screen, 0.0, 0.0).status;
    Rect::new(screen.w - flyout.w - 12, status.bottom() + 10, flyout.w, flyout.h.min(screen.h - status.bottom() - 22))
}

/// The workspace's window.
pub struct Workspace {
    backdrop: backdrop::Backdrop,
    conversation: conversation::Conversation,
    composer: composer::Composer,
    stage: stage::Stage,
    status: status::Status,
    /// When the workspace was first drawn: the mode came then.
    came_at: Option<u64>,
}

/// Smooth from 0 to 1.
fn ease(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

impl Workspace {
    pub fn new() -> Workspace {
        Workspace {
            backdrop: backdrop::Backdrop::default(),
            conversation: conversation::Conversation::default(),
            composer: composer::Composer::default(),
            stage: stage::Stage::default(),
            status: status::Status::default(),
            came_at: None,
        }
    }

    /// Keeps a live picture of each application the stage shows, in the
    /// workspace's window `window` (see [`stage::Stage::sync`]).
    pub fn sync(&mut self, display: &Display, window: u32, m: &Model, now: u64) {
        self.stage.sync(display, window, &stage::scene(m, now).pictured);
    }

    pub fn update(&mut self, ui: &mut Ui, m: &mut Model) {
        let now = ui.now();
        let screen = ui.rect();
        let scene = stage::scene(m, now);
        if let Some(at) = m.background_settles(now) {
            ui.repaint_at(at);
        }
        // Working while there is something for the stage; talking once
        // anything was said.
        let working = scene.front || !scene.pictured.is_empty();
        let talking = working || !m.agent.thread.is_empty();
        let talk = ui.animate(ui.id("talking"), if talking { 1.0 } else { 0.0 }, PACE);
        let work = ui.animate(ui.id("working"), if working { 1.0 } else { 0.0 }, PACE);
        let l = Layout::new(screen, talk, work);
        // The pictures show once the stage has come to rest.
        let tiles = if work >= 1.0 { self.stage.tiles(&l, &scene.pictured) } else { Vec::new() };
        let holes = self.stage.holes(&scene.pictured, &tiles);
        // As the mode comes, the desktop turns into the workspace: how far
        // the wallpaper has stepped back, and how far the workspace has
        // come forward.
        let came = *self.came_at.get_or_insert(now);
        let arrival = now.saturating_sub(came) as f32 / ARRIVAL_NS as f32;
        let back = ease(arrival / STEPPED_BACK);
        let forward = ease((arrival - STEPPED_BACK) / (1.0 - STEPPED_BACK));
        self.backdrop.draw(ui, m, &holes, back);
        self.stage.draw(ui, m, &l, &scene, &tiles, self.backdrop.picture());
        self.status.draw(ui, m, &l);
        self.conversation.draw(ui, m, &l, talk * (1.0 - work));
        self.composer.draw(ui, m, &l);
        // What has not come forward yet is under the backdrop still (and
        // takes what is typed meanwhile).
        if forward < 1.0 {
            self.backdrop.cover(ui, m, &holes, back, 1.0 - forward);
        }
        // Escape stops the agent, whatever the pointer is over.
        if ui.input.key(keys::ESC) && busy(m) {
            m.push(Action::AgentInterrupt);
        }
        let lively = m.agent.active() || m.agent.settling(now) || arrival < 1.0;
        if lively || talk.fract() != 0.0 || work.fract() != 0.0 {
            ui.repaint_at(now + LIVELY_NS);
        }
    }
}

/// Whether the agent is saying or doing something that can be stopped.
fn busy(m: &Model) -> bool {
    matches!(m.agent.state(), Some(AgentState::Thinking | AgentState::Speaking)) || m.agent.thread.working()
}
