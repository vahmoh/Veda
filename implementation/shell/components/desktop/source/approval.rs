// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The card that asks the user to allow what the agent wants to do: what
//! it is, how much it can affect them ("Sensitive", "Destructive"), who
//! would do it (an application, a part of the system) and what it acts
//! on, "Always allow" where that is offered, and Deny and Allow. The
//! agent's window shows it under its ring, and Agentic Mode at the end of
//! the conversation; while neither shows, a notification does, beside a
//! small ring.
//!
//! "Always allow" belongs to the request it was ticked on ([`Choice`]): a
//! request that expires or is answered elsewhere takes its tick with it,
//! and the next request, for whatever action, starts unticked.
//!
//! As the firewall's questions do, the buttons take clicks only a moment
//! after a request is first shown: the next request's card appears where
//! the one just answered was, and the second click of a double click, or
//! one already on its way, must not answer it.

use gfx::{Align, Color, Rect};
use proto::agent::{ApprovalRequest, Risk};
use shell::agentic::consent;
use ui::{ButtonKind, Font, Ui};

use crate::firewall::ARM_NS;
use crate::{Action, Model, agent};

/// "Always allow" as ticked on one request, and when its buttons start to
/// take clicks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Choice {
    /// The request it is for.
    id: u64,
    always: bool,
    /// [`ARM_NS`] after the request was first shown; 0 before it was.
    armed_at: u64,
}

impl Choice {
    /// The choice on request `id`, shown at `now`: unticked, its buttons
    /// not armed yet, for a request other than the one it was made on.
    fn of(&mut self, id: u64, now: u64) -> &mut Choice {
        if self.id != id || self.armed_at == 0 {
            *self = Choice { id, always: false, armed_at: now.saturating_add(ARM_NS).max(1) };
        }
        self
    }
}

/// How the card is laid out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// In the agent's window: a line saying who asks, and how many more
    /// requests wait.
    Window,
    /// In a notification: the agent's ring at the left.
    Notification,
}

/// What an approval (or another question) asks, in bold over up to two
/// lines (the end of a longer one is cut); returns the height used. `r` is
/// the first line.
pub fn title(ui: &mut Ui, r: Rect, text: &str) -> i32 {
    let th = ui.theme().clone();
    let font = ui.ctx.font(Font::Bold);
    let lines = ui.ctx.text.wrap(font, 14.0, text, r.w as f32);
    if lines.len() <= 1 {
        ui.label(r, text, Font::Bold, 14.0, th.text, Align::Left);
        return r.h;
    }
    let first = text[lines[0].clone()].trim_end();
    let rest = text[lines[1].start..].trim();
    let second = ui.ctx.text.ellipsize(font, 14.0, rest, r.w as f32);
    ui.label(r, first, Font::Bold, 14.0, th.text, Align::Left);
    ui.label(r.translate(0, 18), &second, Font::Bold, 14.0, th.text, Align::Left);
    r.h + 18
}

/// Draws the mark of `risk` with its right edge at `right`, in the line
/// that starts at `y`; returns the width it takes.
fn risk_mark(ui: &mut Ui, risk: Risk, right: i32, y: i32) -> i32 {
    let Some((label, why)) = consent::risk_words(risk) else { return 0 };
    let th = ui.theme().clone();
    let color = if risk == Risk::Destructive { th.danger } else { th.warning };
    let w = ui.measure(label, Font::Bold, 11.0).ceil() as i32 + 16;
    let mark = Rect::new(right - w, y, w, 18);
    ui.canvas.fill_rounded_rect(mark, 9.0, color.fade(0.16));
    ui.canvas.stroke_rounded_rect(mark, 9.0, 1.0, color.fade(0.5));
    ui.label(mark, label, Font::Bold, 11.0, color, Align::Center);
    let id = ui.id("risk");
    if ui.interact(id, mark).hovered {
        ui.tooltip(id, mark, why);
    }
    w
}

/// Draws the card for `req` in `r` and handles its buttons: the user's
/// answer goes to `m` as [`Action::AgentDecide`]. Returns whether the user
/// answered.
pub fn card(ui: &mut Ui, m: &mut Model, req: &ApprovalRequest, r: Rect, choice: &mut Choice, look: Look) -> bool {
    let th = ui.theme().clone();
    // How much it can affect the user, at the card's top right.
    let marked = risk_mark(ui, req.risk, r.right() - 14, r.y + if look == Look::Window { 9 } else { 14 });
    let (x, top) = match look {
        Look::Window => {
            ui.canvas.fill_rounded_rect(r, 10.0, Color::rgba(255, 255, 255, 18));
            ui.canvas.stroke_rounded_rect(r, 10.0, 1.0, Color::rgba(255, 255, 255, 30));
            let ask = format!("{} needs your OK", m.agent.name());
            let line = Rect::new(r.x + 14, r.y + 10, r.w - 28, 16);
            ui.label(line, &ask, Font::Regular, 12.0, th.text_faint, Align::Left);
            (r.x + 14, r.y + 28)
        }
        Look::Notification => {
            let now = ui.now();
            agent::draw_presence(&mut ui.canvas, r.x as f32 + 38.0, r.y as f32 + 38.0, 13.0, &m.agent, now);
            (r.x + 68, r.y + 14)
        }
    };
    let w = r.right() - 14 - x;
    // In a notification the mark is beside what is asked.
    let beside = if look == Look::Notification && marked > 0 { marked + 8 } else { 0 };
    let used = title(ui, Rect::new(x, top, w - beside, 20), &req.action);
    let dy = used - 20;
    ui.paragraph(
        Rect::new(x, top + 22 + dy, w, 40 - dy),
        &consent::who_and_what(&req.app, &req.detail),
        12.5,
        th.text_dim,
    );
    let by = r.bottom() - 44;
    let now = ui.now();
    let chosen = choice.of(req.id, now);
    if req.allow_always {
        ui.checkbox(Rect::new(r.x + 12, by + 4, 130, 26), "Always allow", &mut chosen.always);
    }
    let more = m.agent.approvals.len().saturating_sub(1);
    if look == Look::Window && more > 0 && !req.allow_always {
        let label = Rect::new(r.x + 14, by + 4, 120, 26);
        ui.label(label, &format!("+{more} more"), Font::Regular, 12.0, th.text_faint, Align::Left);
    }
    let armed = now >= chosen.armed_at;
    if !armed {
        ui.repaint_at(chosen.armed_at);
    }
    let allow_kind = if armed { ButtonKind::Primary } else { ButtonKind::Secondary };
    let deny = ui.button(Rect::new(r.right() - 186, by, 84, 32), "Deny");
    let allow = ui.button_full(Rect::new(r.right() - 96, by, 84, 32), None, "Allow", allow_kind);
    if !armed || !(deny || allow) {
        return false;
    }
    // Only an allowed request is allowed for good, and only if offered.
    let always = allow && req.allow_always && chosen.always;
    m.push(Action::AgentDecide { id: req.id, allow, always });
    *choice = Choice::default();
    true
}
