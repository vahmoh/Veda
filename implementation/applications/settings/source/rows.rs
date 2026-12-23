// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The rows that the Agent page and the pages come to from it are made of:
//! what a setting is, a line or two under it that say more, and its control
//! beside them (under them, where the window is too narrow for both).
//!
//! Two kinds of row are controls themselves: one leads to another page
//! ([`End::Page`]), and one folds away what few people need, saying what
//! that is while it is folded ([`End::Fold`]).

use ui::{Align, Color, Cursor, Font, Icon, Rect, Ui};

use crate::graphics::wrapped_height;

/// The space at both sides of a card's rows.
pub const SIDE: i32 = 22;
/// The height of a row's control.
pub const CONTROL_H: i32 = 34;
/// The space between two cards.
pub const GAP: i32 = 16;
/// Where the words of a row begin after its icon.
pub const WORDS: i32 = SIDE + 40;
/// The space above and below a row's words, and between them and the
/// control.
const PAD: i32 = 13;
const BESIDE: i32 = 18;
/// The least width for the lines under a title: with less, the control goes
/// under them.
const LEAST_WORDS: i32 = 200;
const TITLE_H: i32 = 22;
const BAR_H: i32 = 16;
const CHEVRON: i32 = 16;

/// What is at the end of a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// A control this wide, which the page draws in the place [`card`] gives
    /// it (0: none).
    Control(i32),
    /// The row leads to another page: a click anywhere on it does.
    Page,
    /// The row folds what comes after it away, or unfolds it (`true`: it is
    /// unfolded).
    Fold(bool),
}

/// What a row says of a setting.
#[derive(Debug, Clone, Copy)]
pub struct Row<'a> {
    pub icon: Option<Icon>,
    pub title: &'a str,
    /// A word or two beside the title, in this colour.
    pub pill: Option<(&'a str, Color)>,
    /// What the setting means or how it stands, and the small print under
    /// that: each in as many lines as it needs, and none where it is empty.
    pub about: &'a str,
    pub detail: &'a str,
    /// `about` says that something is missing, for the user to see to.
    pub attention: bool,
    /// How much of what the row is about has been fetched (0 to 1).
    pub progress: Option<f32>,
    pub end: End,
}

impl Default for Row<'_> {
    fn default() -> Self {
        Row {
            icon: None,
            title: "",
            pill: None,
            about: "",
            detail: "",
            attention: false,
            progress: None,
            end: End::Control(0),
        }
    }
}

/// Where a row's parts go in a card of some width.
struct Layout {
    words_x: i32,
    words_w: i32,
    about_h: i32,
    detail_h: i32,
    /// The height of all it says.
    words_h: i32,
    /// The control goes under the words, not beside them.
    under: bool,
}

impl Row<'_> {
    /// The width of its control, or of the arrow that stands for one.
    fn end_w(&self) -> i32 {
        match self.end {
            End::Control(w) => w,
            End::Page | End::Fold(_) => CHEVRON,
        }
    }

    fn layout(&self, ui: &Ui, w: i32) -> Layout {
        let t = ui.theme();
        let words_x = if self.icon.is_some() { WORDS } else { SIDE };
        let all = w - words_x - SIDE;
        let end_w = self.end_w();
        let beside = if end_w > 0 { all - end_w - BESIDE } else { all };
        let title_w = ui.measure(self.title, Font::Regular, t.font_size) as i32 + 4;
        let needs =
            if self.about.is_empty() && self.detail.is_empty() { title_w } else { title_w.max(LEAST_WORDS.min(all)) };
        let under = matches!(self.end, End::Control(1..)) && beside < needs;
        let words_w = if under { all } else { beside };
        let lines =
            |text: &str, size: f32| if text.is_empty() { 0 } else { wrapped_height(ui, text, size, words_w) + 3 };
        let about_h = lines(self.about, t.font_size - 1.0);
        let detail_h = lines(self.detail, t.small_size);
        let bar_h = if self.progress.is_some() { BAR_H } else { 0 };
        Layout { words_x, words_w, about_h, detail_h, words_h: TITLE_H + about_h + bar_h + detail_h, under }
    }

    /// Its height in a card `w` wide.
    pub fn height(&self, ui: &Ui, w: i32) -> i32 {
        let l = self.layout(ui, w);
        let control_h = if self.end_w() > 0 { CONTROL_H } else { 0 };
        2 * PAD + if l.under { l.words_h + 10 + control_h } else { l.words_h.max(control_h) }
    }

    /// Draws it in `r`, as high as [`Row::height`] has it. Returns the place
    /// of its control, and whether the row itself was clicked.
    pub fn draw(&self, ui: &mut Ui, r: Rect) -> (Rect, bool) {
        let t = ui.theme().clone();
        let l = self.layout(ui, r.w);
        let mut clicked = false;
        if !matches!(self.end, End::Control(_)) {
            let resp = ui.interact(ui.id(self.title) ^ 0x2064, r);
            if resp.hovered {
                ui.set_cursor(Cursor::Hand);
                ui.canvas.fill_rounded_rect(r.inset(5, 5, 5, 5), t.radius, Color::rgba(255, 255, 255, 10));
            }
            clicked = resp.clicked;
        }
        // The words are in the middle of a row that its control makes higher.
        let spare = r.h - 2 * PAD - l.words_h - if l.under { 10 + CONTROL_H } else { 0 };
        let mut y = r.y + PAD + spare / 2;
        let x = r.x + l.words_x;
        if let Some(icon) = self.icon {
            ui.icon(Rect::new(r.x + SIDE, r.y, 22, r.h), icon, 20.0, t.accent);
        }
        ui.label(Rect::new(x, y, l.words_w, TITLE_H), self.title, Font::Regular, t.font_size, t.text, Align::Left);
        if let Some((words, colour)) = self.pill {
            let title_w = ui.measure(self.title, Font::Regular, t.font_size) as i32;
            pill(ui, x + title_w + 10, y + 1, words, colour);
        }
        y += TITLE_H;
        if !self.about.is_empty() {
            let colour = if self.attention { t.warning } else { t.text_dim };
            ui.paragraph(Rect::new(x, y + 1, l.words_w, l.about_h), self.about, t.font_size - 1.0, colour);
            y += l.about_h;
        }
        if let Some(done) = self.progress {
            ui.progress(Rect::new(x, y + 6, l.words_w.min(380), 6), done);
            y += BAR_H;
        }
        if !self.detail.is_empty() {
            ui.paragraph(Rect::new(x, y + 1, l.words_w, l.detail_h), self.detail, t.small_size, t.text_faint);
            y += l.detail_h;
        }
        let end_w = self.end_w();
        let place = if l.under {
            Rect::new(x, y + 10, end_w, CONTROL_H)
        } else {
            Rect::new(r.right() - SIDE - end_w, r.y + (r.h - CONTROL_H) / 2, end_w, CONTROL_H)
        };
        let arrow = match self.end {
            End::Control(_) => None,
            End::Page => Some(Icon::ChevronRight),
            End::Fold(true) => Some(Icon::ChevronUp),
            End::Fold(false) => Some(Icon::ChevronDown),
        };
        if let Some(arrow) = arrow {
            ui.icon(place, arrow, CHEVRON as f32, t.text_dim);
        }
        (place, clicked)
    }
}

/// A card of rows, drawn.
pub struct Card {
    /// The place of each row's control.
    pub places: Vec<Rect>,
    /// The row that was clicked, of those that are controls themselves.
    pub clicked: Option<usize>,
    /// The y below the card.
    pub bottom: i32,
}

/// Draws a card of `rows` at (`x`, `y`), `w` wide, with a line between each
/// two. The page draws their controls, in the places returned.
pub fn card(ui: &mut Ui, x: i32, y: i32, w: i32, rows: &[Row]) -> Card {
    let heights: Vec<i32> = rows.iter().map(|row| row.height(ui, w)).collect();
    let mut out = Card { places: Vec::new(), clicked: None, bottom: y + heights.iter().sum::<i32>() };
    ui.card(Rect::new(x, y, w, out.bottom - y));
    let mut ry = y;
    for (i, (row, h)) in rows.iter().zip(heights).enumerate() {
        if i > 0 {
            ui.separator(x + SIDE, ry, w - 2 * SIDE);
        }
        let (place, clicked) = row.draw(ui, Rect::new(x, ry, w, h));
        out.places.push(place);
        if clicked {
            out.clicked = Some(i);
        }
        ry += h;
    }
    out
}

/// A page's title, with what the page says of itself under it in as many
/// lines as that needs, beside `side` pixels kept free at the title's right;
/// returns the y below them.
pub fn header(ui: &mut Ui, r: Rect, title: &str, summary: &str, side: i32) -> i32 {
    let t = ui.theme().clone();
    ui.label(Rect::new(r.x, r.y, r.w - side, 36), title, Font::Bold, t.title_size, t.text, Align::Left);
    let h = wrapped_height(ui, summary, t.font_size, r.w).max(17);
    ui.paragraph(Rect::new(r.x, r.y + 40, r.w, h), summary, t.font_size, t.text_dim);
    r.y + 61 + h
}

/// The title of a group of cards, from `y`, and under it what holds for all
/// of them (nothing where `about` is empty); returns the y below.
pub fn heading(ui: &mut Ui, r: Rect, y: i32, title: &str, about: &str) -> i32 {
    crate::Settings::section_heading(ui, r.x, y, r.w, title);
    if about.is_empty() {
        return y + 34;
    }
    let t = ui.theme().clone();
    let size = t.font_size - 1.0;
    let h = wrapped_height(ui, about, size, r.w);
    ui.paragraph(Rect::new(r.x, y + 26, r.w, h), about, size, t.text_dim);
    y + 26 + h + 12
}

/// A line that says what is wrong, from `y`; returns the y below it.
pub fn problem(ui: &mut Ui, r: Rect, y: i32, words: &str) -> i32 {
    let t = ui.theme().clone();
    let size = t.font_size - 0.5;
    let h = wrapped_height(ui, words, size, r.w - 30).max(21);
    ui.icon(Rect::new(r.x, y, 20, 24), Icon::Warning, 16.0, t.warning);
    ui.paragraph(Rect::new(r.x + 30, y + 3, r.w - 30, h), words, size, t.text);
    y + h + 3 + GAP
}

/// Words in place of a control that is not offered now: why not.
pub fn instead(ui: &mut Ui, place: Rect, words: &str) {
    let t = ui.theme().clone();
    let h = wrapped_height(ui, words, t.small_size, place.w);
    let y = place.y + (place.h - h) / 2;
    ui.paragraph(Rect::new(place.x, y, place.w, h), words, t.small_size, t.text_faint);
}

/// A word or two on a rounded ground of `colour`, at (`x`, `y`).
fn pill(ui: &mut Ui, x: i32, y: i32, text: &str, colour: Color) {
    let size = ui.theme().small_size - 0.5;
    let r = Rect::new(x, y, ui.measure(text, Font::Bold, size) as i32 + 18, 20);
    ui.canvas.fill_rounded_rect(r, 10.0, colour.fade(0.2));
    ui.label(r, text, Font::Bold, size, colour, Align::Center);
}
