// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The Screensaver page: which screensaver shows while the computer is left
//! alone (or a different one each time), how long the screen waits without
//! input before it starts, whether the time shows over it, and a preview,
//! through the screensaver service (`proto::screensaver`), which keeps the
//! choice where no other program can change it.
//!
//! The screensavers are drawn here as they are on the screen, small
//! (`screensaver_core`): the one chosen moves in the page's preview, and
//! each in the gallery stops at a moment that shows it well, but for the
//! one under the pointer, which moves. Only the tiles scrolled into view
//! are drawn, and only while the page is shown does anything move. The
//! service answers on a thread of its own ([`SaverLink`]), so that the page
//! never waits on it.

use gfx::{Bitmap, Canvas};
use proto::screensaver::{AFTER_CHOICES_S, LinkError, SHUFFLE, SaverChoice, SaverLink, SaverReply};
use screensaver_core::{KINDS, Saver};
use ui::{Align, ButtonKind, Color, Cursor, Font, Icon, Rect, Ui};

/// The times the screensaver may start after, as the page names them, in
/// the order of [`AFTER_CHOICES_S`].
const AFTER_LABELS: [&str; AFTER_CHOICES_S.len()] =
    ["Never", "1 minute", "2 minutes", "5 minutes", "10 minutes", "15 minutes", "30 minutes"];

/// How often the screensavers on the page move: a gentler pace than the
/// screen's, as they are small.
const FRAME_NS: u64 = 50_000_000;
/// How long shuffle's preview shows each screensaver.
const SHUFFLE_EACH_NS: u64 = 6_000_000_000;

/// The moment each screensaver's tile shows it at (seconds after it
/// started): Halo as the ring, the others well under way.
fn still_moment(id: &str) -> f64 {
    match id {
        "halo" => 26.0,
        "ribbons" => 14.0,
        _ => 9.0,
    }
}

/// A screensaver drawn into a picture of its own, for a place on the page.
struct Moving {
    id: &'static str,
    saver: Box<dyn Saver>,
    picture: Bitmap,
}

impl Moving {
    fn new(id: &'static str, w: i32, h: i32) -> Option<Moving> {
        let saver = screensaver_core::make(id, w, h, 7)?;
        Some(Moving { id, saver, picture: Bitmap::new(w, h) })
    }

    fn fits(&self, id: &str, w: i32, h: i32) -> bool {
        self.id == id && (self.picture.width, self.picture.height) == (w, h)
    }

    /// Draws it as it is `t` seconds after it started.
    fn frame(&mut self, t: f64) -> &Bitmap {
        self.saver.draw(&mut Canvas::for_bitmap(&mut self.picture), t);
        &self.picture
    }
}

/// The Screensaver page.
pub struct ScreensaverPage {
    link: Option<SaverLink>,
    /// What the service said is chosen (`None` until it answers), and the
    /// choice on its way to it.
    choice: Option<Result<SaverChoice, LinkError>>,
    choosing: Option<SaverChoice>,
    /// Why the last change, or the last preview, was not made.
    refused: Option<String>,
    /// A preview asked for, until the service answers.
    previewing: bool,
    /// When the page was shown: the screensavers on it move from then.
    since: u64,
    /// The preview, the tile under the pointer, and each tile's still
    /// picture (by its place in [`KINDS`]).
    preview: Option<Moving>,
    hovered: Option<Moving>,
    stills: Vec<Option<Bitmap>>,
}

impl ScreensaverPage {
    pub fn new() -> ScreensaverPage {
        let link = SaverLink::start();
        if let Some(l) = &link {
            l.request_choice();
        }
        ScreensaverPage {
            link,
            choice: None,
            choosing: None,
            refused: None,
            previewing: false,
            since: runtime::time::now_ns(),
            preview: None,
            hovered: None,
            stills: (0..KINDS.len()).map(|_| None).collect(),
        }
    }

    /// Signalled when the service has answered.
    pub fn wait_handle(&self) -> Option<abi::RawHandle> {
        self.link.as_ref().map(SaverLink::event_handle)
    }

    /// Takes the service's answers.
    pub fn poll(&mut self) {
        let Some(link) = &self.link else { return };
        for reply in link.take() {
            match reply {
                SaverReply::Choice(c) => self.choice = Some(c),
                SaverReply::Chosen(result) => {
                    self.choosing = None;
                    match result {
                        Ok(c) => self.choice = Some(Ok(c)),
                        Err(e) => self.refused = Some(e.to_string()),
                    }
                }
                SaverReply::Previewed(result) => {
                    self.previewing = false;
                    if let Err(e) = result {
                        self.refused = Some(e.to_string());
                    }
                }
            }
        }
    }

    /// The page is shown again: the screensavers on it start over, and
    /// what the service has chosen is asked again.
    pub fn shown(&mut self) {
        self.since = runtime::time::now_ns();
        if let Some(l) = &self.link {
            l.request_choice();
        }
    }

    /// The page is left: the pictures go (they are made again as it is
    /// shown).
    pub fn leave(&mut self) {
        self.preview = None;
        self.hovered = None;
    }

    /// Chooses `c`, which shows as chosen while the service takes it.
    fn choose(&mut self, c: SaverChoice) {
        let Some(link) = &self.link else { return };
        println!(
            "screensaver: choosing {}, after {} s, {}",
            c.saver,
            c.after_s,
            if c.clock { "with the time" } else { "without the time" }
        );
        link.choose(c.clone());
        self.choosing = Some(c);
        self.refused = None;
    }

    /// Shows screensaver `saver` now, until input comes.
    fn preview(&mut self, saver: &str) {
        let Some(link) = &self.link else { return };
        println!("screensaver: previewing {saver}");
        link.preview(saver);
        self.previewing = true;
        self.refused = None;
    }

    /// Draws the page in `r` (`view` the part of it on the screen); returns
    /// the height used.
    pub fn draw(&mut self, ui: &mut Ui, r: Rect, view: Rect) -> i32 {
        let t = ui.theme().clone();
        let mut y = crate::Settings::page_header(
            ui,
            r,
            "Screensaver",
            "What the screen shows while you are away from the computer.",
        );
        let chosen = match (&self.choosing, &self.choice) {
            (Some(c), _) | (None, Some(Ok(c))) => c.clone(),
            (None, None) => {
                let wait = "Asking the screensaver\u{2026}";
                ui.label(Rect::new(r.x, y, r.w, 24), wait, Font::Regular, t.font_size, t.text_dim, Align::Left);
                return y + 40 - r.y;
            }
            (None, Some(Err(e))) => {
                let e = e.to_string();
                ui.icon(Rect::new(r.x, y, 20, 24), Icon::Warning, 16.0, t.warning);
                ui.label(Rect::new(r.x + 30, y, r.w - 30, 24), &e, Font::Regular, t.font_size, t.text_dim, Align::Left);
                if ui.button(Rect::new(r.x, y + 40, 120, 34), "Try again")
                    && let Some(l) = &self.link
                {
                    self.choice = None;
                    l.request_choice();
                }
                return y + 90 - r.y;
            }
        };
        let now = ui.now();
        let seconds = now.saturating_sub(self.since) as f64 / 1e9;

        y = self.draw_card(ui, r, y, &chosen, seconds);
        y += 28;
        crate::Settings::section_heading(ui, r.x, y, r.w, "Choose a screensaver");
        y += 36;
        y += self.gallery(ui, r, y, view, &chosen, seconds);
        y += 12;
        crate::Settings::section_heading(ui, r.x, y, r.w, "Start after");
        y += 36;
        y = self.draw_after(ui, r, y, &chosen);
        y = self.draw_clock(ui, r, y, &chosen);

        if let Some(e) = &self.refused {
            ui.icon(Rect::new(r.x, y, 20, 24), Icon::Warning, 16.0, t.warning);
            let used = ui.paragraph(Rect::new(r.x + 30, y + 3, r.w - 30, 48), e, t.font_size - 0.5, t.text);
            y += used.max(24) + 12;
        }
        ui.icon(Rect::new(r.x, y, 20, 24), Icon::Info, 16.0, t.text_faint);
        let used = ui.paragraph(
            Rect::new(r.x + 30, y + 3, r.w - 30, 66),
            "The screensaver doesn't start while a video, a slideshow or a game plays in view. A key, a click or \
             moving the pointer ends it, and goes no further. If the screen locked meanwhile, the lock screen asks \
             for the password then.",
            t.font_size - 1.0,
            t.text_dim,
        );
        // The screensavers move while the page is shown.
        ui.repaint_at(now + FRAME_NS);
        y + used.max(24) + 24 - r.y
    }

    /// The card: the chosen screensaver moving on a small screen, its name
    /// and what it shows, the preview's button and when it starts; returns
    /// the y below it.
    fn draw_card(&mut self, ui: &mut Ui, r: Rect, y: i32, chosen: &SaverChoice, seconds: f64) -> i32 {
        let t = ui.theme().clone();
        let screen_w = (r.w * 45 / 100).clamp(170, 300);
        let screen_h = screen_w * 10 / 16;
        let card = Rect::new(r.x, y, r.w, (screen_h + 36).max(204));
        ui.card(card);
        let screen = Rect::new(card.x + 18, card.y + (card.h - screen_h) / 2, screen_w, screen_h);
        // Shuffle shows each in turn.
        let id = if chosen.saver == SHUFFLE {
            let n = (seconds * 1e9 / SHUFFLE_EACH_NS as f64) as usize;
            KINDS[n % KINDS.len()].id
        } else {
            screensaver_core::kind(&chosen.saver).map_or(KINDS[0].id, |k| k.id)
        };
        if !self.preview.as_ref().is_some_and(|m| m.fits(id, screen.w, screen.h)) {
            self.preview = Moving::new(id, screen.w, screen.h);
        }
        if let Some(m) = &mut self.preview {
            let picture = m.frame(seconds);
            ui.canvas.draw_bitmap(picture, screen.x, screen.y, 255);
            if chosen.clock {
                small_clock(ui, screen);
            }
        }
        crate::mask_corners(ui, screen, 8.0, t.surface);
        ui.canvas.stroke_rounded_rect(screen.inflate(1), 9.0, 1.0, t.border_strong);

        let tx = screen.right() + 24;
        let tw = card.right() - tx - 18;
        ui.label(
            Rect::new(tx, card.y + 22, tw, 18),
            "Screensaver",
            Font::Regular,
            t.small_size,
            t.text_faint,
            Align::Left,
        );
        let (name, about) = if chosen.saver == SHUFFLE {
            ("Shuffle", "A different one each time")
        } else {
            screensaver_core::kind(&chosen.saver).map_or(("Unknown", ""), |k| (k.name, k.about))
        };
        ui.label(Rect::new(tx, card.y + 42, tw, 30), name, Font::Bold, t.heading_size + 2.0, t.text, Align::Left);
        let used = ui.paragraph(Rect::new(tx, card.y + 76, tw, 40), about, t.font_size - 1.0, t.text_dim);
        let when = match chosen.after_s {
            0 => "Doesn't start by itself".to_string(),
            60 => "Starts after 1 minute without input".to_string(),
            s => format!("Starts after {} minutes without input", s / 60),
        };
        ui.label(
            Rect::new(tx, card.y + 82 + used, tw, 20),
            &when,
            Font::Regular,
            t.small_size,
            t.text_faint,
            Align::Left,
        );
        let button = Rect::new(tx, card.bottom() - 18 - 36, 126, 36);
        let label = if self.previewing { "Starting\u{2026}" } else { "Preview" };
        if ui.button_full(button, Some(Icon::Play), label, ButtonKind::Primary) && !self.previewing {
            let saver = chosen.saver.clone();
            self.preview(&saver);
        }
        card.bottom()
    }

    /// The gallery of screensavers, and shuffle's tile after them, from
    /// `y`; returns its height. Only the tiles within `view` are drawn.
    fn gallery(&mut self, ui: &mut Ui, r: Rect, y: i32, view: Rect, chosen: &SaverChoice, seconds: f64) -> i32 {
        let t = ui.theme().clone();
        let gap = 16;
        let cols = ((r.w + gap) / (150 + gap)).max(2);
        let tile_w = (r.w - gap * (cols - 1)) / cols;
        let thumb_h = tile_w * 10 / 16;
        let tile_h = thumb_h + 32;
        let count = KINDS.len() + 1;
        let mut hovered_any = false;
        let tiles = KINDS.iter().map(|k| (k.id, k.name)).chain([(SHUFFLE, "Shuffle")]);
        for (i, (id, name)) in tiles.enumerate() {
            let (col, row) = (i as i32 % cols, i as i32 / cols);
            let tile = Rect::new(r.x + col * (tile_w + gap), y + row * (tile_h + gap), tile_w, tile_h);
            if !tile.inflate(8).intersects(&view) {
                continue;
            }
            let thumb = Rect::new(tile.x, tile.y, tile.w, thumb_h);
            let resp = ui.interact(ui.id(id) ^ 0x5A7E, tile);
            let current = chosen.saver == id;
            if resp.hovered {
                ui.set_cursor(Cursor::Hand);
                hovered_any = true;
            }
            let lift = if resp.hovered && !current { -2 } else { 0 };
            let thumb = thumb.translate(0, lift);
            ui.canvas.draw_shadow(
                thumb.translate(0, 3),
                8,
                10,
                Color::rgba(0, 0, 0, if resp.hovered { 120 } else { 70 }),
            );
            if id == SHUFFLE {
                self.draw_shuffle(ui, thumb);
            } else if resp.hovered {
                // The one under the pointer moves.
                if !self.hovered.as_ref().is_some_and(|m| m.fits(id, thumb.w, thumb.h)) {
                    self.hovered = Moving::new(id, thumb.w, thumb.h);
                }
                if let Some(m) = &mut self.hovered {
                    let picture = m.frame(still_moment(id) + seconds);
                    ui.canvas.draw_bitmap(picture, thumb.x, thumb.y, 255);
                }
            } else if let Some(b) = self.still(i, thumb.w, thumb.h) {
                ui.canvas.draw_bitmap(b, thumb.x, thumb.y, 255);
            }
            crate::mask_corners(ui, thumb, 8.0, t.bg);
            if current {
                ui.canvas.stroke_rounded_rect(thumb.inflate(3), 11.0, 2.5, t.accent);
                let c = (thumb.right() - 16, thumb.y + 16);
                ui.canvas.fill_circle(c.0 as f32, c.1 as f32, 11.0, t.accent);
                ui.icon(Rect::new(c.0 - 9, c.1 - 9, 18, 18), Icon::Check, 13.0, Color::WHITE);
            } else if resp.hovered {
                ui.canvas.stroke_rounded_rect(thumb, 8.0, 1.0, Color::rgba(255, 255, 255, 60));
            }
            let (font, colour) = if current { (Font::Bold, t.text) } else { (Font::Regular, t.text_dim) };
            ui.label(
                Rect::new(tile.x + 2, thumb.bottom() + 8 - lift, tile.w - 4, 20),
                name,
                font,
                t.font_size - 1.0,
                colour,
                Align::Left,
            );
            if resp.clicked && !current && self.choosing.is_none() {
                let mut c = chosen.clone();
                c.saver = id.into();
                self.choose(c);
            }
        }
        if !hovered_any {
            self.hovered = None;
        }
        let rows = (count as i32 + cols - 1) / cols;
        rows * (tile_h + gap)
    }

    /// Screensaver `i`'s still picture at `w` x `h`, made the first time.
    fn still(&mut self, i: usize, w: i32, h: i32) -> Option<&Bitmap> {
        let slot = self.stills.get_mut(i)?;
        if slot.as_ref().is_none_or(|b| (b.width, b.height) != (w, h)) {
            let mut m = Moving::new(KINDS[i].id, w, h)?;
            m.frame(still_moment(KINDS[i].id));
            *slot = Some(m.picture);
        }
        slot.as_ref()
    }

    /// Shuffle's tile: four of the screensavers, and its sign over them.
    fn draw_shuffle(&mut self, ui: &mut Ui, r: Rect) {
        let (hw, hh) = (r.w / 2, r.h / 2);
        for (k, (dx, dy)) in [(0, 0), (1, 0), (0, 1), (1, 1)].into_iter().enumerate() {
            let cell = Rect::new(
                r.x + dx * hw,
                r.y + dy * hh,
                if dx == 0 { hw } else { r.w - hw },
                if dy == 0 { hh } else { r.h - hh },
            );
            if let Some(b) = self.still(k, cell.w, cell.h) {
                ui.canvas.draw_bitmap(b, cell.x, cell.y, 255);
            }
        }
        ui.canvas.fill_rect(r, Color::rgba(10, 12, 24, 120));
        let badge = r.centered(44, 44);
        ui.canvas.fill_circle(badge.x as f32 + 22.0, badge.y as f32 + 22.0, 22.0, Color::rgba(0, 0, 0, 110));
        ui.icon(badge, Icon::Shuffle, 22.0, Color::WHITE);
    }

    /// The times the screensaver may start after, from `y`; returns the y
    /// below them.
    fn draw_after(&mut self, ui: &mut Ui, r: Rect, mut y: i32, chosen: &SaverChoice) -> i32 {
        let t = ui.theme().clone();
        let mut x = r.x;
        for (seconds, label) in AFTER_CHOICES_S.into_iter().zip(AFTER_LABELS) {
            let w = ui.measure(label, Font::Bold, t.font_size) as i32 + 32;
            if x > r.x && x + w > r.right() {
                x = r.x;
                y += 44;
            }
            let kind = if seconds == chosen.after_s { ButtonKind::Primary } else { ButtonKind::Secondary };
            if ui.button_full(Rect::new(x, y, w, 36), None, label, kind)
                && seconds != chosen.after_s
                && self.choosing.is_none()
            {
                let mut c = chosen.clone();
                c.after_s = seconds;
                self.choose(c);
            }
            x += w + 8;
        }
        y + 56
    }

    /// The switch that shows the time over the screensaver, in a card of
    /// its own, from `y`; returns the y below it.
    fn draw_clock(&mut self, ui: &mut Ui, r: Rect, y: i32, chosen: &SaverChoice) -> i32 {
        let t = ui.theme().clone();
        let card = Rect::new(r.x, y, r.w, 72);
        ui.card(card);
        ui.icon(Rect::new(card.x + 20, card.y, 24, card.h), Icon::Clock, 20.0, t.accent_hover);
        let tx = card.x + 58;
        let tw = card.w - 58 - 90;
        ui.label(Rect::new(tx, card.y + 15, tw, 22), "Show the time", Font::Bold, t.font_size, t.text, Align::Left);
        ui.label(
            Rect::new(tx, card.y + 38, tw, 20),
            "The time and the date over the screensaver, moving a little each minute.",
            Font::Regular,
            t.small_size,
            t.text_dim,
            Align::Left,
        );
        let mut on = chosen.clock;
        if ui.toggle(Rect::new(card.right() - 22 - 44, card.y + 25, 44, 22), "settings-saver-clock", &mut on)
            && self.choosing.is_none()
        {
            let mut c = chosen.clone();
            c.clock = on;
            self.choose(c);
        }
        card.bottom() + 20
    }
}

/// The time over the small screen, as the screensaver shows it.
fn small_clock(ui: &mut Ui, screen: Rect) {
    let now = runtime::time::DateTime::now();
    let minute = runtime::time::unix_time_ns() / 60_000_000_000;
    let (x, y) = screensaver_core::clock::place(screen.w, screen.h, minute);
    let size = screensaver_core::clock::size(screen.h).max(14.0);
    let time = format!("{:02}:{:02}", now.hour, now.minute);
    let line = (size * 1.3) as i32;
    let r = Rect::new(screen.x + x as i32 - screen.w / 2, screen.y + y as i32 - line / 2, screen.w, line);
    ui.label(r.translate(0, 1), &time, Font::Regular, size, Color::rgba(0, 0, 0, 110), Align::Center);
    ui.label(r, &time, Font::Regular, size, Color::rgba(255, 255, 255, 235), Align::Center);
}
