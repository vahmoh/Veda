// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The card that asks the user to allow what the agent wants to do: what
//! it is, how much it can affect them ("Sensitive", "Destructive"),
//! exactly what would run where the application says it (a command line,
//! as it is, in fixed-width type), who would do it (an application, a
//! part of the system), what it acts on and whether it reaches beyond
//! this computer, "Always allow" where that is offered, and Deny and
//! Allow. The
//! agent's window shows it under its ring, and Agentic Mode at the end of
//! the conversation; while neither shows, a notification does, beside a
//! small ring.
//!
//! "Always allow" belongs to the request it was ticked on ([`Choice`]): a
//! request that expires or is answered elsewhere takes its tick with it,
//! and the next request, for whatever action, starts unticked.
//!
//! As with the firewall's questions, a click counts only once the request
//! has been where it is for a moment, with no other program's window over
//! it ([`Ui::guard`]): the next request's card appears where the one just
//! answered was, the cards in the corner move as one goes, and the second
//! click of a double click, or one already on its way, must not answer
//! it, nor one that another program had the user make.

use gfx::{Align, Color, Rect};
use proto::agent::{ApprovalRequest, Risk};
use shell::agentic::consent;
use ui::fonts::SharedText;
use ui::{ButtonKind, Font, Icon, Ui};

use crate::{Action, Model, agent};

/// "Always allow" as ticked on one request.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Choice {
    /// The request it is for.
    id: u64,
    always: bool,
}

impl Choice {
    /// The choice on request `id`: unticked for a request other than the
    /// one it was made on.
    fn of(&mut self, id: u64) -> &mut Choice {
        if self.id != id {
            *self = Choice { id, always: false };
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

/// The size of what would run, and the height of a line of it.
const SHOWN_SIZE: f32 = 12.5;
const SHOWN_LINE: i32 = 18;
/// The most lines of it shown: a command line of the Terminal's fits.
const SHOWN_LINES: usize = 3;

/// How far in a card `width` wide what is asked starts, and how wide it
/// is.
fn inner(look: Look, width: i32) -> (i32, i32) {
    match look {
        Look::Window => (14, width - 28),
        Look::Notification => (68, width - 82),
    }
}

/// The lines what would run takes in a card `width` wide.
fn shown_lines(req: &ApprovalRequest, look: Look, width: i32) -> usize {
    if req.shown.is_empty() {
        return 0;
    }
    let (text, fonts) = SharedText::process();
    let w = (inner(look, width).1 - 20).max(40) as f32;
    text.wrap(fonts[Font::Mono as usize], SHOWN_SIZE, &req.shown, w).len().clamp(1, SHOWN_LINES)
}

/// How much higher than the others the card for `req` is, `width` wide:
/// the room for what would run.
pub fn extra(req: &ApprovalRequest, look: Look, width: i32) -> i32 {
    match shown_lines(req, look, width) {
        0 => 0,
        lines => lines as i32 * SHOWN_LINE + 10 + 8,
    }
}

/// Draws what would run, as it is, in `r`: a line broken where the card
/// ends, the last one cut if there are too many.
fn shown(ui: &mut Ui, r: Rect, text: &str) {
    let th = ui.theme().clone();
    ui.canvas.fill_rounded_rect(r, 6.0, th.text.fade(0.07));
    ui.canvas.stroke_rounded_rect(r, 6.0, 1.0, th.text.fade(0.14));
    let font = ui.ctx.font(Font::Mono);
    let w = (r.w - 20) as f32;
    let lines = ui.ctx.text.wrap(font, SHOWN_SIZE, text, w);
    let mut y = r.y + 5;
    for (i, range) in lines.iter().take(SHOWN_LINES).enumerate() {
        // The last line there is room for holds the rest.
        let last = i + 1 == SHOWN_LINES && lines.len() > SHOWN_LINES;
        let part = if last { text[range.start..].trim() } else { text[range.clone()].trim_end() };
        let part = ui.ctx.text.ellipsize(font, SHOWN_SIZE, part, w);
        ui.label(Rect::new(r.x + 10, y, r.w - 20, SHOWN_LINE), &part, Font::Mono, SHOWN_SIZE, th.text, Align::Left);
        y += SHOWN_LINE;
    }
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

/// Draws a tick that goes with the answer to a question of consent. A click
/// on it counts only where one on the answer would (`armed`:
/// [`Ui::guard`]): it is part of what the user allows.
pub fn tick(ui: &mut Ui, r: Rect, label: &str, armed: bool, value: &mut bool) {
    let mut ticked = *value;
    if ui.checkbox(r, label, &mut ticked) && armed {
        *value = ticked;
    }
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
            ui.icon(Rect::new(r.x + 14, r.y + 11, 14, 14), Icon::Lock, 13.0, th.text_faint);
            let line = Rect::new(r.x + 33, r.y + 10, r.w - 47, 16);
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
    // Exactly what would run, as it is.
    let room = extra(req, look, r.w);
    if room > 0 {
        shown(ui, Rect::new(x, top + 24 + dy, w, room - 8), &req.shown);
    }
    ui.paragraph(
        Rect::new(x, top + 22 + dy + room, w, 40 - dy),
        &consent::line(&req.app, &req.detail, req.beyond),
        12.5,
        th.text_dim,
    );
    let by = r.bottom() - 44;
    let armed = ui.guard(ui.id(&format!("approval-{}", req.id)), r);
    let chosen = choice.of(req.id);
    if req.allow_always {
        tick(ui, Rect::new(r.x + 12, by + 4, 130, 26), "Always allow", armed, &mut chosen.always);
    }
    let more = m.agent.approvals.len().saturating_sub(1);
    if look == Look::Window && more > 0 && !req.allow_always {
        let label = Rect::new(r.x + 14, by + 4, 120, 26);
        ui.label(label, &format!("+{more} more"), Font::Regular, 12.0, th.text_faint, Align::Left);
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
