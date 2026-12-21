// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The conversation on the workspace: the agent's presence at its head,
//! and under it the thread (`shell::agentic::thread`).
//!
//! * **The presence** is the agent's ring, which a click wakes or puts to
//!   sleep as in its window on the desktop; with it a greeting while
//!   nothing has been said, the agent's name after that, and a quieter
//!   line saying what it is doing.
//! * **The thread** is typography, not bubbles: what the user said in a
//!   dimmer voice, what the agent answered in a brighter and larger one,
//!   each growing as it is said; an answer that was cut off ends in a
//!   dash and says "Stopped"; and between them what the agent did, a line
//!   a step, each with how it
//!   stands (a spinner while it runs; done, failed, waiting for the user,
//!   declined, dropped) and the application it works in, or the part
//!   of the system that does it. A step that is done may show what came
//!   of it under its line: a few words on a card (a sum and what it
//!   comes to, what was remembered), or the desktop's new picture among
//!   the others. The thread starts under the presence and follows its
//!   end as it grows; the wheel reads back.
//! * **Consent** is asked at the thread's end ([`crate::approval`]), where
//!   the step that waits for it is.
//!
//! What a block of the thread takes is measured once for a thread and a
//! width, so that drawing costs what is seen of it.

use files::thumbs::Thumbnailer;
use gfx::{Align, Color, Filter, Rect};
use proto::agent::{AgentState, Shown, Speaker, Step, StepState};
use shell::agentic::greeting;
use shell::agentic::layout::Layout;
use shell::agentic::thread::Block;
use ui::{Cursor, Font, Icon, Ui};

use super::white;
use crate::approval::{self, Choice, Look};
use crate::{Action, Model, agent, apps};

/// Sizes of the thread's parts, in units (pixels on a screen 800 high).
const LABEL_SIZE: f32 = 11.5;
const LABEL_H: f32 = 20.0;
const USER_SIZE: f32 = 15.0;
const AGENT_SIZE: f32 = 16.5;
const STEP_SIZE: f32 = 13.5;
const STEP_H: f32 = 28.0;
/// The mark after an answer that was cut off: its words, their size, and
/// the room it takes with the space before it.
const CUT_MARK: &str = "Stopped";
const CUT_SIZE: f32 = 11.5;
const CUT_PAD: f32 = 9.0;
const CUT_GAP: f32 = 8.0;
/// What a step shows of what came of it: a card of words (their size, a
/// note's, the card's height without and with a note) and a strip of
/// pictures (how many at most, how high each is), and the space under
/// either.
const WORDS_SIZE: f32 = 19.0;
const NOTE_SIZE: f32 = 12.0;
const WORDS_H: f32 = 46.0;
const NOTED_H: f32 = 64.0;
const STRIP: usize = 5;
const STRIP_H: f32 = 62.0;
const SHOWN_GAP: f32 = 8.0;
/// How far a step's words are from its mark.
const STEP_INDENT: f32 = 28.0;
/// The space under what was said, and under a list of steps.
const SAID_GAP: f32 = 18.0;
const STEPS_GAP: f32 = 14.0;
/// The approval card, and the space the scroll bar keeps at the right.
const CARD_H: f32 = 150.0;
const BAR: i32 = 14;

/// What the thread was measured for.
#[derive(Clone, Copy, PartialEq)]
struct Measured {
    revision: u64,
    width: i32,
    unit: f32,
}

/// The conversation's view.
#[derive(Default)]
pub struct Conversation {
    /// "Always allow" as ticked on the approval shown.
    choice: Choice,
    /// How high each block of the thread is, and what that was measured
    /// for.
    heights: Vec<i32>,
    measured: Option<Measured>,
    /// What the view last followed to its end: the thread, and the
    /// approval asked.
    followed: (u64, Option<u64>),
    /// The small pictures of the wallpapers, made as a step first shows
    /// them.
    thumbs: Option<Thumbnailer>,
}

/// The wallpapers a step that set the one called `name` shows: the
/// system's own, [`STRIP`] of them at most with the chosen one among
/// them, and which of them it is. None if the picture is not one of the
/// system's.
fn strip<'a>(m: &'a Model, name: &str) -> Option<(&'a [String], usize)> {
    let chosen = m.wallpapers.iter().position(|p| files::path::file_stem(p) == name)?;
    let first = chosen.saturating_sub(STRIP / 2).min(m.wallpapers.len().saturating_sub(STRIP));
    let last = (first + STRIP).min(m.wallpapers.len());
    Some((&m.wallpapers[first..last], chosen - first))
}

/// How high what step `step` shows of what came of it is, in units, with
/// the space under it: nothing unless it is done and has something to
/// show.
fn shown_height(m: &Model, step: &Step) -> f32 {
    if step.state != StepState::Done {
        return 0.0;
    }
    match &step.shown {
        Shown::Nothing {} => 0.0,
        Shown::Words { note, .. } if note.is_empty() => WORDS_H + SHOWN_GAP,
        Shown::Words { .. } => NOTED_H + SHOWN_GAP,
        Shown::Wallpaper { name } => strip(m, name).map_or(0.0, |_| STRIP_H + SHOWN_GAP),
    }
}

/// The line under the agent's name: what it is doing.
fn caption(m: &Model) -> String {
    let Some(s) = &m.agent.status else { return "The agent is not running".into() };
    // What it wants to do waits for an answer.
    if !m.agent.approvals.is_empty() {
        return agent::WAITING.into();
    }
    match s.state {
        AgentState::Off | AgentState::Error => s.detail.clone(),
        AgentState::Asleep if s.written && s.preparing => greeting::PREPARING.into(),
        AgentState::Asleep if s.written => greeting::WRITTEN.into(),
        AgentState::Asleep => greeting::invitation(&s.name, !s.muted),
        AgentState::Waking => "One moment\u{2026}".into(),
        AgentState::Listening if s.muted => "Microphone off \u{00b7} type to talk".into(),
        AgentState::Listening => "Listening".into(),
        AgentState::Thinking if m.agent.thread.working() => "Working\u{2026}".into(),
        // What was written waits for the model, which is not ready yet.
        AgentState::Thinking if s.preparing => "Getting the model ready\u{2026}".into(),
        AgentState::Thinking => "Thinking\u{2026}".into(),
        AgentState::Speaking if s.voice => "Speaking".into(),
        AgentState::Speaking => "Answering".into(),
    }
}

/// The colour and the glyph of a step's state (none while it runs: a
/// spinner shows then).
fn state_mark(ui: &Ui, state: StepState) -> (Option<Icon>, Color) {
    let th = ui.theme();
    match state {
        StepState::Running => (None, th.accent),
        StepState::Done => (Some(Icon::Check), th.success),
        StepState::Failed => (Some(Icon::Close), th.danger),
        StepState::Waiting => (Some(Icon::Lock), th.warning),
        StepState::Declined | StepState::Cancelled => (Some(Icon::Minus), th.text_faint),
    }
}

/// What is drawn of something said: its words, with a dash after an
/// answer that was cut off.
fn said_text(text: &str, cut: bool) -> String {
    if cut { format!("{text} \u{2014}") } else { text.to_string() }
}

/// How something said is laid out `width` wide at `size`: how many lines
/// its words take, and where the mark of an answer that was cut off goes:
/// how far along which line (after its last word where there is room,
/// else on a line of its own).
fn said_layout(ui: &Ui, text: &str, size: f32, width: i32, unit: f32, cut: bool) -> (usize, Option<(usize, i32)>) {
    let regular = ui.ctx.font(Font::Regular);
    let lines = ui.ctx.text.wrap(regular, size, text, width as f32);
    let count = lines.len().max(1);
    if !cut {
        return (count, None);
    }
    let last = lines.last().map_or("", |range| &text[range.clone()]);
    let along = ui.ctx.text.measure(regular, size, last.trim_end()).ceil() as i32 + (CUT_GAP * unit).round() as i32;
    let mark =
        ui.measure(CUT_MARK, Font::Regular, CUT_SIZE * unit).ceil() as i32 + (2.0 * CUT_PAD * unit).round() as i32;
    if along + mark <= width { (count, Some((count - 1, along))) } else { (count + 1, Some((count, 0))) }
}

/// What a settled step says of how it ended, beside its title.
fn state_note(step: &Step) -> &str {
    match step.state {
        StepState::Waiting => "needs your OK",
        StepState::Declined => "not allowed",
        StepState::Cancelled => "stopped",
        StepState::Failed | StepState::Running | StepState::Done => "",
    }
}

impl Conversation {
    /// Measures the thread's blocks for a view `width` wide, unless they
    /// are measured for it already.
    fn measure(&mut self, ui: &Ui, m: &Model, width: i32, unit: f32) {
        let now = Measured { revision: m.agent.thread.revision(), width, unit };
        if self.measured == Some(now) {
            return;
        }
        let px = |units: f32| (units * unit).round() as i32;
        let regular = ui.ctx.font(Font::Regular);
        let lines = |text: &str, size: f32, cut: bool| {
            let (n, _) = said_layout(ui, &said_text(text, cut), size * unit, width, unit, cut);
            (n as f32 * ui.ctx.text.metrics(regular, size * unit).line_height).ceil() as i32
        };
        self.heights = m
            .agent
            .thread
            .blocks()
            .iter()
            .map(|block| match block {
                Block::Said { speaker: Speaker::User, text, cut, .. } => {
                    px(LABEL_H) + lines(text, USER_SIZE, *cut) + px(SAID_GAP)
                }
                Block::Said { speaker: Speaker::Agent, text, cut, .. } => {
                    px(LABEL_H) + lines(text, AGENT_SIZE, *cut) + px(SAID_GAP)
                }
                Block::Steps(steps) => {
                    steps.iter().map(|s| px(STEP_H) + px(shown_height(m, s))).sum::<i32>() + px(STEPS_GAP)
                }
            })
            .collect();
        self.measured = Some(now);
    }

    /// Draws the presence and the thread. `settled` is how much the
    /// conversation is the middle of the screen's alone (the greeting has
    /// gone, the stage has not come).
    pub fn draw(&mut self, ui: &mut Ui, m: &mut Model, l: &Layout, settled: f32) {
        self.presence(ui, m, l);
        // The thread has room once the workspace is past its quiet
        // composition.
        if l.thread.h > l.px(60.0) {
            self.thread(ui, m, l, settled.max(l.stage_shown));
        }
    }

    /// The ring, the line with it and the line under that.
    fn presence(&mut self, ui: &mut Ui, m: &mut Model, l: &Layout) {
        let now = ui.now();
        let (cx, cy) = l.ring;
        let reach = l.ring_radius as i32 + l.px(10.0);
        let ring = Rect::new(cx - reach, cy - reach, 2 * reach, 2 * reach);
        let resp = ui.interact(ui.id("ring"), ring);
        if resp.hovered {
            ui.set_cursor(Cursor::Hand);
            let tip = if m.agent.active() { "Put it to sleep" } else { "Talk (Super+Space)" };
            ui.tooltip(ui.id("ring"), ring, tip);
        }
        agent::draw_presence(&mut ui.canvas, cx as f32, cy as f32, l.ring_radius, &m.agent, now);
        if resp.clicked {
            m.push(if m.agent.active() { Action::AgentSleep } else { Action::AgentWake });
        }

        // A greeting while nothing has been said; the agent's name after.
        let quiet = l.chips_shown;
        let align = if l.centred > 0.5 { Align::Center } else { Align::Left };
        // The lines fade out and in as they change sides.
        let turn = (2.0 * l.centred - 1.0).abs();
        if quiet > 0.02 {
            let hour = runtime::time::DateTime::now().hour as u32;
            let text = greeting::greeting(hour, m.account.as_ref().map(|a| a.full_name.as_str()));
            ui.label(l.heading, &text, Font::Regular, l.heading_size, white(quiet * turn), align);
        }
        if quiet < 0.98 {
            let name = m.agent.name().to_string();
            ui.label(l.heading, &name, Font::Bold, l.heading_size, white((1.0 - quiet) * turn), align);
        }
        let caption = caption(m);
        let font = ui.ctx.font(Font::Regular);
        let line = ui.ctx.text.ellipsize(font, l.caption_size, &caption, l.caption.w as f32);
        ui.label(l.caption, &line, Font::Regular, l.caption_size, white(0.58 * turn), align);
    }

    /// The thread, in `l.thread`, `shown` of it (0 to 1).
    fn thread(&mut self, ui: &mut Ui, m: &mut Model, l: &Layout, shown: f32) {
        let view = l.thread;
        let width = view.w - BAR;
        self.measure(ui, m, width, l.unit);
        let approval = m.agent.approvals.first().cloned();
        let thinking = m.agent.state() == Some(AgentState::Thinking) && !m.agent.thread.working();
        // Higher where it shows what would run.
        let card_h = approval.as_ref().map_or(0, |a| l.px(CARD_H) + approval::extra(a, Look::Window, width));
        let card = if approval.is_some() { card_h + l.px(10.0) } else { 0 };
        let dots = if thinking { l.px(STEP_H) } else { 0 };
        let content: i32 = self.heights.iter().sum::<i32>() + card + dots;
        // New at its end: the view follows.
        let following = (m.agent.thread.revision(), approval.as_ref().map(|a| a.id));
        if following != self.followed {
            self.followed = following;
            ui.scroll_by("thread", i32::MAX / 2);
        }
        if m.agent.thread.is_empty() && approval.is_none() {
            let hint = "Ask for anything. It happens here, where you can watch.";
            let at = Rect::new(view.x, view.y + l.px(8.0), width, l.px(60.0));
            ui.paragraph(at, hint, 14.0 * l.unit, white(0.42 * shown));
            return;
        }
        let blocks = m.agent.thread.blocks();
        let agent_name = m.agent.name().to_string();
        let heights = &self.heights;
        let thumbs = &mut self.thumbs;
        if let Some(t) = thumbs {
            t.collect();
        }
        let mut asked = None;
        ui.scroll_area(view, "thread", content, |ui, offset| {
            let mut y = view.y - offset;
            for (block, &h) in blocks.iter().zip(heights) {
                // Only what is seen is drawn.
                if y + h >= view.y && y <= view.bottom() {
                    draw_block(ui, m, l, block, Rect::new(view.x, y, width, h), &agent_name, shown, thumbs);
                }
                y += h;
            }
            if thinking {
                draw_dots(ui, l, Rect::new(view.x, y, width, dots), shown);
                y += dots;
            }
            if approval.is_some() {
                asked = Some(Rect::new(view.x, y, width, card_h));
            }
        });
        // The card is drawn outside the scrolling view's closure, which
        // holds the thread: its buttons act on the model.
        if let (Some(req), Some(at)) = (approval, asked)
            && at.y >= view.y - 4
            && at.bottom() <= view.bottom() + 4
        {
            approval::card(ui, m, &req, at, &mut self.choice, Look::Window);
        }
    }
}

/// Draws one block of the thread in `r`.
#[allow(clippy::too_many_arguments)]
fn draw_block(
    ui: &mut Ui,
    m: &Model,
    l: &Layout,
    block: &Block,
    r: Rect,
    agent_name: &str,
    shown: f32,
    thumbs: &mut Option<Thumbnailer>,
) {
    let px = |units: f32| l.px(units);
    match block {
        Block::Said { speaker, text, cut, .. } => {
            let (label, size, ink) = match speaker {
                Speaker::User => ("You", USER_SIZE, 0.66),
                Speaker::Agent => (agent_name, AGENT_SIZE, 0.96),
            };
            let head = Rect::new(r.x, r.y, r.w, px(LABEL_H));
            ui.label(head, label, Font::Bold, LABEL_SIZE * l.unit, white(0.38 * shown), Align::Left);
            let body = Rect::new(r.x, r.y + px(LABEL_H), r.w, r.h - px(LABEL_H));
            let text = said_text(text, *cut);
            ui.paragraph(body, &text, size * l.unit, white(ink * shown));
            // Cut off: it says so where it ends.
            if let (_, Some((line, along))) = said_layout(ui, &text, size * l.unit, r.w, l.unit, *cut) {
                let regular = ui.ctx.font(Font::Regular);
                let line_h = ui.ctx.text.metrics(regular, size * l.unit).line_height;
                let w = ui.measure(CUT_MARK, Font::Regular, CUT_SIZE * l.unit).ceil() as i32 + 2 * px(CUT_PAD);
                let h = px(20.0);
                let y = body.y + (line as f32 * line_h + (line_h - h as f32) / 2.0).round() as i32;
                let mark = Rect::new(body.x + along, y, w, h);
                ui.canvas.fill_rounded_rect(mark, h as f32 / 2.0, white(0.1 * shown));
                ui.label(mark, CUT_MARK, Font::Regular, CUT_SIZE * l.unit, white(0.62 * shown), Align::Center);
            }
        }
        Block::Steps(steps) => {
            // Where each step's line is: under the one before and what
            // that shows.
            let mut tops = Vec::with_capacity(steps.len());
            let mut y = r.y;
            for step in steps.iter() {
                tops.push(y);
                y += px(STEP_H) + px(shown_height(m, step));
            }
            // A hairline joins the steps: one piece of work.
            let rail = r.x + px(8.0);
            if let (Some(first), Some(last)) = (tops.first(), tops.last())
                && steps.len() > 1
            {
                let (top, bottom) = (first + px(STEP_H) / 2, last + px(STEP_H) / 2);
                ui.canvas.fill_rect(Rect::new(rail, top, 1, bottom - top), white(0.12 * shown));
            }
            for (step, &top) in steps.iter().zip(&tops) {
                let row = Rect::new(r.x, top, r.w, px(STEP_H));
                draw_step(ui, m, l, step, row, shown);
                let under = px(shown_height(m, step)) - px(SHOWN_GAP);
                if under > 0 {
                    let at = Rect::new(r.x + px(STEP_INDENT), row.bottom(), r.w - px(STEP_INDENT), under);
                    draw_shown(ui, m, l, step, at, shown, thumbs);
                }
            }
        }
    }
}

/// Draws what step `step` shows of what came of it, in `r` under its
/// line.
fn draw_shown(ui: &mut Ui, m: &Model, l: &Layout, step: &Step, r: Rect, shown: f32, thumbs: &mut Option<Thumbnailer>) {
    let px = |units: f32| l.px(units);
    match &step.shown {
        Shown::Nothing {} => {}
        Shown::Words { text, note } => {
            // A card as wide as its words, within the thread.
            let (size, small) = (WORDS_SIZE * l.unit, NOTE_SIZE * l.unit);
            let pad = px(16.0);
            let room = (r.w - 2 * pad).max(0) as f32;
            let bold = ui.ctx.font(Font::Bold);
            let regular = ui.ctx.font(Font::Regular);
            let words = ui.ctx.text.ellipsize(bold, size, text, room);
            let noted = ui.ctx.text.ellipsize(regular, small, note, room);
            let wide = ui.measure(&words, Font::Bold, size).max(ui.measure(&noted, Font::Regular, small));
            let card = Rect::new(r.x, r.y, (wide.ceil() as i32 + 2 * pad).min(r.w), r.h);
            let radius = 12.0 * l.unit;
            ui.canvas.fill_rounded_rect(card, radius, white(0.07 * shown));
            ui.canvas.stroke_rounded_rect(card, radius, 1.0, white(0.12 * shown));
            let inner = Rect::new(card.x + pad, card.y, card.w - 2 * pad, card.h);
            if note.is_empty() {
                ui.label(inner, &words, Font::Bold, size, white(0.96 * shown), Align::Left);
            } else {
                let top = Rect::new(inner.x, inner.y + px(9.0), inner.w, px(26.0));
                ui.label(top, &words, Font::Bold, size, white(0.96 * shown), Align::Left);
                let under = Rect::new(inner.x, top.bottom() + px(2.0), inner.w, px(18.0));
                ui.label(under, &noted, Font::Regular, small, white(0.5 * shown), Align::Left);
            }
        }
        Shown::Wallpaper { name } => {
            let Some((pictures, chosen)) = strip(m, name) else { return };
            let thumbs = match thumbs {
                Some(t) => t,
                None => match Thumbnailer::new(320, 200) {
                    Some(t) => thumbs.insert(t),
                    None => return,
                },
            };
            let (h, gap) = (r.h, px(8.0));
            let w = (h * 16 / 10).min((r.w - gap * (STRIP as i32 - 1)) / STRIP as i32);
            // Pictures are clipped to their places, which are square.
            let radius = 2.0;
            for (i, path) in pictures.iter().enumerate() {
                let at = Rect::new(r.x + i as i32 * (w + gap), r.y, w, h);
                ui.canvas.fill_rect(at, white(0.08 * shown));
                if let Some(picture) = thumbs.get(path) {
                    // Covering its place: the middle of the picture.
                    let (pw, ph) = (picture.width.max(1) as f32, picture.height.max(1) as f32);
                    let scale = (at.w as f32 / pw).max(at.h as f32 / ph);
                    let (pw, ph) = ((pw * scale) as i32 + 1, (ph * scale) as i32 + 1);
                    let dest = Rect::new(at.x + (at.w - pw) / 2, at.y + (at.h - ph) / 2, pw, ph);
                    ui.canvas.save();
                    ui.canvas.clip_to(at);
                    ui.canvas.draw_bitmap_scaled(picture, dest, Filter::Bilinear, (255.0 * shown) as u8);
                    ui.canvas.restore();
                }
                if i == chosen {
                    let edge = ui.theme().accent.fade(shown);
                    ui.canvas.stroke_rounded_rect(at.inflate(2), radius, (2.0 * l.unit).max(1.5), edge);
                } else {
                    // The others stand back.
                    ui.canvas.fill_rect(at, Color::rgba(0, 0, 0, (110.0 * shown) as u8));
                }
            }
            // Until every picture is here, look again shortly.
            if thumbs.pending() {
                ui.repaint_at(ui.now() + 150_000_000);
            }
        }
    }
}

/// Draws one step in the row `r`: how it stands, the application it works
/// in, what it does and what it acts on.
fn draw_step(ui: &mut Ui, m: &Model, l: &Layout, step: &Step, r: Rect, shown: f32) {
    let px = |units: f32| l.px(units);
    let (glyph, color) = state_mark(ui, step.state);
    let mark = Rect::new(r.x, r.y + (r.h - px(17.0)) / 2, px(17.0), px(17.0));
    // The mark hides the rail behind it.
    match glyph {
        Some(icon) => {
            ui.canvas.fill_circle(mark.center().0 as f32, mark.center().1 as f32, px(8.5) as f32, Color::hex(0x16161C));
            icon.draw(&mut ui.canvas, mark, 12.0 * l.unit, color.fade(shown));
        }
        None => {
            ui.canvas.fill_circle(mark.center().0 as f32, mark.center().1 as f32, px(8.5) as f32, Color::hex(0x16161C));
            ui.spinner(mark.center().0, mark.center().1, 6.0 * l.unit);
        }
    }
    let mut x = r.x + px(STEP_INDENT);
    // The application it works in, or the part of the system that does
    // it, as its tile and its name.
    let by = match m.app(&step.app) {
        Some(app) => Some((app.id.as_str(), app.name.clone(), apps::icon_for(app))),
        None => apps::part(&m.apps, &step.part).map(|(name, icon)| (step.part.as_str(), name, icon)),
    };
    if let Some((id, _, icon)) = &by {
        let tile = Rect::new(x, r.y + (r.h - px(18.0)) / 2, px(18.0), px(18.0));
        apps::draw_tile(&mut ui.canvas, tile, id, *icon);
        x += px(26.0);
    }
    let over = step.state.settled() && step.state != StepState::Done;
    let ink = if over && step.state != StepState::Failed { 0.5 } else { 0.86 };
    let size = STEP_SIZE * l.unit;
    let title = match &by {
        Some((_, name, _)) => format!("{name} \u{00b7} {}", step.title),
        None => step.title.clone(),
    };
    let room = (r.right() - x) as f32;
    let regular = ui.ctx.font(Font::Regular);
    let title = ui.ctx.text.ellipsize(regular, size, &title, room);
    let used = ui.measure(&title, Font::Regular, size) as i32;
    ui.label(Rect::new(x, r.y, used + 2, r.h), &title, Font::Regular, size, white(ink * shown), Align::Left);
    // Beside it, more faintly: how it ended, or what it acts on (which
    // words under it say again).
    let said_under = step.state == StepState::Done && matches!(step.shown, Shown::Words { .. });
    let detail = if said_under { "" } else { step.detail.as_str() };
    let note = match (state_note(step), detail) {
        ("", detail) => detail.to_string(),
        (note, "") => note.to_string(),
        (note, detail) => format!("{note} \u{00b7} {detail}"),
    };
    let rest = r.right() - x - used - px(10.0);
    if !note.is_empty() && rest > px(40.0) {
        let note = ui.ctx.text.ellipsize(regular, size, &note, rest as f32);
        let color =
            if step.state == StepState::Failed { ui.theme().danger.fade(0.9 * shown) } else { white(0.36 * shown) };
        ui.label(Rect::new(x + used + px(10.0), r.y, rest, r.h), &note, Font::Regular, size, color, Align::Left);
    }
}

/// Three dots that swell in turn: the agent is thinking, with nothing to
/// show for it yet.
fn draw_dots(ui: &mut Ui, l: &Layout, r: Rect, shown: f32) {
    let t = (ui.now() % 1_200_000_000) as f32 / 1_200_000_000.0;
    for i in 0..3 {
        let phase = (t - i as f32 * 0.18).rem_euclid(1.0);
        let swell = if phase < 0.5 { 1.0 - (phase * 4.0 - 1.0).abs().min(1.0) } else { 0.0 };
        let cx = r.x as f32 + l.unit * (9.0 + 13.0 * i as f32);
        let cy = r.y as f32 + r.h as f32 / 2.0;
        ui.canvas.fill_circle(cx, cy, l.unit * (2.6 + 1.2 * swell), white((0.3 + 0.5 * swell) * shown));
    }
}
