// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the agent does in the background, in its window: the applications
//! it works in that are not on the screen (their windows are headless, see
//! `proto::display`), each as a live preview, its name under it. A click
//! on a preview brings the application to the front, where it is the
//! user's; a button on it closes it.
//!
//! * **Previews are the window system's.** Each is a mirror of the
//!   application's window ([`Section::sync`]), which the window system
//!   scales and draws where the agent's window places it: the shell never
//!   reads the application's pixels. A mirror is made only for a preview
//!   the window shows, and the application draws only while its preview is
//!   seen, a few frames a second; with the agent's window closed, nothing.
//! * **Each the shape of its window** ([`layout`]): the previews stand in a
//!   row, all as high and together as wide as the section, so that each is
//!   all picture, with no bands around it; the section, as high as what it
//!   shows, sits in the middle of the room under the ring.
//! * **Optional.** The previews can give way to a line for each application
//!   (the button at the section's head), as the shell remembers
//!   (`~/.config/agent-window`).
//! * **Closing** asks the application to close, as its close button would;
//!   one that would rather ask the user first (unsaved work) is brought to
//!   the front a moment later, where its question shows
//!   (`Shell::check_closing`).

use gfx::{Align, Color, FillRule, Path, Rect};
use proto::display::WindowInfo;
use ui::window::Display;
use ui::{Font, Icon, Ui};

use crate::{Action, Model, apps};

/// How many previews the agent's window shows at once: those of the
/// applications the agent used last.
pub const PREVIEWS: usize = 2;
/// The most the section takes: its head, the previews at their tallest and
/// their names. The agent's window keeps this much room for it.
pub const MAX_HEIGHT: i32 = HEAD + PREVIEW_H + 4 + NAME_H;
/// Its parts' heights (a preview's at most).
const HEAD: i32 = 26;
const PREVIEW_H: i32 = 150;
const NAME_H: i32 = 16;
/// The space between two previews.
const GAP: i32 = 8;
/// The narrowest and the widest a preview is for its height (its width over
/// its height): a window of a shape beyond those shows in it with bands.
const SHAPES: (f32, f32) = (0.5, 2.5);
/// The rows of the list that shows in their place.
const ROW_H: i32 = 34;
const ROWS: usize = 4;
/// The previews' corners.
const RADIUS: f32 = 8.0;
/// What a preview shows where the application's window does not reach.
const BACKDROP: Color = Color::hex(0x101014);
/// Where the file the previews' choice is kept is, in the home `home` of
/// the account signed in: each account has its own.
pub fn config(home: &str) -> String {
    format!("{home}/.config/agent-window")
}

/// Whether the previews show, as kept in [`config`]: they do, unless it
/// says otherwise.
pub fn previews_from(config: &str) -> bool {
    !config.lines().any(|l| l.trim() == "previews=off")
}

/// What [`config`] keeps for `previews`.
pub fn config_for(previews: bool) -> String {
    format!("previews={}\n", if previews { "on" } else { "off" })
}

/// The windows previewed of `background` (oldest first): the most recent,
/// at most [`PREVIEWS`], the newest last.
fn previewed(background: &[WindowInfo]) -> &[WindowInfo] {
    &background[background.len().saturating_sub(PREVIEWS)..]
}

/// Where the previews of `windows` go within the section `r`: in a row
/// under its head, each of its window's shape, all as high, and together as
/// wide as the section; or, if that would make them higher than
/// [`PREVIEW_H`], that high, the row in the middle.
pub fn layout(r: Rect, windows: &[WindowInfo]) -> Vec<Rect> {
    let windows = &windows[..windows.len().min(PREVIEWS)];
    if windows.is_empty() {
        return Vec::new();
    }
    let shapes: Vec<f32> =
        windows.iter().map(|w| (w.width.max(1) as f32 / w.height.max(1) as f32).clamp(SHAPES.0, SHAPES.1)).collect();
    let gaps = GAP * (windows.len() as i32 - 1);
    let height = ((r.w - gaps).max(1) as f32 / shapes.iter().sum::<f32>()).min(PREVIEW_H as f32);
    let mut widths: Vec<i32> = shapes.iter().map(|s| ((s * height).round() as i32).max(1)).collect();
    if height < PREVIEW_H as f32 {
        // The last takes what rounding left over, for the row to end where
        // the section does.
        let used: i32 = widths.iter().sum::<i32>() + gaps;
        if let Some(last) = widths.last_mut() {
            *last = (*last + r.w - used).max(1);
        }
    }
    let used: i32 = widths.iter().sum::<i32>() + gaps;
    let (mut x, top, h) = (r.x + (r.w - used) / 2, r.y + HEAD, height.round() as i32);
    widths
        .into_iter()
        .map(|w| {
            let p = Rect::new(x, top, w, h);
            x += w + GAP;
            p
        })
        .collect()
}

/// How high the section is, `width` wide, for `background`: its head, and
/// the previews with their names, or the list.
pub fn height(width: i32, background: &[WindowInfo], previews: bool) -> i32 {
    if !previews {
        let more = if background.len() > ROWS { 18 } else { 0 };
        return HEAD + background.len().min(ROWS) as i32 * ROW_H + more;
    }
    let row = layout(Rect::new(0, 0, width, 0), previewed(background)).first().map_or(0, |p| p.h);
    HEAD + row + 4 + NAME_H
}

/// The agent's window's section of what works in the background.
#[derive(Default)]
pub struct Section {
    /// The mirror of each window previewed, by window (none if the window
    /// system would not make one: its name shows on a tile instead).
    mirrors: Vec<(u32, Option<u32>)>,
}

impl Section {
    /// Keeps a mirror for each window previewed (none while the previews
    /// are off), in the agent's window `window`, and destroys the others.
    pub fn sync(&mut self, display: &Display, window: u32, background: &[WindowInfo], previews: bool) {
        let wanted: &[WindowInfo] = if previews { previewed(background) } else { &[] };
        self.mirrors.retain(|&(source, mirror)| {
            let keep = wanted.iter().any(|w| w.id == source);
            if !keep && let Some(m) = mirror {
                let _ = display.destroy_subsurface(m);
            }
            keep
        });
        for w in wanted {
            if !self.mirrors.iter().any(|&(s, _)| s == w.id) {
                let mirror = display.create_mirror(window, w.id).ok().and_then(Result::ok);
                match mirror {
                    Some(_) => println!("the agent's window previews {} in the background", w.app_id),
                    None => println!("the window system made no preview of {} in the background", w.app_id),
                }
                self.mirrors.push((w.id, mirror));
            }
        }
    }

    /// The mirror of window `id`, if it has one.
    fn mirror(&self, id: u32) -> Option<u32> {
        self.mirrors.iter().find(|&&(s, _)| s == id).and_then(|&(_, m)| m)
    }

    /// Where the section shows a preview of `background` in `r` (of the
    /// window's), which the window's background is not to be painted under.
    pub fn holes(&self, m: &Model, background: &[WindowInfo], r: Rect) -> Vec<Rect> {
        if !m.previews {
            return Vec::new();
        }
        let shown = previewed(background);
        shown.iter().zip(layout(r, shown)).filter(|(w, _)| self.mirror(w.id).is_some()).map(|(_, p)| p).collect()
    }

    /// Draws the section of the windows `background` in `r` of the agent's
    /// window, whose background is `bg`.
    pub fn draw(&mut self, ui: &mut Ui, m: &mut Model, background: &[WindowInfo], r: Rect, bg: Color) {
        let th = ui.theme().clone();
        let n = background.len();
        let head = if n > PREVIEWS && m.previews {
            format!("In the background \u{00b7} {n}")
        } else {
            String::from("In the background")
        };
        ui.label(Rect::new(r.x + 2, r.y, r.w - 40, 22), &head, Font::Regular, 12.0, th.text_faint, Align::Left);
        let toggle = Rect::new(r.right() - 26, r.y - 2, 26, 26);
        let (icon, tip) = if m.previews { (Icon::List, "Show as a list") } else { (Icon::Monitor, "Show previews") };
        if ui.icon_button(toggle, icon, tip) {
            m.push(Action::SetPreviews(!m.previews));
        }
        if m.previews {
            self.draw_previews(ui, m, background, r, bg);
        } else {
            draw_rows(ui, m, background, r);
        }
    }

    /// The previews of the applications used last, with their names.
    fn draw_previews(&mut self, ui: &mut Ui, m: &mut Model, background: &[WindowInfo], r: Rect, bg: Color) {
        let th = ui.theme().clone();
        let shown: Vec<WindowInfo> = previewed(background).to_vec();
        for (w, p) in shown.iter().zip(layout(r, &shown)) {
            let name = app_name(m, w);
            let id = ui.id(&format!("preview-{}", w.id));
            let resp = ui.interact(id, p);
            match self.mirror(w.id) {
                Some(mirror) => {
                    ui.subsurface(mirror, p, BACKDROP);
                    // Its corners rounded over the picture, and a hairline.
                    let mut corners = Path::new();
                    corners.rect(p.x as f32, p.y as f32, p.w as f32, p.h as f32);
                    corners.rounded_rect(p.x as f32, p.y as f32, p.w as f32, p.h as f32, [RADIUS; 4]);
                    ui.canvas.fill_path(&corners, bg, FillRule::EvenOdd);
                }
                None => {
                    // No picture: its tile, as large as fits.
                    ui.canvas.fill_rounded_rect(p, RADIUS, BACKDROP);
                    if let Some(app) = m.app(&w.app_id) {
                        let s = (p.w.min(p.h) - 8).clamp(16, 48);
                        let tile = Rect::new(p.x + (p.w - s) / 2, p.y + (p.h - s) / 2, s, s);
                        apps::draw_tile(&mut ui.canvas, tile, &app.id, apps::icon_for(app));
                    }
                }
            }
            let edge = if resp.hovered { th.accent } else { Color::rgba(255, 255, 255, 34) };
            ui.canvas.stroke_rounded_rect(p, RADIUS, 1.0, edge);
            // Closing, at its corner, while the pointer is on the preview.
            let close = Rect::new(p.right() - 30, p.y + 6, 24, 24);
            if resp.hovered {
                ui.set_cursor(ui::Cursor::Hand);
                if !ui.hovered(close) {
                    ui.tooltip(id, p, &format!("Show {name}"));
                }
            }
            let mut closed = false;
            if resp.hovered || ui.hovered(close) {
                ui.canvas.fill_rounded_rect(close, 12.0, Color::rgba(0, 0, 0, 170));
                closed = ui.icon_button(close, Icon::Close, &format!("Close {name}"));
            }
            if closed {
                m.push(Action::CloseWindow(w.id));
            } else if resp.clicked {
                m.push(Action::Activate(w.id));
            }
            let label = Rect::new(p.x, p.bottom() + 4, p.w, NAME_H);
            let font = ui.ctx.font(Font::Regular);
            let text = ui.ctx.text.ellipsize(font, 12.0, &name, p.w as f32);
            ui.label(label, &text, Font::Regular, 12.0, th.text_dim, Align::Center);
        }
    }
}

/// The applications in the background as a list, the newest first: its
/// tile, its name, and buttons to show or close it.
fn draw_rows(ui: &mut Ui, m: &mut Model, background: &[WindowInfo], r: Rect) {
    let th = ui.theme().clone();
    let windows: Vec<WindowInfo> = background.iter().rev().take(ROWS).cloned().collect();
    let mut y = r.y + HEAD;
    for w in &windows {
        let row = Rect::new(r.x, y, r.w, ROW_H - 4);
        let name = app_name(m, w);
        if let Some(app) = m.app(&w.app_id) {
            apps::draw_tile(&mut ui.canvas, Rect::new(row.x + 2, row.y + 4, 22, 22), &app.id, apps::icon_for(app));
        }
        let font = ui.ctx.font(Font::Regular);
        let text = ui.ctx.text.ellipsize(font, 13.0, &name, (row.w - 140) as f32);
        ui.label(Rect::new(row.x + 32, row.y, row.w - 140, row.h), &text, Font::Regular, 13.0, th.text, Align::Left);
        if ui.icon_button(Rect::new(row.right() - 30, row.y, 30, row.h), Icon::Close, &format!("Close {name}")) {
            m.push(Action::CloseWindow(w.id));
        }
        if ui.button(Rect::new(row.right() - 100, row.y + 1, 64, row.h - 2), "Show") {
            m.push(Action::Activate(w.id));
        }
        y += ROW_H;
    }
    if background.len() > ROWS {
        let more = format!("and {} more", background.len() - ROWS);
        ui.label(Rect::new(r.x + 32, y, r.w - 32, 18), &more, Font::Regular, 12.0, th.text_faint, Align::Left);
    }
}

/// How window `w`'s application is called: its name, or its window's title.
fn app_name(m: &Model, w: &WindowInfo) -> String {
    m.app(&w.app_id).map_or_else(|| w.title.clone(), |a| a.name.clone())
}
