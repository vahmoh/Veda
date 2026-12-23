// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The About page: Veda's version, and the licences of the system's parts
//! as `/system/licences/README` lists them, with their texts.
//!
//! A click on a part, or Enter on the one Tab and Shift+Tab move to, opens
//! it: what it is and the files of its texts, of which a click, or the
//! arrow keys and Enter, show one (a part whose texts are one file opens on
//! it). A text scrolls with the arrow keys, Page Up and Down, Space, Home
//! and End. Esc, or the button at the top, goes back a step, and leaving
//! the page goes back to the list.

use core::ops::Range;

use apps_common::licences::{self, NOTICE, Part};
use files::Fs;
use proto::display::modifiers;
use proto::input::keys;
use ui::agent::{Value, json};
use ui::{Align, ButtonKind, Color, Cursor, Font, Icon, Rect, Ui};

use crate::{PAGE_MARGIN, Settings};

/// The most of a licence text the page reads (linux-firmware's WHENCE, the
/// longest, has some 470 KB).
const TEXT_LIMIT: usize = 4 << 20;

/// The most of a part's files the agent is told of.
const AGENT_FILES: usize = 40;

/// The scroll area of the list of parts, and that of a part's and a text's
/// views (which fit the window), so that the list keeps its own.
const LIST_SCROLL: &str = "content-a";
const TEXTS_SCROLL: &str = "content-a-texts";

/// The list of a part's files, and the scroll area of a text.
const FILES: &str = "licence-files";
const TEXT: &str = "licence-text";

/// What the page shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    /// The version, and the parts with their licences.
    Parts,
    /// Part `n`: what it is, and the files of its texts.
    Part(usize),
    /// A text of part `n`.
    Text(usize),
}

/// A licence text as the page shows it.
struct Text {
    path: String,
    body: String,
    /// The size of its letters, at which its lines fit `width` (as they
    /// were written, mostly 72 to 80 columns), and its lines, wrapped to it.
    size: f32,
    lines: Vec<Range<usize>>,
    width: i32,
    /// Not shown yet: it starts at its top, wherever the text before it was
    /// scrolled to.
    new: bool,
}

/// A part's row in the list: its name's lines, and its licence's beside
/// them.
struct Row {
    name: Vec<Range<usize>>,
    licence: Vec<Range<usize>>,
}

impl Row {
    /// How many lines high it is.
    fn lines(&self) -> i32 {
        self.name.len().max(self.licence.len()).max(1) as i32
    }
}

/// The columns of a licence text's lines that fit the page, at most: those
/// of the longest, up to 80; a longer line wraps.
fn columns(text: &str) -> usize {
    text.lines()
        .map(|l| l.trim_end().chars().map(|c| if c == '\t' { 8 } else { 1 }).sum::<usize>())
        .max()
        .unwrap_or(0)
        .clamp(40, 80)
}

/// `text`, cut short with an ellipsis to fit `width`.
fn fit(ui: &Ui, text: &str, font: Font, size: f32, width: i32) -> String {
    ui.ctx.text.ellipsize(ui.ctx.font(font), size, text, width as f32)
}

/// The files of a part's texts at `texts`: of a file, one, with no path; of
/// a directory, every file under it, by its path there.
fn texts_of(fs: &Fs, texts: &str) -> Vec<String> {
    if !fs.is_dir(texts) {
        return vec![String::new()];
    }
    let mut found = Vec::new();
    let mut dirs = vec![String::new()];
    while let Some(dir) = dirs.pop() {
        let at = if dir.is_empty() { texts.to_string() } else { files::path::join(texts, &dir) };
        let Ok(entries) = fs.read_dir(&at) else { continue };
        for entry in entries {
            let rel = if dir.is_empty() { entry.name } else { files::path::join(&dir, &entry.name) };
            if entry.is_dir {
                dirs.push(rel);
            } else {
                found.push(rel);
            }
        }
    }
    licences::ordered(found)
}

/// The button at the top of a view that belongs to another (a part's and a
/// text's, and the pages of [`crate::INNER`]), which goes back to `to`;
/// returns whether it was clicked.
pub(crate) fn back_button(ui: &mut Ui, r: Rect, to: &str) -> bool {
    let t = ui.theme().clone();
    let to = fit(ui, to, Font::Bold, t.font_size, r.w - 60);
    let w = ui.measure(&to, Font::Bold, t.font_size) as i32 + 54;
    ui.button_full(Rect::new(r.x - 12, r.y - 6, w, 34), Some(Icon::ChevronLeft), &to, ButtonKind::Ghost)
}

/// The About page.
pub struct AboutPage {
    /// The parts, read when the page is first shown.
    parts: Vec<Part>,
    view: View,
    /// The view the last frame showed: a part's files, shown anew, get the
    /// keyboard.
    last_view: View,
    /// The texts of the part open: their paths in its directory (one,
    /// empty, for a part whose texts are a file).
    files: Vec<String>,
    file_row: Option<usize>,
    text: Option<Text>,
    /// The part the keyboard is on in the list: the one last opened.
    cursor: Option<usize>,
    /// The list is to scroll to show the cursor's part.
    reveal: bool,
}

impl AboutPage {
    pub fn new() -> AboutPage {
        AboutPage {
            parts: Vec::new(),
            view: View::Parts,
            last_view: View::Parts,
            files: Vec::new(),
            file_row: None,
            text: None,
            cursor: None,
            reveal: false,
        }
    }

    /// Reads the parts the first time: as `/system/licences/README` lists
    /// them, or Veda's and its fonts' alone without it.
    fn read_parts(&mut self, fs: &Fs) {
        if !self.parts.is_empty() {
            return;
        }
        let text = fs.read_limited(licences::README, 1 << 20).unwrap_or_default();
        self.parts = licences::parse(&String::from_utf8_lossy(&text));
        if self.parts.is_empty() {
            println!("no {}: the licences of Veda and its fonts alone", licences::README);
            self.parts = licences::fallback();
        }
        println!("licences: {} parts", self.parts.len());
    }

    /// Opens part `i`: the list of its texts, or its text if it has one.
    fn open_part(&mut self, fs: &Fs, i: usize) {
        let Some(part) = self.parts.get(i) else { return };
        self.files = texts_of(fs, &part.texts);
        self.file_row = None;
        self.cursor = Some(i);
        println!("licences of {}: {} file(s) in {}", part.title(), self.files.len(), part.texts);
        if self.files.len() == 1 {
            self.open_text(fs, i, 0);
        } else {
            self.view = View::Part(i);
            self.text = None;
        }
    }

    /// Shows the text `file` of part `part`.
    fn open_text(&mut self, fs: &Fs, part: usize, file: usize) {
        let (Some(p), Some(rel)) = (self.parts.get(part), self.files.get(file)) else { return };
        let path = if rel.is_empty() { p.texts.clone() } else { files::path::join(&p.texts, rel) };
        let body = match fs.read_limited(&path, TEXT_LIMIT) {
            Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
            Err(e) => format!("{path} could not be read: {e}"),
        };
        println!("showing {path} ({} bytes)", body.len());
        self.text = Some(Text { path, body, size: 0.0, lines: Vec::new(), width: 0, new: true });
        self.view = View::Text(part);
    }

    /// Goes back a step: from a text to its part's files (if it has more
    /// than one), from a part to the list, which shows it.
    fn back(&mut self) {
        self.view = match self.view {
            View::Text(part) if self.files.len() > 1 => View::Part(part),
            View::Text(_) | View::Part(_) | View::Parts => View::Parts,
        };
        if !matches!(self.view, View::Text(_)) {
            self.text = None;
        }
        self.reveal = self.view == View::Parts;
    }

    /// The page is left: it shows the list when it is next shown.
    pub fn leave(&mut self) {
        self.view = View::Parts;
        self.text = None;
        self.reveal = false;
    }

    /// Whether the page has the arrow keys and Page Up and Down: a part's
    /// files and a text do, while the list leaves them to choose the page.
    pub fn uses_arrows(&self) -> bool {
        self.view != View::Parts
    }

    /// The scroll area the page is drawn in.
    pub fn scroll_id(&self) -> &'static str {
        if self.view == View::Parts { LIST_SCROLL } else { TEXTS_SCROLL }
    }

    /// Key `code`, pressed with `mods`: Esc goes back a step, and in the
    /// list Tab and Shift+Tab move between the parts and Enter opens one
    /// (not Space, which a text it opens on scrolls). A part's files and a
    /// text take their other keys as they are drawn.
    pub fn key(&mut self, fs: &Fs, code: u16, mods: u32) {
        let shift = mods & modifiers::SHIFT != 0;
        match (self.view, code) {
            (View::Part(_) | View::Text(_), keys::ESC) => self.back(),
            (View::Parts, keys::TAB) if mods & (modifiers::CTRL | modifiers::ALT) == 0 && !self.parts.is_empty() => {
                let last = self.parts.len() - 1;
                self.cursor = Some(match self.cursor {
                    None if shift => last,
                    None => 0,
                    Some(c) if shift => c.saturating_sub(1),
                    Some(c) => (c + 1).min(last),
                });
                self.reveal = true;
            }
            (View::Parts, keys::ENTER | keys::KPENTER) => {
                if let Some(i) = self.cursor {
                    self.open_part(fs, i);
                }
            }
            _ => {}
        }
    }

    /// Draws the page in `r`, of which `view` is on the screen, with the
    /// system's `version`; returns the height used.
    pub fn draw(&mut self, ui: &mut Ui, r: Rect, view: Rect, fs: &Fs, version: &str) -> i32 {
        self.read_parts(fs);
        if self.view != self.last_view {
            if let View::Part(_) = self.view {
                ui.focus_list(FILES);
            }
            self.last_view = self.view;
        }
        let shown = self.view;
        let used = match self.view {
            View::Parts => self.parts_view(ui, r, view, fs, version),
            View::Part(i) => self.part_view(ui, r, fs, i),
            View::Text(i) => self.text_view(ui, r, i),
        };
        // What a click opened shows from the next frame.
        if self.view != shown {
            ui.repaint();
        }
        used
    }

    /// The version, and the parts with their licences.
    fn parts_view(&mut self, ui: &mut Ui, r: Rect, view: Rect, fs: &Fs, version: &str) -> i32 {
        let t = ui.theme().clone();
        let mut y = r.y;
        // The Veda logo: the ring.
        ui::draw_logo(&mut ui.canvas, Rect::new(r.x, y + 4, 64, 64));
        ui.label(Rect::new(r.x + 88, y, r.w - 88, 40), "Veda", Font::Bold, t.title_size + 4.0, t.text, Align::Left);
        ui.label(
            Rect::new(r.x + 90, y + 40, r.w - 90, 22),
            &format!("{version} · microkernel edition"),
            Font::Regular,
            t.font_size,
            t.text_dim,
            Align::Left,
        );
        y += 92;
        let blurb = "Veda is an operating system written from scratch in Rust: a capability-based microkernel, with drivers, file systems, the window system and every application running as isolated user-space processes.";
        y += ui.paragraph(Rect::new(r.x, y, r.w, 80), blurb, t.font_size, t.text_dim) + 22;
        Settings::section_heading(ui, r.x, y, r.w, "Licences");
        ui.label(
            Rect::new(r.x + 140, y, r.w - 140, 24),
            "Choose one to read its texts",
            Font::Regular,
            t.small_size,
            t.text_faint,
            Align::Right,
        );
        y += 34;
        y += ui.paragraph(Rect::new(r.x, y, r.w, 90), NOTICE, t.font_size - 1.0, t.text_dim) + 14;
        // A part a row: its name and version, and beside them its licence,
        // each in as many lines as it needs, and an arrow at the end.
        let (x, w, line_h) = (r.x + 22, r.w - 44, 20);
        let name_w = (w / 3).clamp(140, 200);
        let licence_w = w - name_w - 24;
        let (bold, regular) = (ui.ctx.font(Font::Bold), ui.ctx.font(Font::Regular));
        let size = t.font_size - 1.0;
        let titles: Vec<String> = self.parts.iter().map(Part::title).collect();
        let rows: Vec<Row> = titles
            .iter()
            .zip(&self.parts)
            .map(|(title, p)| Row {
                name: ui.ctx.text.wrap(bold, t.font_size, title, (name_w - 12) as f32),
                licence: ui.ctx.text.wrap(regular, size, &p.licence, licence_w as f32),
            })
            .collect();
        let rows_h: i32 = rows.iter().map(|row| row.lines() * line_h + 8).sum();
        let card = Rect::new(r.x, y, r.w, rows_h + 20);
        ui.card(card);
        let mut open = None;
        let mut ry = card.y + 14;
        for (i, (title, row)) in titles.iter().zip(&rows).enumerate() {
            let (name, licence) = (&row.name, &row.licence);
            let h = row.lines() * line_h;
            let area = Rect::new(card.x + 8, ry - 4, card.w - 16, h + 8);
            let id = ui.id("licence-part") ^ ((i as u64 + 1) << 20);
            let resp = ui.interact(id, area);
            if resp.hovered {
                ui.set_cursor(Cursor::Hand);
                ui.canvas.fill_rounded_rect(area, t.radius, Color::rgba(255, 255, 255, 10));
            }
            if self.cursor == Some(i) {
                ui.canvas.stroke_rounded_rect(area, t.radius, 1.5, t.border_strong);
                // The list scrolls to show it, a little clear of the edges.
                if self.reveal {
                    let dy = if area.y < view.y + 16 {
                        area.y - view.y - 16
                    } else {
                        (area.bottom() - view.bottom() + 16).max(0)
                    };
                    if dy != 0 {
                        ui.scroll_by(LIST_SCROLL, dy);
                        ui.repaint();
                    }
                }
            }
            if resp.clicked {
                open = Some(i);
            }
            for (n, range) in name.iter().enumerate() {
                let line = Rect::new(x, ry + n as i32 * line_h, name_w - 12, line_h);
                ui.label(line, title[range.clone()].trim_end(), Font::Bold, t.font_size, t.text, Align::Left);
            }
            let part = &self.parts[i];
            for (n, range) in licence.iter().enumerate() {
                let line = Rect::new(x + name_w, ry + n as i32 * line_h, licence_w, line_h);
                ui.label(line, part.licence[range.clone()].trim_end(), Font::Regular, size, t.text_dim, Align::Left);
            }
            ui.icon(Rect::new(x + w - 16, area.y, 16, area.h), Icon::ChevronRight, 14.0, t.text_faint);
            ry += h + 8;
        }
        self.reveal = false;
        if let Some(i) = open {
            self.open_part(fs, i);
        }
        card.bottom() + 10 - r.y
    }

    /// Part `i`: what it is, and the files of its texts, which fill the rest
    /// of the window.
    fn part_view(&mut self, ui: &mut Ui, r: Rect, fs: &Fs, i: usize) -> i32 {
        let t = ui.theme().clone();
        let Some(part) = self.parts.get(i).cloned() else { return 0 };
        let back = back_button(ui, r, "About");
        let title = fit(ui, &part.title(), Font::Bold, t.title_size, r.w);
        let licence = fit(ui, &part.licence, Font::Regular, t.font_size, r.w);
        let mut y = Settings::page_header(ui, Rect::new(r.x, r.y + 44, r.w, r.h), &title, &licence);
        y += ui.paragraph(Rect::new(r.x, y, r.w, 72), &part.what, t.font_size - 1.0, t.text_dim) + 12;
        let place = fit(ui, &format!("Its texts are in {}:", part.texts), Font::Regular, t.small_size, r.w);
        ui.label(Rect::new(r.x, y, r.w, 20), &place, Font::Regular, t.small_size, t.text_faint, Align::Left);
        y += 28;
        let bottom = (r.y + r.h - 2 * PAGE_MARGIN).max(y + 120);
        let card = Rect::new(r.x, y, r.w, bottom - y);
        ui.card(card);
        let pressed = ui.input.pressed[0];
        let files = &self.files;
        let mut row = self.file_row;
        let resp = ui.list(card.inset(6, 6, 6, 6), FILES, files.len(), 34, &mut row, |ui, f, rr, state| {
            ui.row_background(rr, state);
            let name = fit(ui, &files[f], Font::Regular, t.font_size, rr.w - 52);
            ui.icon(Rect::new(rr.x + 12, rr.y, 18, rr.h), Icon::File, 16.0, t.text_dim);
            ui.label(
                Rect::new(rr.x + 40, rr.y, rr.w - 52, rr.h),
                &name,
                Font::Regular,
                t.font_size,
                t.text,
                Align::Left,
            );
        });
        self.file_row = row;
        // A click opens a file, as Enter does; the arrow keys only choose.
        if let Some(f) = resp.activated.or(resp.clicked.filter(|_| pressed)) {
            self.open_text(fs, i, f);
        } else if back {
            self.back();
        }
        bottom - r.y
    }

    /// The text open, of part `i`, which fills the rest of the window.
    fn text_view(&mut self, ui: &mut Ui, r: Rect, i: usize) -> i32 {
        let t = ui.theme().clone();
        let part = self.parts.get(i).map(Part::title).unwrap_or_default();
        // Back to the part's files, or to the list for its only text.
        let back = back_button(ui, r, if self.files.len() > 1 { part.as_str() } else { "About" });
        let Some(text) = self.text.as_mut() else { return 0 };
        let name = fit(ui, files::path::file_name(&text.path), Font::Bold, t.title_size, r.w);
        let place = fit(ui, &format!("{part} · {}", text.path), Font::Regular, t.font_size, r.w);
        let top = Settings::page_header(ui, Rect::new(r.x, r.y + 44, r.w, r.h), &name, &place);
        let bottom = (r.y + r.h - 2 * PAGE_MARGIN).max(top + 120);
        let panel = Rect::new(r.x, top, r.w, bottom - top);
        ui.canvas.fill_rounded_rect(panel, t.radius, Color::hex(0x151519));
        ui.canvas.stroke_rounded_rect(panel, t.radius, 1.0, t.border);
        let inner = panel.inset(1, 1, 1, 1);
        let font = ui.ctx.font(Font::Mono);
        // Wrapped once for the width, in letters at which its lines fit
        // (none smaller than 9 pixels), then drawn a screenful at a time.
        let width = inner.w - 30;
        if text.width != width {
            let line = "0".repeat(columns(&text.body));
            text.size = t.font_size - 1.0;
            while text.size > 9.0 && ui.ctx.text.measure(font, text.size, &line) > width as f32 {
                text.size -= 0.5;
            }
            text.lines = ui.ctx.text.wrap(font, text.size, &text.body, width as f32);
            text.width = width;
        }
        let metrics = ui.ctx.text.metrics(font, text.size);
        let line_h = metrics.line_height.ceil().max(1.0) as i32;
        if text.new {
            ui.scroll_by(TEXT, -i32::MAX / 2);
            text.new = false;
        }
        // Its keys: a line, a page, the start or the end.
        let page = (inner.h - 2 * line_h).max(line_h);
        for key in &ui.input.keys {
            let by = match key.code {
                keys::DOWN => line_h,
                keys::UP => -line_h,
                keys::PAGEDOWN | keys::SPACE => page,
                keys::PAGEUP => -page,
                keys::END => i32::MAX / 2,
                keys::HOME => -i32::MAX / 2,
                _ => continue,
            };
            ui.scroll_by(TEXT, by);
        }
        let content_h = text.lines.len() as i32 * line_h + 24;
        ui.scroll_area(inner, TEXT, content_h, |ui, offset| {
            let first = ((offset - 12).max(0) / line_h) as usize;
            let shown = (inner.h / line_h + 2) as usize;
            for (n, range) in text.lines.iter().enumerate().skip(first).take(shown) {
                let y = inner.y + 12 + n as i32 * line_h - offset;
                let line = text.body[range.clone()].trim_end();
                let baseline = (y as f32 + metrics.ascent).floor();
                ui.ctx.text.draw(&mut ui.canvas, font, text.size, (inner.x + 12) as f32, baseline, line, t.text_dim);
            }
        });
        if back {
            self.back();
        }
        bottom - r.y
    }

    // ---- the agent ---------------------------------------------------------

    /// The part called `name`: by its name, its title or its directory's
    /// name, or else the first whose name holds it.
    fn find_part(&self, name: &str) -> Option<usize> {
        let is = |s: &str| s.eq_ignore_ascii_case(name);
        self.parts
            .iter()
            .position(|p| is(&p.name) || is(&p.title()) || p.texts.rsplit('/').next().is_some_and(is))
            .or_else(|| {
                let name = name.to_lowercase();
                self.parts.iter().position(|p| p.name.to_lowercase().contains(&name))
            })
    }

    /// The parts, as the agent is told of them.
    fn parts_json(&self) -> Value {
        Value::Array(
            self.parts.iter().map(|p| json!({ "name": p.title(), "licence": p.licence, "what": p.what })).collect(),
        )
    }

    /// What the page shows, with the system's `version`.
    pub fn state(&self, version: &str) -> Value {
        let mut v = json!({
            "version": version,
            "edition": "microkernel edition",
            "licences": NOTICE,
            "parts": self.parts_json(),
        });
        if let View::Part(p) | View::Text(p) = self.view
            && let Some(part) = self.parts.get(p)
        {
            v["part"] = json!(part.title());
        }
        if let (View::Text(_), Some(text)) = (self.view, &self.text) {
            v["text"] = json!(text.path);
        }
        v
    }

    /// Shows the parts with their licences, or the texts of the part named
    /// `part`, as a click on it does; says what it shows.
    pub fn show_licences(&mut self, fs: &Fs, part: Option<&str>) -> Result<Value, String> {
        self.read_parts(fs);
        let mut v = json!({ "licences": NOTICE, "parts": self.parts_json() });
        let Some(name) = part.map(str::trim).filter(|n| !n.is_empty()) else {
            self.leave();
            return Ok(v);
        };
        let Some(i) = self.find_part(name) else {
            let names: Vec<&str> = self.parts.iter().map(|p| p.name.as_str()).collect();
            return Err(format!("there is no part called {name}: the parts are {}", names.join(", ")));
        };
        self.open_part(fs, i);
        let part = &self.parts[i];
        v["part"] = json!({ "name": part.title(), "licence": part.licence, "what": part.what, "texts": part.texts });
        v["files"] = json!(self.files.iter().take(AGENT_FILES).collect::<Vec<_>>());
        if self.files.len() > AGENT_FILES {
            v["more_files"] = json!(self.files.len() - AGENT_FILES);
        }
        Ok(v)
    }
}
