// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The stage: the part of the workspace beside the conversation, where the
//! applications are.
//!
//! * **In front**, an application is a window like any other, which the
//!   window system draws over the stage and the user works in directly: the
//!   shell has it fill the stage as it comes (`shell::agentic::staging`).
//!   The workspace draws nothing under it.
//! * **At work**, with no window in front, the applications the agent
//!   works in in the background (their windows are headless, see
//!   `proto::display`) show as live pictures ([`Stage::draw`]): mirrors,
//!   which the window system scales and draws where the workspace places
//!   them, so the shell never reads an application's pixels. The one the
//!   agent is in now is large, the others in a row under it. Under each,
//!   its name and what the agent is doing in it now; a click brings it in
//!   front, where it is the user's, and its close button closes it.
//! * **The shelf**, at the stage's foot (or the screen's, while the
//!   conversation has the middle of it), names everything open: what is in
//!   front, what waits (the windows set aside as the mode came, and those
//!   the user sent there), and what the agent works in. A click brings one
//!   in front, or sends the one in front back to wait. After them, what the
//!   agent keeps that is no window: each timer, counting down to when it
//!   is due.
//!
//! A mirror is made only for a picture the stage shows, and an application
//! in the background draws only while its picture is seen.

use gfx::{Align, Bitmap, Color, FillRule, Path, Rect};
use proto::agent::StepState;
use proto::display::{WindowInfo, WindowState};
use shell::agentic::layout::{self, Layout, TILES, Tile};
use shell::agentic::{consent, greeting};
use ui::window::Display;
use ui::{Cursor, Font, Icon, Ui};

use super::white;
use crate::{Action, Model, apps};

/// What a picture shows where the application's window does not reach.
const BEHIND: Color = Color::hex(0x101014);
/// The pictures' corners, in units.
const RADIUS: f32 = 10.0;

/// What there is for the stage.
pub struct Scene {
    /// An application's window is on the stage, in front.
    pub front: bool,
    /// The applications at work in the background that show as live
    /// pictures (none while a window is in front): the one the agent is
    /// at work in now last, which the stage shows largest.
    pub pictured: Vec<WindowInfo>,
    /// Everything open, for the shelf: the user's windows as they are
    /// stacked, then what the agent works in.
    pub shelf: Vec<WindowInfo>,
}

/// What there is for the stage at `now`.
pub fn scene(m: &Model, now: u64) -> Scene {
    let front = m.windows.iter().any(|w| w.state != WindowState::Minimized);
    let background = m.settled_background(now);
    let mut pictured = if front { Vec::new() } else { background[background.len().saturating_sub(TILES)..].to_vec() };
    // The one the agent took a step in last comes last: it is in front.
    if let Some(app) = m.agent.thread.last_app()
        && let Some(i) = pictured.iter().rposition(|w| w.app_id == app)
    {
        let at_work = pictured.remove(i);
        pictured.push(at_work);
    }
    let shelf = m.windows.iter().chain(&background).cloned().collect();
    Scene { front, pictured, shelf }
}

/// How window `w`'s application is called: its name, or its window's title.
fn app_name(m: &Model, w: &WindowInfo) -> String {
    m.app(&w.app_id).map_or_else(|| w.title.clone(), |a| a.name.clone())
}

/// The stage's view.
#[derive(Default)]
pub struct Stage {
    /// The mirror of each window pictured, by window (none if the window
    /// system would not make one: its tile shows instead).
    mirrors: Vec<(u32, Option<u32>)>,
}

impl Stage {
    /// Keeps a mirror for each window of `pictured`, in the workspace's
    /// window `window`, and destroys the others.
    pub fn sync(&mut self, display: &Display, window: u32, pictured: &[WindowInfo]) {
        self.mirrors.retain(|&(source, mirror)| {
            let keep = pictured.iter().any(|w| w.id == source);
            if !keep && let Some(m) = mirror {
                let _ = display.destroy_subsurface(m);
            }
            keep
        });
        for w in pictured {
            if !self.mirrors.iter().any(|&(s, _)| s == w.id) {
                let mirror = display.create_mirror(window, w.id).ok().and_then(Result::ok);
                match mirror {
                    Some(_) => println!("the stage shows {} at work in the background", w.app_id),
                    None => println!("the window system made no picture of {} for the stage", w.app_id),
                }
                self.mirrors.push((w.id, mirror));
            }
        }
    }

    fn mirror(&self, id: u32) -> Option<u32> {
        self.mirrors.iter().find(|&&(s, _)| s == id).and_then(|&(_, m)| m)
    }

    /// Where the pictures of `pictured` go on the stage.
    pub fn tiles(&self, l: &Layout, pictured: &[WindowInfo]) -> Vec<Tile> {
        let sizes: Vec<(u32, u32)> = pictured.iter().map(|w| (w.width, w.height)).collect();
        layout::tiles(l.windows, l.unit, &sizes)
    }

    /// The places the window system draws: the pictures that have a
    /// mirror, which the workspace's backdrop is not painted under.
    pub fn holes(&self, pictured: &[WindowInfo], tiles: &[Tile]) -> Vec<Rect> {
        pictured.iter().zip(tiles).filter(|(w, _)| self.mirror(w.id).is_some()).map(|(_, t)| t.picture).collect()
    }

    /// Draws the stage: the pictures in `tiles` (of `scene.pictured`) and
    /// the shelf. `backdrop` is what the workspace shows around them.
    pub fn draw(&mut self, ui: &mut Ui, m: &mut Model, l: &Layout, scene: &Scene, tiles: &[Tile], backdrop: &Bitmap) {
        for (w, tile) in scene.pictured.iter().zip(tiles) {
            self.picture(ui, m, l, w, *tile, backdrop);
        }
        shelf(ui, m, l, scene);
    }

    /// One application at work: its live picture, and its line under it.
    fn picture(&mut self, ui: &mut Ui, m: &mut Model, l: &Layout, w: &WindowInfo, tile: Tile, backdrop: &Bitmap) {
        let th = ui.theme().clone();
        let px = |units: f32| l.px(units);
        let (p, radius) = (tile.picture, RADIUS * l.unit);
        let name = app_name(m, w);
        let id = ui.id(&format!("picture-{}", w.id));
        let resp = ui.interact(id, p);
        match self.mirror(w.id) {
            Some(mirror) => {
                ui.subsurface(mirror, p, BEHIND);
                // Its corners rounded over the picture: each filled with
                // what the backdrop shows there.
                let mut corners = Path::new();
                corners.rect(p.x as f32, p.y as f32, p.w as f32, p.h as f32);
                corners.rounded_rect(p.x as f32, p.y as f32, p.w as f32, p.h as f32, [radius; 4]);
                let reach = radius.ceil() as i32 + 1;
                for (cx, cy) in [
                    (p.x, p.y),
                    (p.right() - reach, p.y),
                    (p.x, p.bottom() - reach),
                    (p.right() - reach, p.bottom() - reach),
                ] {
                    let corner = Rect::new(cx, cy, reach, reach);
                    let behind = Color(backdrop.get(corner.center().0, corner.center().1) | 0xFF00_0000);
                    ui.canvas.save();
                    ui.canvas.clip_to(corner);
                    ui.canvas.fill_path(&corners, behind, FillRule::EvenOdd);
                    ui.canvas.restore();
                }
            }
            None => {
                // No picture: its tile, as large as fits.
                ui.canvas.fill_rounded_rect(p, radius, BEHIND);
                if let Some(app) = m.app(&w.app_id) {
                    let s = (p.w.min(p.h) / 3).clamp(px(24.0), px(96.0));
                    apps::draw_tile(&mut ui.canvas, p.centered(s, s), &app.id, apps::icon_for(app));
                }
            }
        }
        let edge = if resp.hovered { th.accent } else { white(0.16) };
        ui.canvas.stroke_rounded_rect(p, radius, (1.2 * l.unit).max(1.0), edge);

        // Closing, at its corner, while the pointer is on the picture.
        let close = Rect::new(p.right() - px(38.0), p.y + px(10.0), px(28.0), px(28.0));
        let mut closed = false;
        if resp.hovered || ui.hovered(close) {
            ui.set_cursor(Cursor::Hand);
            ui.canvas.fill_rounded_rect(close, close.h as f32 / 2.0, Color::rgba(0, 0, 0, 170));
            closed = ui.icon_button(close, Icon::Close, &format!("Close {name}"));
            if !ui.hovered(close) {
                ui.tooltip(id, p, &format!("Bring {name} in front"));
            }
        }
        if closed {
            m.push(Action::CloseWindow(w.id));
        } else if resp.clicked {
            m.push(Action::Activate(w.id));
        }

        // Under it: the application, and what the agent is doing in it.
        let c = tile.caption;
        let mut x = c.x + px(2.0);
        if let Some(app) = m.app(&w.app_id) {
            let s = px(20.0);
            apps::draw_tile(&mut ui.canvas, Rect::new(x, c.y + (c.h - s) / 2, s, s), &app.id, apps::icon_for(app));
            x += s + px(9.0);
        }
        // What it is doing there, with a spinner; or a tick and what it
        // did last, once its work there is done. The mark has its room
        // beside the name, however narrow the picture.
        // A step held for the user says so in place of turning.
        let step = m.agent.thread.doing_in(&w.app_id);
        let waiting = step.is_some_and(|s| s.state == StepState::Waiting);
        let doing = step.map(|s| if waiting { consent::waiting(&s.title) } else { s.title.clone() });
        let done = m.agent.thread.done_in(&w.app_id).map(|s| s.title.clone());
        let ticked = doing.is_none() && done.is_some();
        let mark = px(16.0);
        let marked = doing.is_some() || ticked;
        let size = 14.0 * l.unit;
        let bold = ui.ctx.font(Font::Bold);
        let room = c.right() - x - if marked { px(12.0) + mark } else { 0 };
        let title = ui.ctx.text.ellipsize(bold, size, &name, room.max(1) as f32);
        let used = ui.measure(&title, Font::Bold, size) as i32;
        ui.label(Rect::new(x, c.y, used + 2, c.h), &title, Font::Bold, size, white(0.92), Align::Left);
        x += used + px(12.0);
        let rest = c.right() - x;
        if ticked && rest >= mark {
            let at = Rect::new(x, c.y + (c.h - mark) / 2, mark, mark);
            ui.canvas.fill_rounded_rect(at, mark as f32 / 2.0, th.success);
            ui.icon(at, Icon::Check, (mark - px(6.0)) as f32, Color::WHITE);
        } else if waiting && rest >= mark {
            ui.icon(Rect::new(x, c.y + (c.h - mark) / 2, mark, mark), Icon::Lock, 14.0 * l.unit, th.warning);
        } else if marked && rest >= mark {
            ui.spinner(x + px(7.0), c.y + c.h / 2, 5.5 * l.unit);
        }
        if let Some(text) = doing.or(done).filter(|_| rest > px(60.0)) {
            let regular = ui.ctx.font(Font::Regular);
            let text = ui.ctx.text.ellipsize(regular, size, &text, (rest - px(22.0)) as f32);
            ui.label(
                Rect::new(x + px(22.0), c.y, rest - px(22.0), c.h),
                &text,
                Font::Regular,
                size,
                white(0.56),
                Align::Left,
            );
        }
    }
}

/// The most timers the shelf shows: the soonest.
const TIMERS: usize = 3;

/// The shelf: a pill for everything open, and one for each timer, in the
/// middle of the stage's foot.
fn shelf(ui: &mut Ui, m: &mut Model, l: &Layout, scene: &Scene) {
    let clock = runtime::time::unix_time_ns();
    let timers: Vec<(String, String)> = m
        .agent
        .timers
        .iter()
        .filter(|t| t.due > clock / 1_000_000_000)
        .take(TIMERS)
        .map(|t| (t.label.clone(), greeting::countdown(t.due - clock / 1_000_000_000)))
        .collect();
    if scene.shelf.is_empty() && timers.is_empty() {
        return;
    }
    let th = ui.theme().clone();
    let px = |units: f32| l.px(units);
    let shown = l.shelf_shown;
    if shown < 0.02 {
        return;
    }
    let row = l.shelf;
    let size = 13.0 * l.unit;
    let (gap, pad, tile) = (px(8.0), px(12.0), px(20.0));
    let names: Vec<String> = scene.shelf.iter().map(|w| app_name(m, w)).collect();
    // Each as wide as its name, up to a limit that lets them all fit.
    let n = (scene.shelf.len() + timers.len()) as i32;
    let most = ((row.w - gap * (n - 1)) / n).clamp(tile + 2 * pad, px(190.0));
    let widths: Vec<i32> = names
        .iter()
        .map(|name| {
            (tile + px(8.0) + ui.measure(name, Font::Regular, size).ceil() as i32 + px(4.0) + 2 * pad).min(most)
        })
        .collect();
    // A timer's pill has room for its time, whatever its label takes.
    let clock_widths: Vec<i32> =
        timers.iter().map(|(_, time)| ui.measure(time, Font::Bold, size).ceil() as i32).collect();
    let timer_widths: Vec<i32> = timers
        .iter()
        .zip(&clock_widths)
        .map(|((label, _), clock_w)| {
            let label_w = ui.measure(label, Font::Regular, size).ceil() as i32;
            let least = tile + px(8.0) + clock_w + px(4.0) + 2 * pad;
            (least + label_w + px(8.0)).min(most.max(least))
        })
        .collect();
    let total: i32 = widths.iter().chain(&timer_widths).sum::<i32>() + gap * (n - 1);
    let start = row.x + (row.w - total).max(0) / 2;
    // The timers, after everything open.
    let mut x = start + widths.iter().sum::<i32>() + gap * widths.len() as i32;
    for (((label, time), &width), &time_w) in timers.iter().zip(&timer_widths).zip(&clock_widths) {
        let r = Rect::new(x, row.y + px(3.0), width, row.h - px(6.0));
        x += width + gap;
        if r.right() > row.right() {
            break;
        }
        let radius = r.h as f32 / 2.0;
        ui.canvas.fill_rounded_rect(r, radius, white(0.06 * shown));
        ui.canvas.stroke_rounded_rect(r, radius, 1.0, white(0.14 * shown));
        let icon = Rect::new(r.x + pad, r.y + (r.h - tile) / 2, tile, tile);
        apps::draw_tile(&mut ui.canvas, icon, proto::agent::part::TIMER, Icon::Clock);
        let at = Rect::new(r.right() - pad - time_w, r.y, time_w + px(2.0), r.h);
        ui.label(at, time, Font::Bold, size, white(0.92 * shown), Align::Left);
        let room = at.x - px(8.0) - icon.right() - px(8.0);
        if room > px(16.0) {
            let regular = ui.ctx.font(Font::Regular);
            let text = ui.ctx.text.ellipsize(regular, size, label, room as f32);
            let name = Rect::new(icon.right() + px(8.0), r.y, room, r.h);
            ui.label(name, &text, Font::Regular, size, white(0.72 * shown), Align::Left);
        }
        let id = ui.id(&format!("shelf-timer-{label}"));
        if ui.interact(id, r).hovered {
            ui.tooltip(id, r, &format!("{label} \u{00b7} due in {time}"));
        }
    }
    // They count down by the second.
    if !timers.is_empty() {
        ui.repaint_at(ui.now() + 1_000_000_000 - clock % 1_000_000_000 + 20_000_000);
    }
    let mut x = start;
    for ((w, name), &width) in scene.shelf.iter().zip(&names).zip(&widths) {
        let r = Rect::new(x, row.y + px(3.0), width, row.h - px(6.0));
        x += width + gap;
        if r.right() > row.right() {
            break;
        }
        let in_front = w.focused && w.state != WindowState::Minimized;
        let waiting = !w.headless && w.state == WindowState::Minimized;
        let id = ui.id(&format!("shelf-{}", w.id));
        let resp = ui.interact(id, r);
        let hover = ui.animate(id, if resp.hovered { 1.0 } else { 0.0 }, 8.0);
        let radius = r.h as f32 / 2.0;
        let fill = if in_front { 0.16 } else { 0.06 } + 0.08 * hover;
        ui.canvas.fill_rounded_rect(r, radius, white(fill * shown));
        ui.canvas.stroke_rounded_rect(r, radius, 1.0, white(if in_front { 0.34 } else { 0.14 } * shown));
        let icon = Rect::new(r.x + pad, r.y + (r.h - tile) / 2, tile, tile);
        match m.app(&w.app_id) {
            Some(app) => apps::draw_tile(&mut ui.canvas, icon, &app.id, apps::icon_for(app)),
            None => Icon::Grid.draw(&mut ui.canvas, icon, tile as f32 * 0.8, white(0.8 * shown)),
        }
        let room = r.right() - pad + px(4.0) - icon.right() - px(8.0);
        if room > px(16.0) {
            let regular = ui.ctx.font(Font::Regular);
            let text = ui.ctx.text.ellipsize(regular, size, name, room as f32);
            let ink = if waiting { 0.55 } else { 0.9 };
            let at = Rect::new(icon.right() + px(8.0), r.y, room, r.h);
            ui.label(at, &text, Font::Regular, size, white(ink * shown), Align::Left);
        }
        // The agent is at work in it: the mark of something running.
        if w.headless {
            let (cx, cy) = (r.right() as f32 - 7.0 * l.unit, r.y as f32 + 7.0 * l.unit);
            ui.canvas.fill_circle(cx, cy, 3.2 * l.unit, th.accent.fade(shown));
        }
        if resp.hovered {
            ui.set_cursor(Cursor::Hand);
            let tip = if in_front {
                format!("Set {name} aside")
            } else if w.headless {
                format!("{name} \u{00b7} at work for {}", m.agent.name())
            } else {
                w.title.clone()
            };
            ui.tooltip(id, r, &tip);
        }
        if resp.clicked {
            m.push(if in_front { Action::Minimize(w.id) } else { Action::Activate(w.id) });
        }
    }
}
