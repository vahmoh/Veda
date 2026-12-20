// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The field at the foot of the conversation, where the user writes to the
//! agent, and what stands beside it.
//!
//! * **Whatever is typed is written here.** The workspace has the keyboard
//!   whenever no application's window does (`WindowKind::Workspace`), and
//!   the field has the workspace's: there is nothing to click first. Enter
//!   says it to the agent ([`Action::AgentSay`]), which wakes for it.
//! * **Beside it**: whether the agent answers aloud, whether it hears the
//!   microphone (with how loud it hears, while it listens), and one round
//!   button that says what is written, or stops the agent while it is
//!   saying or doing something and nothing is written.
//! * **Under a quiet workspace's field**, a few things one might ask
//!   (`shell::agentic::greeting`), each said as it reads when chosen; or,
//!   while the agent cannot talk (no key yet), the way to its settings.

use gfx::{Align, Color, Rect};
use proto::agent::{AgentState, SAY_MAX};
use shell::agentic::greeting::SUGGESTIONS;
use shell::agentic::layout::Layout;
use ui::{Cursor, Font, Icon, Ui};

use super::{busy, white};
use crate::{Action, Model};

/// The field's state.
#[derive(Default)]
pub struct Composer {
    /// What is written and not yet said.
    draft: String,
}

/// A round button of the field's: `icon` in a circle that shows on
/// hover, or always if `filled`. Whether it was clicked.
fn round_button(ui: &mut Ui, r: Rect, icon: Icon, tip: &str, filled: Option<Color>, ink: Color) -> bool {
    let id = ui.id(tip) ^ 0xc0de;
    let resp = ui.interact(id, r);
    let hover = ui.animate(id, if resp.hovered { 1.0 } else { 0.0 }, 8.0);
    let (cx, cy) = (r.center().0 as f32, r.center().1 as f32);
    let radius = r.w.min(r.h) as f32 / 2.0;
    match filled {
        Some(color) => ui.canvas.fill_circle(cx, cy, radius, color.shade(0.12 * hover)),
        None if hover > 0.0 => ui.canvas.fill_circle(cx, cy, radius, white(0.1 * hover)),
        None => {}
    }
    icon.draw(&mut ui.canvas, r, radius * 1.05, ink);
    if resp.hovered {
        ui.set_cursor(Cursor::Hand);
        ui.tooltip(id, r, tip);
    }
    resp.clicked
}

impl Composer {
    pub fn draw(&mut self, ui: &mut Ui, m: &mut Model, l: &Layout) {
        let f = l.composer;
        let px = |units: f32| l.px(units);
        let th = ui.theme().clone();
        let status = m.agent.status.clone();
        let usable = status.as_ref().is_some_and(|s| !matches!(s.state, AgentState::Off | AgentState::Error));
        let (muted, voice) = status.as_ref().map_or((false, true), |s| (s.muted, s.voice));
        let name = m.agent.name().to_string();

        // The pill.
        let radius = f.h as f32 / 2.0;
        ui.canvas.fill_rounded_rect(f, radius, Color::rgba(14, 14, 20, 150));
        ui.canvas.fill_rounded_rect(f, radius, white(0.07));
        ui.canvas.stroke_rounded_rect(f, radius, (1.2 * l.unit).max(1.0), white(0.22));

        // Its buttons, from the right: say or stop, the microphone, the voice.
        let side = f.h - px(14.0);
        let slot = |n: i32| Rect::new(f.right() - px(7.0) - n * (side + px(4.0)) + px(4.0), f.y + px(7.0), side, side);
        let (act, mic, speaker) = (slot(1), slot(2), slot(3));
        let text = Rect::new(f.x + px(20.0), f.y, speaker.x - px(8.0) - f.x - px(20.0), f.h);

        // The toolkit's text box, made see-through: the pill is its box.
        let theme = ui.ctx.theme.clone();
        {
            let t = &mut ui.ctx.theme;
            for c in [&mut t.bg, &mut t.control, &mut t.control_hover, &mut t.border, &mut t.accent] {
                *c = Color::TRANSPARENT;
            }
            t.text = white(0.96);
            t.text_faint = white(0.42);
            t.selection = Color::rgba(255, 255, 255, 56);
            t.font_size = 16.0 * l.unit;
            t.radius = 0.0;
        }
        // The workspace's keyboard is the field's.
        ui.focus_text_input("say");
        let placeholder =
            if usable { format!("Ask {name} anything\u{2026}") } else { String::from("Not available yet") };
        let resp = ui.text_input(text, "say", &mut self.draft, &placeholder);
        ui.ctx.theme = theme;
        if self.draft.len() > SAY_MAX {
            let mut end = SAY_MAX;
            while !self.draft.is_char_boundary(end) {
                end -= 1;
            }
            self.draft.truncate(end);
        }

        let written = !self.draft.trim().is_empty();
        let stoppable = busy(m) && !written;
        let mut say = resp.submitted && written;
        if stoppable {
            if round_button(ui, act, Icon::Stop, "Stop (Esc)", Some(white(0.92)), Color::hex(0x16161C)) {
                m.push(Action::AgentInterrupt);
            }
        } else {
            let (fill, ink) = if written && usable { (th.accent, Color::WHITE) } else { (white(0.1), white(0.4)) };
            say |= round_button(ui, act, Icon::Up, "Say it (Enter)", Some(fill), ink) && written;
        }
        if say && usable {
            m.push(Action::AgentSay(self.draft.trim().to_string()));
            self.draft.clear();
            ui.set_text_input_selection("say", 0, 0);
        }

        // The microphone, with how loud it hears while the agent listens.
        if m.agent.state() == Some(AgentState::Listening) && !muted {
            let level = m.agent.levels.1.clamp(0.0, 1.0);
            let (cx, cy) = (mic.center().0 as f32, mic.center().1 as f32);
            ui.canvas.fill_circle(cx, cy, side as f32 / 2.0 * (0.8 + 0.5 * level), th.accent.fade(0.18 + 0.3 * level));
        }
        // Without the voice and the listener the agent neither listens
        // nor speaks: the microphone and the voice are not offered.
        if m.agent.status.as_ref().is_some_and(|s| s.written) {
            self.under(ui, m, l, usable);
            return;
        }
        let (icon, tip) =
            if muted { (Icon::MicOff, "Turn the microphone on") } else { (Icon::Mic, "Turn the microphone off") };
        if round_button(ui, mic, icon, tip, None, white(if muted { 0.45 } else { 0.9 })) {
            m.push(Action::AgentMute(!muted));
        }
        let (icon, tip) =
            if voice { (Icon::Volume, "Answer in writing only") } else { (Icon::Mute, "Answer aloud too") };
        if round_button(ui, speaker, icon, tip, None, white(if voice { 0.9 } else { 0.45 })) {
            m.push(Action::AgentVoice(!voice));
        }

        self.under(ui, m, l, usable);
    }

    /// What stands under a quiet workspace's field.
    fn under(&mut self, ui: &mut Ui, m: &mut Model, l: &Layout, usable: bool) {
        let shown = l.chips_shown;
        if shown < 0.02 {
            return;
        }
        let px = |units: f32| l.px(units);
        let row = l.chips;
        if !usable {
            // No key yet, or switched off: the way to its settings.
            let r = Rect::new(row.x + (row.w - px(170.0)) / 2, row.y, px(170.0), row.h);
            if ui.button(r, "Open Agent Settings") {
                m.push(Action::Launch("settings".into(), vec!["agent".into()]));
            }
            return;
        }
        let size = 13.0 * l.unit;
        let widths: Vec<i32> =
            SUGGESTIONS.iter().map(|s| ui.measure(s, Font::Regular, size) as i32 + px(30.0)).collect();
        let gap = px(10.0);
        // As many as fit on the line.
        let mut count = widths.len();
        while count > 1 && widths[..count].iter().sum::<i32>() + gap * (count as i32 - 1) > row.w {
            count -= 1;
        }
        let total: i32 = widths[..count].iter().sum::<i32>() + gap * (count as i32 - 1);
        let mut x = row.x + (row.w - total) / 2;
        for (text, &w) in SUGGESTIONS.iter().zip(&widths).take(count) {
            let r = Rect::new(x, row.y, w, row.h);
            let id = ui.id(text) ^ 0x5a9;
            let resp = ui.interact(id, r);
            let hover = ui.animate(id, if resp.hovered { 1.0 } else { 0.0 }, 8.0);
            let radius = r.h as f32 / 2.0;
            ui.canvas.fill_rounded_rect(r, radius, white((0.06 + 0.08 * hover) * shown));
            ui.canvas.stroke_rounded_rect(r, radius, 1.0, white((0.16 + 0.2 * hover) * shown));
            ui.label(r, text, Font::Regular, size, white((0.7 + 0.25 * hover) * shown), Align::Center);
            if resp.hovered {
                ui.set_cursor(Cursor::Hand);
            }
            if resp.clicked && shown > 0.9 {
                m.push(Action::AgentSay((*text).to_string()));
            }
            x += w + gap;
        }
    }
}
