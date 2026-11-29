// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Where everything in Agentic Mode's workspace goes, on a screen of any
//! size. The workspace has three compositions, and moves between them
//! smoothly as the conversation and the work come and go:
//!
//! * **Quiet**: nothing has been said. The agent's ring stands in the
//!   middle of the screen with a greeting under it, then the field to
//!   write in and a few things one might ask.
//! * **Talking**: the conversation is in the middle of the screen, in a
//!   column under a smaller ring, the field at its foot.
//! * **Working**: applications are on the stage, or the agent works in
//!   some. The conversation's column stands at the left, and the rest of
//!   the screen is the stage: the application in front, or live pictures
//!   of those at work ([`tiles`]: the one the agent is in now large, the
//!   others in a row under it), over a shelf of what is open.
//!
//! The shelf shows in every composition, as windows wait on it in each:
//! along the foot of the screen while the conversation has the middle, at
//! the stage's foot once there is a stage.
//!
//! [`Layout::new`] gives the workspace for how far it is from quiet to
//! talking and from the middle to working (each 0 to 1), so that drawing
//! it at every step of the way is drawing a layout. Sizes follow the
//! screen's height, as the lock screen's do, so the workspace looks the
//! same on a laptop and on a 4K monitor.
//!
//! The window system is told the stage once ([`Layout::window_stage`]):
//! where windows go does not move as the workspace does.

use alloc::vec::Vec;

use gfx::Rect;
#[allow(unused_imports)]
use num_traits::Float;

/// The screen's height for which a unit is a pixel.
const BASE: f32 = 800.0;
/// How many live pictures the stage shows at once: those of the
/// applications the agent used last.
pub const TILES: usize = 4;
/// The narrowest and the widest a picture is for its height (its width
/// over its height): a window of a shape beyond those shows in it with
/// bands.
const SHAPES: (f32, f32) = (0.5, 2.5);

/// The workspace on one screen, at one moment of its way between its
/// compositions.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layout {
    /// Pixels per unit: a unit is a pixel on a screen 800 pixels high.
    pub unit: f32,
    /// The conversation's column.
    pub column: Rect,
    /// The agent's ring: its centre and its radius.
    pub ring: (i32, i32),
    pub ring_radius: f32,
    /// The line with the ring (a greeting, or the agent's name) and the
    /// quieter one under it (what the agent is doing), and their sizes.
    pub heading: Rect,
    pub heading_size: f32,
    pub caption: Rect,
    pub caption_size: f32,
    /// How far those lines are centred under the ring (1) rather than set
    /// beside it (0).
    pub centred: f32,
    /// The conversation.
    pub thread: Rect,
    /// The field to write in.
    pub composer: Rect,
    /// Things one might ask, under the field of a quiet workspace, and how
    /// much they show (0 to 1).
    pub chips: Rect,
    pub chips_shown: f32,
    /// The stage: the part of the screen beside the column, and how much
    /// of it shows (0 to 1).
    pub stage: Rect,
    pub stage_shown: f32,
    /// What of the stage applications' windows take.
    pub windows: Rect,
    /// The shelf of what is open: at the stage's foot, or along the
    /// screen's while there is no stage; and how much it shows (0 to 1:
    /// it fades out and in as it changes places).
    pub shelf: Rect,
    pub shelf_shown: f32,
    /// The clock and the system's glyphs, at the top right.
    pub status: Rect,
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn lerp_rect(a: Rect, b: Rect, t: f32) -> Rect {
    let at = |a: i32, b: i32| lerp(a as f32, b as f32, t).round() as i32;
    Rect::new(at(a.x, b.x), at(a.y, b.y), at(a.w, b.w), at(a.h, b.h))
}

/// Smooth from 0 to 1.
pub fn ease(x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// One of the three compositions.
struct Composition {
    column: Rect,
    ring: (f32, f32, f32),
    heading: (Rect, f32),
    caption: (Rect, f32),
    centred: f32,
    thread: Rect,
    composer: Rect,
    chips: (Rect, f32),
}

impl Composition {
    fn between(a: &Composition, b: &Composition, t: f32) -> Composition {
        Composition {
            column: lerp_rect(a.column, b.column, t),
            ring: (lerp(a.ring.0, b.ring.0, t), lerp(a.ring.1, b.ring.1, t), lerp(a.ring.2, b.ring.2, t)),
            heading: (lerp_rect(a.heading.0, b.heading.0, t), lerp(a.heading.1, b.heading.1, t)),
            caption: (lerp_rect(a.caption.0, b.caption.0, t), lerp(a.caption.1, b.caption.1, t)),
            centred: lerp(a.centred, b.centred, t),
            thread: lerp_rect(a.thread, b.thread, t),
            composer: lerp_rect(a.composer, b.composer, t),
            chips: (lerp_rect(a.chips.0, b.chips.0, t), lerp(a.chips.1, b.chips.1, t)),
        }
    }
}

/// The measures every composition shares, on one screen.
struct Measure {
    w: i32,
    h: i32,
    unit: f32,
}

impl Measure {
    fn of(screen: Rect) -> Measure {
        // By the height, or by the width on a screen taller than 16:10.
        let unit = (screen.h as f32 / BASE).min(screen.w as f32 / 1280.0).max(0.6);
        Measure { w: screen.w, h: screen.h, unit }
    }

    /// `units` in pixels.
    fn px(&self, units: f32) -> i32 {
        (units * self.unit).round() as i32
    }

    /// The column of a conversation in the middle of the screen.
    fn middle(&self) -> Rect {
        let w = self.px(680.0).min(self.w - 2 * self.px(40.0)).max(1);
        Rect::new((self.w - w) / 2, 0, w, self.h)
    }

    /// The column of a conversation beside the stage.
    fn side(&self) -> Rect {
        let w = ((self.w as f32 * 0.31) as i32).clamp(self.px(372.0), self.px(520.0));
        Rect::new(self.px(24.0), 0, w.min(self.w - 2 * self.px(24.0)).max(1), self.h)
    }

    fn quiet(&self) -> Composition {
        let column = self.middle();
        let cx = self.w as f32 / 2.0;
        let (cy, r) = (self.h as f32 * 0.33, 62.0 * self.unit);
        let heading = Rect::new(column.x, (cy + r) as i32 + self.px(36.0), column.w, self.px(40.0));
        let caption = Rect::new(column.x, heading.bottom() + self.px(8.0), column.w, self.px(24.0));
        let field_w = self.px(600.0).min(column.w);
        let composer = Rect::new((self.w - field_w) / 2, caption.bottom() + self.px(44.0), field_w, self.px(54.0));
        let chips = Rect::new(column.x, composer.bottom() + self.px(24.0), column.w, self.px(34.0));
        // The conversation starts where the field is, with no room yet.
        let thread = Rect::new(column.x, composer.y - self.px(18.0), column.w, 0);
        Composition {
            column,
            ring: (cx, cy, r),
            heading: (heading, 28.0 * self.unit),
            caption: (caption, 15.0 * self.unit),
            centred: 1.0,
            thread,
            composer,
            chips: (chips, 1.0),
        }
    }

    fn talking(&self) -> Composition {
        let column = self.middle();
        let cx = self.w as f32 / 2.0;
        let (cy, r) = (70.0 * self.unit, 34.0 * self.unit);
        let heading = Rect::new(column.x, self.px(116.0), column.w, self.px(26.0));
        let caption = Rect::new(column.x, heading.bottom() + self.px(2.0), column.w, self.px(20.0));
        // Over the shelf along the screen's foot.
        let composer = Rect::new(column.x, self.footer().y - self.px(14.0) - self.px(54.0), column.w, self.px(54.0));
        let top = caption.bottom() + self.px(18.0);
        let thread = Rect::new(column.x, top, column.w, (composer.y - self.px(18.0) - top).max(0));
        let chips = Rect::new(column.x, composer.bottom() + self.px(24.0), column.w, self.px(34.0));
        Composition {
            column,
            ring: (cx, cy, r),
            heading: (heading, 17.0 * self.unit),
            caption: (caption, 13.0 * self.unit),
            centred: 1.0,
            thread,
            composer,
            chips: (chips, 0.0),
        }
    }

    fn working(&self) -> Composition {
        let column = self.side();
        let r = 22.0 * self.unit;
        let (cx, cy) = (column.x as f32 + 30.0 * self.unit, 46.0 * self.unit);
        let beside = column.x + self.px(66.0);
        let heading = Rect::new(beside, self.px(24.0), column.right() - beside, self.px(24.0));
        let caption = Rect::new(beside, heading.bottom(), heading.w, self.px(20.0));
        let composer = Rect::new(column.x, self.h - self.px(24.0) - self.px(54.0), column.w, self.px(54.0));
        let top = self.px(92.0);
        let thread = Rect::new(column.x, top, column.w, (composer.y - self.px(16.0) - top).max(0));
        let chips = Rect::new(column.x, composer.bottom() + self.px(24.0), column.w, self.px(34.0));
        Composition {
            column,
            ring: (cx, cy, r),
            heading: (heading, 17.0 * self.unit),
            caption: (caption, 13.0 * self.unit),
            centred: 0.0,
            thread,
            composer,
            chips: (chips, 0.0),
        }
    }

    /// The stage beside the conversation's column at the side.
    fn stage(&self) -> Rect {
        let column = self.side();
        let x = column.right() + self.px(24.0);
        let y = self.px(62.0);
        Rect::new(x, y, (self.w - self.px(20.0) - x).max(0), (self.h - self.px(20.0) - y).max(0))
    }

    /// The shelf along the foot of the screen, while there is no stage.
    fn footer(&self) -> Rect {
        let (margin, h) = (self.px(40.0), self.px(40.0));
        Rect::new(margin, self.h - self.px(16.0) - h, (self.w - 2 * margin).max(1), h)
    }

    /// The shelf at the foot of `stage`.
    fn shelf(&self, stage: Rect) -> Rect {
        let h = self.px(40.0).min(stage.h);
        Rect::new(stage.x, stage.bottom() - h, stage.w, h)
    }

    /// What of `stage` windows take: all but the shelf.
    fn windows(&self, stage: Rect) -> Rect {
        let shelf = self.shelf(stage);
        Rect::new(stage.x, stage.y, stage.w, (shelf.y - self.px(12.0) - stage.y).max(0))
    }
}

impl Layout {
    /// The workspace on `screen`, `talk` of the way from quiet to talking
    /// and `work` of the way from the middle of the screen to working
    /// (each 0 to 1, eased here).
    pub fn new(screen: Rect, talk: f32, work: f32) -> Layout {
        let m = Measure::of(screen);
        let (talk, work) = (ease(talk), ease(work));
        let middle = Composition::between(&m.quiet(), &m.talking(), talk);
        let c = Composition::between(&middle, &m.working(), work);
        let stage = m.stage();
        let status_w = m.px(360.0).min(screen.w);
        Layout {
            unit: m.unit,
            column: c.column,
            ring: (c.ring.0.round() as i32, c.ring.1.round() as i32),
            ring_radius: c.ring.2,
            heading: c.heading.0,
            heading_size: c.heading.1,
            caption: c.caption.0,
            caption_size: c.caption.1,
            centred: c.centred,
            thread: c.thread,
            composer: c.composer,
            chips: c.chips.0,
            chips_shown: c.chips.1,
            stage,
            stage_shown: work,
            windows: m.windows(stage),
            shelf: lerp_rect(m.footer(), m.shelf(stage), work),
            // Gone for the middle half of the way, where it would cross
            // the field.
            shelf_shown: (((2.0 * work - 1.0).abs() - 0.5) * 2.0).clamp(0.0, 1.0),
            status: Rect::new(screen.w - m.px(20.0) - status_w, m.px(14.0), status_w, m.px(36.0)),
        }
    }

    /// The stage as the window system is told it: what applications'
    /// windows take of `screen` while the workspace shows.
    pub fn window_stage(screen: Rect) -> Rect {
        let m = Measure::of(screen);
        m.windows(m.stage())
    }

    /// `units` in this layout's pixels.
    pub fn px(&self, units: f32) -> i32 {
        (units * self.unit).round() as i32
    }
}

/// A live picture of an application on the stage, and the line under it
/// that names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tile {
    pub picture: Rect,
    pub caption: Rect,
}

/// How much of the stage's height the picture in front takes, when others
/// stand in a row under it.
const FRONT_SHARE: f32 = 0.68;

/// Where the live pictures of windows of the sizes `windows` (the last
/// [`TILES`] of them) go within `stage`, a unit being `unit` pixels, in
/// their order. The last is the one in front, where the agent is at work
/// now: it has the stage, or most of its height when there are others,
/// which stand in a row under it, as high as each other. Each has its
/// window's shape and its caption under it, and none is larger than its
/// window (but a small one, so that it can be made out).
pub fn tiles(stage: Rect, unit: f32, windows: &[(u32, u32)]) -> Vec<Tile> {
    let windows = &windows[windows.len().saturating_sub(TILES)..];
    let Some((front, others)) = windows.split_last() else { return Vec::new() };
    if stage.w <= 0 || stage.h <= 0 {
        return Vec::new();
    }
    let px = |units: f32| (units * unit).round() as i32;
    let (gap, caption_h, caption_gap) = (px(18.0), px(30.0), px(8.0));
    let under = caption_gap + caption_h;
    let shape = |&(w, h): &(u32, u32)| (w.max(1) as f32 / h.max(1) as f32).clamp(SHAPES.0, SHAPES.1);
    // A picture as high as `room` allows, as its window is (one that is
    // not small), and as `width` allows for its shape.
    let fit = |w: &(u32, u32), width: i32, room: i32| -> f32 {
        let own = (w.1.max(1) as f32).max(120.0 * unit);
        (room.max(1) as f32).min(own).min(width.max(1) as f32 / shape(w)).max(1.0)
    };
    let tile = |x: i32, y: i32, w: i32, h: i32| {
        let picture = Rect::new(x, y, w.max(1), h.max(1));
        Tile { picture, caption: Rect::new(picture.x, picture.bottom() + caption_gap, picture.w, caption_h) }
    };
    // The row under the one in front, if there are others.
    let row_h = if others.is_empty() { 0 } else { ((stage.h as f32 * (1.0 - FRONT_SHARE)) as i32 - gap).max(1) };
    let front_room = stage.h - if others.is_empty() { 0 } else { row_h + gap };
    let height = fit(front, stage.w, front_room - under);
    let (fw, fh) = ((height * shape(front)).round() as i32, height.round() as i32);
    let front_tile = tile(stage.x + (stage.w - fw) / 2, stage.y + (front_room - fh - under).max(0) / 2, fw, fh);
    let mut tiles = Vec::with_capacity(windows.len());
    if !others.is_empty() {
        // As high as each other: as the row allows, and as the one that
        // allows least does, sharing the stage's width.
        let n = others.len() as i32;
        let share = (stage.w - gap * (n - 1)) / n;
        let height = others.iter().map(|w| fit(w, share, row_h - under)).fold(f32::MAX, f32::min);
        let widths: Vec<i32> =
            others.iter().map(|w| ((height * shape(w)).round() as i32).clamp(1, share.max(1))).collect();
        let total: i32 = widths.iter().sum::<i32>() + gap * (n - 1);
        let top = stage.bottom() - row_h + (row_h - height.round() as i32 - under).max(0) / 2;
        let mut x = stage.x + (stage.w - total) / 2;
        for w in widths {
            tiles.push(tile(x, top, w, height.round() as i32));
            x += w + gap;
        }
    }
    tiles.push(front_tile);
    tiles
}

/// `area` but for `holes` (which do not overlap one another), as
/// rectangles that do not overlap either: what a surface paints of itself
/// where it leaves parts to pictures the window system draws (the live
/// pictures on the stage).
pub fn around(area: Rect, holes: &[Rect]) -> Vec<Rect> {
    let holes: Vec<Rect> = holes.iter().map(|h| h.intersect(&area)).filter(|h| !h.is_empty()).collect();
    // Bands between the holes' upper and lower edges: across each, the
    // holes that cross it cut it in pieces.
    let mut edges: Vec<i32> = holes.iter().flat_map(|h| [h.y, h.bottom()]).collect();
    edges.extend([area.y, area.bottom()]);
    edges.sort_unstable();
    edges.dedup();
    let mut out = Vec::new();
    for band in edges.windows(2) {
        let (top, bottom) = (band[0], band[1]);
        let mut crossing: Vec<&Rect> = holes.iter().filter(|h| h.y <= top && h.bottom() >= bottom).collect();
        crossing.sort_unstable_by_key(|h| h.x);
        let mut x = area.x;
        for hole in crossing {
            if hole.x > x {
                out.push(Rect::new(x, top, hole.x - x, bottom - top));
            }
            x = x.max(hole.right());
        }
        if area.right() > x {
            out.push(Rect::new(x, top, area.right() - x, bottom - top));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREENS: [(i32, i32); 6] = [(1024, 768), (1280, 800), (1366, 768), (1920, 1080), (2560, 1440), (3840, 2160)];

    fn screen(w: i32, h: i32) -> Rect {
        Rect::new(0, 0, w, h)
    }

    /// The parts of a layout that show, with their names.
    fn parts(l: &Layout) -> Vec<(&'static str, Rect)> {
        alloc::vec![
            ("column", l.column),
            ("heading", l.heading),
            ("caption", l.caption),
            ("thread", l.thread),
            ("composer", l.composer),
            ("shelf", l.shelf),
            ("status", l.status),
        ]
    }

    #[test]
    fn everything_is_on_the_screen_all_the_way() {
        for (w, h) in SCREENS {
            let s = screen(w, h);
            for step in 0..=10 {
                let t = step as f32 / 10.0;
                for l in [Layout::new(s, t, 0.0), Layout::new(s, 1.0, t), Layout::new(s, 0.0, t)] {
                    for (name, r) in parts(&l) {
                        assert!(s.contains_rect(&r) || r.h == 0, "{name} {r:?} on {w}x{h} at {t}");
                    }
                    let (cx, cy) = l.ring;
                    let r = l.ring_radius.ceil() as i32;
                    assert!(s.contains_rect(&Rect::new(cx - r, cy - r, 2 * r, 2 * r)), "the ring on {w}x{h} at {t}");
                    // The field is under the conversation, which is under the lines.
                    assert!(l.thread.bottom() <= l.composer.y, "{w}x{h} at {t}");
                    // The shelf is clear of the field where it rests (on
                    // its way to the stage it fades as it passes it).
                    if l.shelf_shown == 1.0 {
                        assert!(l.shelf.intersect(&l.composer).is_empty(), "{w}x{h} at {t}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_quiet_workspace_is_centred_and_a_working_one_makes_room() {
        for (w, h) in SCREENS {
            let s = screen(w, h);
            let quiet = Layout::new(s, 0.0, 0.0);
            assert_eq!(quiet.ring.0, w / 2);
            assert!((quiet.composer.center().0 - w / 2).abs() <= 1 && quiet.thread.h == 0);
            assert!(quiet.chips_shown == 1.0 && quiet.stage_shown == 0.0 && quiet.centred == 1.0);
            // The ring over the greeting, over the field, over what to ask.
            assert!(quiet.ring.1 < quiet.heading.y && quiet.heading.bottom() <= quiet.caption.y);
            assert!(quiet.caption.bottom() < quiet.composer.y && quiet.composer.bottom() < quiet.chips.y);
            assert!(s.contains_rect(&quiet.chips));

            // The shelf along the screen's foot, under everything.
            assert!(quiet.chips.bottom() < quiet.shelf.y && quiet.shelf.bottom() <= h, "{w}x{h}");

            let talking = Layout::new(s, 1.0, 0.0);
            assert!(talking.thread.h > h / 3 && talking.chips_shown == 0.0);
            assert!(talking.composer.bottom() < talking.shelf.y && talking.shelf.bottom() <= h, "{w}x{h}");
            assert!(talking.ring_radius < quiet.ring_radius);

            let working = Layout::new(s, 1.0, 1.0);
            assert!(working.stage_shown == 1.0 && working.centred == 0.0);
            // The conversation at the left, the stage beside it, the
            // status over the stage.
            assert!(working.column.right() < working.stage.x, "{w}x{h}");
            assert!(working.stage.w > working.column.w, "{w}x{h}");
            assert!(working.status.bottom() <= working.stage.y, "{w}x{h}");
            assert!(working.heading.x > working.ring.0 && working.heading.right() <= working.column.right());
            // Windows over the shelf, both within the stage.
            assert!(working.stage.contains_rect(&working.windows) && working.stage.contains_rect(&working.shelf));
            assert!(working.windows.bottom() < working.shelf.y);
            assert_eq!(Layout::window_stage(s), working.windows);
            // Room for a window, as the window system asks of a stage.
            assert!(working.windows.w >= 480 && working.windows.h >= 400, "{w}x{h}: {:?}", working.windows);
        }
    }

    #[test]
    fn the_stage_does_not_move_with_the_workspace() {
        let s = screen(1280, 800);
        let stage = Layout::window_stage(s);
        for (talk, work) in [(0.0, 0.0), (0.3, 0.0), (1.0, 0.5), (1.0, 1.0)] {
            assert_eq!(Layout::new(s, talk, work).windows, stage);
        }
    }

    #[test]
    fn a_surface_paints_around_the_pictures() {
        let area = Rect::new(0, 0, 100, 80);
        let area_of = |rects: &[Rect]| rects.iter().map(|r| r.w * r.h).sum::<i32>();
        assert_eq!(around(area, &[]), [area]);
        // Two side by side, one lower than the other, and one reaching
        // beyond the area.
        let holes = [Rect::new(10, 10, 30, 20), Rect::new(50, 20, 30, 40), Rect::new(90, 70, 40, 40)];
        let rest = around(area, &holes);
        assert_eq!(area_of(&rest), 100 * 80 - 30 * 20 - 30 * 40 - 10 * 10);
        for (i, r) in rest.iter().enumerate() {
            assert!(area.contains_rect(r) && !r.is_empty());
            assert!(holes.iter().all(|h| r.intersect(h).is_empty()), "{r:?}");
            assert!(rest[i + 1..].iter().all(|o| r.intersect(o).is_empty()), "{r:?}");
        }
        // A hole over all of it leaves nothing.
        assert!(around(area, &[Rect::new(-5, -5, 200, 200)]).is_empty());
    }

    #[test]
    fn the_picture_in_front_has_the_stage_and_the_others_a_row_under_it() {
        let stage = Rect::new(440, 62, 820, 660);
        let window = (900u32, 600u32);
        for n in 1..=6usize {
            let tiles = tiles(stage, 1.0, &alloc::vec![window; n]);
            assert_eq!(tiles.len(), n.min(TILES));
            let front = tiles.last().unwrap();
            for (i, t) in tiles.iter().enumerate() {
                assert!(stage.contains_rect(&t.picture) && stage.contains_rect(&t.caption), "{n}: {t:?}");
                assert_eq!(t.caption.y, t.picture.bottom() + 8);
                // Its window's shape.
                let shape = t.picture.w as f32 / t.picture.h as f32;
                assert!((shape - 1.5).abs() < 0.02, "{n}: {shape}");
                for other in &tiles[i + 1..] {
                    assert!(t.picture.intersect(&other.picture).is_empty(), "{n}");
                    assert!(t.caption.intersect(&other.picture).is_empty(), "{n}");
                }
            }
            // The one in front is in the middle, over the others, and the
            // largest; the others are as high as each other.
            assert!((front.picture.center().0 - stage.center().0).abs() <= 1, "{n}");
            for other in &tiles[..tiles.len() - 1] {
                assert!(other.picture.y > front.caption.bottom(), "{n}");
                assert!(other.picture.w < front.picture.w, "{n}");
                assert_eq!((other.picture.y, other.picture.h), (tiles[0].picture.y, tiles[0].picture.h), "{n}");
            }
        }
        // Alone it is large; with others it keeps most of the stage.
        let alone = tiles(stage, 1.0, &[window])[0].picture;
        let with = *tiles(stage, 1.0, &[window; 3]).last().unwrap();
        assert!(alone.w > 700 && with.picture.h * 2 > alone.h, "{alone:?} {with:?}");
        // A small window is not blown up beyond its size, in front or in
        // the row; a tall one beside a wide one is as high as it.
        let small = tiles(stage, 1.0, &[(320, 200)])[0].picture;
        assert!(small.h <= 200 && small.w <= 320, "{small:?}");
        let mixed = tiles(stage, 1.0, &[(900, 600), (320, 480), (700, 700)]);
        assert_eq!(mixed[0].picture.h, mixed[1].picture.h);
        assert!(mixed[0].picture.w > mixed[1].picture.w && mixed[2].picture.h > mixed[0].picture.h);
        assert!(tiles(stage, 1.0, &[]).is_empty());
    }
}
