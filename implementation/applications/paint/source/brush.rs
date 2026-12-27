// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Strokes: the pencil, the brush, the oil brush, the airbrush and the eraser.
//!
//! A stroke draws its coverage into a mask over the picture (tiles of it, allocated where the
//! stroke reaches), and the picture is the original pixels with the colour composited over
//! them at that coverage, times the opacity. Each pixel keeps the most coverage any part of
//! the stroke gave it, so a semi-transparent stroke that crosses itself does not darken where
//! it does, as a real pen's ink would not.
//!
//! * The **brush** and the **eraser** draw round tips along the pointer's path, smoothed into
//!   curves through the midpoints of the positions it passed (so that a quick stroke is a
//!   curve, not a polygon), anti-aliased, their edges as soft as their hardness says.
//! * The **oil brush** draws the same curves with a tip of bristles, each a little thicker or
//!   thinner in paint than the next and holding paint of its own: a stroke starts full, and as
//!   it goes on they run dry one after another, so that it thins into streaks.
//! * The **pencil** sets whole pixels, without anti-aliasing: square tips along straight lines
//!   between the positions, as pixel art wants.
//! * The **airbrush** sprays fine dots around the pointer for as long as it is held, its paint
//!   building up where it stays.
//!
//! The eraser takes paint away, to transparency.

use alloc::boxed::Box;
use alloc::vec;
use alloc::vec::Vec;

use gfx::color::{keep_scalar, over, scale};
use gfx::{Bitmap, Color, Rect};

use crate::color::premultiplied;
use crate::history::{History, TILE};

/// The kind of tip a stroke is drawn with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tip {
    Pencil,
    Brush,
    Oil,
    Airbrush,
    Eraser,
}

/// How a stroke is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Style {
    pub tip: Tip,
    /// The tip's width (pixels, from 1).
    pub size: f32,
    /// How sharp its edge is: 1 is a hard edge (anti-aliased over a pixel), 0 fades from the
    /// middle out.
    pub hardness: f32,
    /// 0 to 255.
    pub opacity: u8,
    pub color: Color,
}

/// The largest tip (pixels).
pub const MAX_SIZE: f32 = 500.0;

/// Coordinates beyond this (pixels) are as far as anything: rectangles of them still add up.
const FAR: f32 = 16_777_216.0;

/// A coordinate's whole pixel (rounded down), within [`FAR`].
fn pixel(v: f32) -> i32 {
    libm::floorf(v.clamp(-FAR, FAR)) as i32
}

/// A coordinate rounded up, within [`FAR`].
fn pixel_up(v: f32) -> i32 {
    libm::ceilf(v.clamp(-FAR, FAR)) as i32
}

/// The part of the segment from `a` to `b` inside `r` (Liang and Barsky's clipping), if any.
fn clip_segment(a: (f32, f32), b: (f32, f32), r: (f32, f32, f32, f32)) -> Option<((f32, f32), (f32, f32))> {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for (p, q) in [(-dx, a.0 - r.0), (dx, r.2 - a.0), (-dy, a.1 - r.1), (dy, r.3 - a.1)] {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                t0 = t0.max(t);
            } else {
                t1 = t1.min(t);
            }
        }
    }
    (t0 <= t1).then_some(((a.0 + t0 * dx, a.1 + t0 * dy), (a.0 + t1 * dx, a.1 + t1 * dy)))
}

const TILE_AREA: usize = (TILE * TILE) as usize;

/// Coverage over the picture, in tiles made as the stroke reaches them.
struct Mask {
    cols: i32,
    width: i32,
    height: i32,
    tiles: Vec<Option<Box<[u8; TILE_AREA]>>>,
}

impl Mask {
    fn new(width: i32, height: i32) -> Mask {
        let cols = (width + TILE - 1) / TILE;
        let rows = (height + TILE - 1) / TILE;
        Mask { cols, width, height, tiles: (0..(cols * rows).max(0)).map(|_| None).collect() }
    }

    #[inline]
    fn get(&self, x: i32, y: i32) -> u8 {
        match &self.tiles[((y / TILE) * self.cols + x / TILE) as usize] {
            Some(t) => t[((y % TILE) * TILE + x % TILE) as usize],
            None => 0,
        }
    }

    /// The tile's coverage at (`x`, `y`), the tile made if need be.
    #[inline]
    fn at(&mut self, x: i32, y: i32) -> &mut u8 {
        let tile =
            self.tiles[((y / TILE) * self.cols + x / TILE) as usize].get_or_insert_with(|| Box::new([0; TILE_AREA]));
        &mut tile[((y % TILE) * TILE + x % TILE) as usize]
    }

    /// Whether the tile holding (`x`, `y`) has coverage.
    fn has_tile(&self, x: i32, y: i32) -> bool {
        self.tiles[((y / TILE) * self.cols + x / TILE) as usize].is_some()
    }

    fn bounds(&self) -> Rect {
        Rect::new(0, 0, self.width, self.height)
    }
}

/// Coverage (0 to 255) by squared distance from a tip's centre, sampled finely enough for any
/// size of tip.
struct Profile {
    /// Samples per square pixel of squared distance.
    scale: f32,
    table: Vec<u8>,
}

impl Profile {
    fn new(radius: f32, hardness: f32) -> Profile {
        let reach = radius + 1.0;
        let scale = (4096.0 / (reach * reach)).clamp(4.0, 64.0);
        let len = (reach * reach * scale) as usize + 2;
        // Full coverage out to the inner radius, then a smooth fall to nothing at the edge;
        // a hard tip falls over a pixel, which is its anti-aliasing.
        let inner = radius * hardness.clamp(0.0, 1.0);
        let fall = (radius - inner).max(1.0);
        let table = (0..len)
            .map(|i| {
                let d = libm::sqrtf(i as f32 / scale);
                let t = ((radius + 0.5 - d) / fall).clamp(0.0, 1.0);
                let t = if fall > 1.0 { t * t * (3.0 - 2.0 * t) } else { t };
                libm::roundf(t * 255.0) as u8
            })
            .collect();
        Profile { scale, table }
    }

    #[inline]
    fn at(&self, d2: f32) -> u8 {
        self.table.get((d2 * self.scale) as usize).copied().unwrap_or(0)
    }
}

/// A bristle of the oil brush.
#[derive(Clone, Copy)]
struct Bristle {
    /// How far its paint goes, in lengths of [`REACH`].
    load: f32,
    /// How thick it lays its paint (0 to 1).
    tone: f32,
}

/// The oil brush's bristles, side by side across its tip.
struct Bristles {
    all: Vec<Bristle>,
    /// Bristles per pixel across the tip.
    density: f32,
}

/// How far the paint of a tip one pixel wide goes (pixels); that of a wider one goes further,
/// as the square root of its width.
const REACH: f32 = 150.0;

impl Bristles {
    /// The bristles of a tip of `radius`, by the random numbers of `seed`.
    fn new(radius: f32, seed: &mut u64) -> Bristles {
        // About one to a pixel and a half, but never so few that a small tip has no streaks,
        // nor so many that a large one's are lost.
        let count = (radius * 1.3).clamp(5.0, 90.0) as usize;
        let mut all: Vec<Bristle> = Vec::with_capacity(count + 2);
        for _ in 0..count + 2 {
            // One in seven never runs dry: a stroke goes on as long as the hand does.
            let load = if random(seed) < 0.14 { 1e9 } else { 0.35 + 1.1 * random(seed) };
            let own = Bristle { load, tone: 1.0 - 0.3 * random(seed) * random(seed) };
            // Some go with their neighbour, so that streaks differ in width.
            let next = all.last().filter(|_| random(seed) < 0.4).copied().unwrap_or(own);
            all.push(next);
        }
        Bristles { all, density: count as f32 / (2.0 * radius) }
    }

    /// How much paint (0 to 1) the bristles leave `side` pixels from the tip's near edge, after
    /// `gone` lengths of [`REACH`].
    #[inline]
    fn paint(&self, side: f32, gone: f32) -> f32 {
        let u = (side * self.density).max(0.0);
        let i = (u as usize).min(self.all.len() - 2);
        let t = (u - i as f32).clamp(0.0, 1.0);
        let t = t * t * (3.0 - 2.0 * t);
        // Each is full until most of its paint is gone, then thinner and thinner.
        let of = |b: &Bristle| b.tone * ((b.load - gone) * 4.0).clamp(0.0, 1.0);
        let (near, far) = (of(&self.all[i]), of(&self.all[i + 1]));
        near + (far - near) * t
    }
}

/// A point of a stroke's path, and the path's direction there (one long).
type Heading = ((f32, f32), (f32, f32));

/// `v` made one long (`or`, if it has no length).
fn unit(v: (f32, f32), or: (f32, f32)) -> (f32, f32) {
    let len = libm::hypotf(v.0, v.1);
    if len > 0.0 { (v.0 / len, v.1 / len) } else { or }
}

/// The next of the random numbers of `seed`, from 0 to 1 (xorshift64*).
fn random(seed: &mut u64) -> f32 {
    *seed ^= *seed >> 12;
    *seed ^= *seed << 25;
    *seed ^= *seed >> 27;
    (seed.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 40) as f32 / (1u64 << 24) as f32
}

/// A stroke being drawn.
pub struct Stroke {
    style: Style,
    mask: Mask,
    profile: Profile,
    /// The oil brush's, once the stroke has started.
    bristles: Option<Bristles>,
    /// How far the oil brush has gone (pixels).
    travelled: f32,
    /// The last position received, and the end of the path drawn so far (the smoothing draws
    /// up to the midpoint between the last two positions).
    last: Option<(f32, f32)>,
    drawn_to: (f32, f32),
    /// The state of the airbrush's and the bristles' random numbers.
    seed: u64,
    /// Where the stroke has covered.
    bounds: Rect,
}

impl Stroke {
    /// A stroke of `style` on a picture of `width` by `height`.
    pub fn new(style: Style, width: i32, height: i32) -> Stroke {
        let size = style.size.clamp(1.0, MAX_SIZE);
        let style = Style { size, ..style };
        let profile = match style.tip {
            // The airbrush's dots are small and soft.
            Tip::Airbrush => Profile::new(Self::dot_radius(size), 0.0),
            _ => Profile::new(size / 2.0, style.hardness),
        };
        Stroke {
            style,
            mask: Mask::new(width, height),
            profile,
            bristles: None,
            travelled: 0.0,
            last: None,
            drawn_to: (0.0, 0.0),
            seed: 0x9E37_79B9_7F4A_7C15,
            bounds: Rect::default(),
        }
    }

    fn dot_radius(size: f32) -> f32 {
        (size * 0.035).clamp(0.6, 3.0)
    }

    pub fn style(&self) -> &Style {
        &self.style
    }

    /// Where the stroke has covered so far.
    pub fn bounds(&self) -> Rect {
        self.bounds
    }

    /// Where the stroke was last.
    pub fn last(&self) -> Option<(f32, f32)> {
        self.last
    }

    /// The stroke reaches (`x`, `y`) (picture coordinates); returns where its coverage changed.
    pub fn to(&mut self, x: f32, y: f32) -> Rect {
        if !x.is_finite() || !y.is_finite() {
            return Rect::default();
        }
        let (x, y) = (x.clamp(-FAR, FAR), y.clamp(-FAR, FAR));
        let Some(last) = self.last else {
            self.last = Some((x, y));
            self.drawn_to = (x, y);
            return match self.style.tip {
                Tip::Oil => {
                    // Where a stroke starts decides its bristles, so that no two look alike and
                    // the same one drawn again does. Which way they lie shows once it moves.
                    self.seed ^= (x.to_bits() as u64) << 32 | y.to_bits() as u64;
                    self.bristles = Some(Bristles::new(self.style.size / 2.0, &mut self.seed));
                    Rect::default()
                }
                Tip::Pencil => self.pencil_line(x, y, x, y),
                Tip::Airbrush => self.spray_at(x, y, 6),
                _ => self.capsule((x, y), (x, y)),
            };
        };
        if last == (x, y) {
            return Rect::default();
        }
        self.last = Some((x, y));
        match self.style.tip {
            Tip::Pencil => self.pencil_line(last.0, last.1, x, y),
            Tip::Airbrush => {
                // Paint along the way, as much as the distance covered.
                let d = libm::hypotf(x - last.0, y - last.1);
                let steps = libm::ceilf(d / (self.style.size * 0.25).max(1.0)).clamp(1.0, 64.0) as i32;
                let mut changed = Rect::default();
                for i in 1..=steps {
                    let t = i as f32 / steps as f32;
                    changed = union(changed, self.spray_at(last.0 + (x - last.0) * t, last.1 + (y - last.1) * t, 2));
                }
                changed
            }
            _ => {
                // A curve from where the path was drawn to, through the last position, to the
                // midpoint after it.
                let mid = ((last.0 + x) / 2.0, (last.1 + y) / 2.0);
                let from = self.drawn_to;
                self.drawn_to = mid;
                self.curve(from, last, mid)
            }
        }
    }

    /// The stroke goes straight on to (`x`, `y`), unsmoothed: for lines given point by point
    /// (Shift and a click, the voice agent's). Returns where its coverage changed.
    pub fn line_to(&mut self, x: f32, y: f32) -> Rect {
        if !x.is_finite() || !y.is_finite() {
            return Rect::default();
        }
        let (x, y) = (x.clamp(-FAR, FAR), y.clamp(-FAR, FAR));
        match (self.style.tip, self.last) {
            (Tip::Brush | Tip::Oil | Tip::Eraser, Some(_)) => {
                let from = self.drawn_to;
                self.last = Some((x, y));
                self.drawn_to = (x, y);
                self.straight(from, (x, y))
            }
            _ => self.to(x, y),
        }
    }

    /// Ends the stroke: the path the smoothing held back is drawn to its last position.
    pub fn finish(&mut self) -> Rect {
        match (self.style.tip, self.last) {
            (Tip::Brush | Tip::Oil | Tip::Eraser, Some(last)) if last != self.drawn_to => {
                let from = self.drawn_to;
                self.drawn_to = last;
                self.straight(from, last)
            }
            // The oil brush put down and lifted: a dab.
            (Tip::Oil, Some(last)) if self.travelled == 0.0 => self.straight(last, last),
            _ => Rect::default(),
        }
    }

    /// The airbrush held still for `ns` nanoseconds: more paint where it is.
    pub fn spray(&mut self, ns: u64) -> Rect {
        let Some((x, y)) = self.last.filter(|_| self.style.tip == Tip::Airbrush) else { return Rect::default() };
        // As many dots a second as a disc of the tip holds pixels, a little each.
        let area = core::f32::consts::PI * (self.style.size / 2.0) * (self.style.size / 2.0);
        let dots = ((area * 0.9 + 400.0) * ns as f32 / 1e9) as i32;
        self.spray_at(x, y, dots.clamp(1, 4000))
    }

    /// Draws a quadratic curve as segments short enough to follow it.
    fn curve(&mut self, a: (f32, f32), c: (f32, f32), b: (f32, f32)) -> Rect {
        let len = libm::hypotf(c.0 - a.0, c.1 - a.1) + libm::hypotf(b.0 - c.0, b.1 - c.1);
        let n = if self.style.tip == Tip::Oil {
            // The ribbon's pieces turn with the path: as many as keep them within a tenth of a
            // pixel of it, and short enough that little is looked at beside them.
            let bend = libm::hypotf(a.0 - 2.0 * c.0 + b.0, a.1 - 2.0 * c.1 + b.1);
            (len / (self.style.size * 1.2).max(8.0)).max(libm::sqrtf(bend * 2.5))
        } else {
            len / (self.style.size * 0.4).clamp(1.5, 24.0)
        };
        let n = libm::ceilf(n).clamp(1.0, 256.0) as i32;
        let mut prev = a;
        let mut heading = unit((c.0 - a.0, c.1 - a.1), unit((b.0 - a.0, b.1 - a.1), (1.0, 0.0)));
        let mut changed = Rect::default();
        for i in 1..=n {
            let t = i as f32 / n as f32;
            let u = 1.0 - t;
            let p = (u * u * a.0 + 2.0 * u * t * c.0 + t * t * b.0, u * u * a.1 + 2.0 * u * t * c.1 + t * t * b.1);
            let drawn = if self.style.tip == Tip::Oil {
                let along = (u * (c.0 - a.0) + t * (b.0 - c.0), u * (c.1 - a.1) + t * (b.1 - c.1));
                let next = unit(along, heading);
                let drawn = self.ribbon((prev, heading), (p, next), false);
                heading = next;
                drawn
            } else {
                self.capsule(prev, p)
            };
            changed = union(changed, drawn);
            prev = p;
        }
        changed
    }

    /// Draws the straight piece from `a` to `b`, where the path may turn or end.
    fn straight(&mut self, a: (f32, f32), b: (f32, f32)) -> Rect {
        if self.style.tip != Tip::Oil {
            return self.capsule(a, b);
        }
        let heading = unit((b.0 - a.0, b.1 - a.1), (1.0, 0.0));
        self.ribbon((a, heading), (b, heading), true)
    }

    /// Paints a piece of the oil brush's stroke, from a point of its path to the next, each with
    /// the path's direction there. It is what lies between the lines across the path at the two
    /// points, which the pieces before and after it share, so that the streaks run on from one
    /// into the next. The tip's round outline goes before the stroke's first piece, and after a
    /// piece that `ends`.
    fn ribbon(&mut self, (a, from): Heading, (b, to): Heading, ends: bool) -> Rect {
        let r = self.style.size / 2.0;
        // In a bend the outer edge reaches a little further than the tip.
        let area = self.around(a, b, r * 1.1 + 1.0);
        let starts = self.travelled == 0.0;
        let len = libm::hypotf(b.0 - a.0, b.1 - a.1);
        let reach = REACH * libm::sqrtf(self.style.size);
        let (gone, going) = (self.travelled / reach, len / reach);
        self.travelled += len;
        let Some(bristles) = self.bristles.as_ref().filter(|_| !area.is_empty()) else { return Rect::default() };
        for y in area.y..area.bottom() {
            let py = y as f32 + 0.5;
            for x in area.x..area.right() {
                let px = x as f32 + 0.5;
                // How far the pixel is past the line at the start, and past the one at the end.
                let past_a = (px - a.0) * from.0 + (py - a.1) * from.1;
                let past_b = (px - b.0) * to.0 + (py - b.1) * to.1;
                let (t, beyond) = match (past_a < 0.0, past_b > 0.0) {
                    (true, _) if starts => (0.0, past_a),
                    (_, true) if ends => (1.0, past_b),
                    (false, false) => (past_a / (past_a - past_b).max(1e-6), 0.0),
                    _ => continue,
                };
                let across = (-(from.1 + t * (to.1 - from.1)), from.0 + t * (to.0 - from.0));
                let side = (px - a.0 - t * (b.0 - a.0)) * across.0 + (py - a.1 - t * (b.1 - a.1)) * across.1;
                let cov = self.profile.at(side * side + beyond * beyond);
                if cov > 0 {
                    let paint = bristles.paint(side + r, gone + t * going);
                    let m = self.mask.at(x, y);
                    *m = (*m).max((cov as f32 * paint) as u8);
                }
                keep_scalar();
            }
        }
        self.bounds = union(self.bounds, area);
        area
    }

    /// The pixels of the picture within `reach` of the segment from `a` to `b`, and in the
    /// corners round it.
    fn around(&self, a: (f32, f32), b: (f32, f32), reach: f32) -> Rect {
        let (left, top) = (pixel(a.0.min(b.0) - reach), pixel(a.1.min(b.1) - reach));
        let (right, bottom) = (pixel_up(a.0.max(b.0) + reach), pixel_up(a.1.max(b.1) + reach));
        Rect::new(left, top, right - left, bottom - top).intersect(&self.mask.bounds())
    }

    /// Covers the round-ended segment from `a` to `b`, each pixel by its distance from it.
    fn capsule(&mut self, a: (f32, f32), b: (f32, f32)) -> Rect {
        let area = self.around(a, b, self.style.size / 2.0 + 1.0);
        if area.is_empty() {
            return Rect::default();
        }
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len2 = dx * dx + dy * dy;
        let inv = if len2 > 0.0 { 1.0 / len2 } else { 0.0 };
        for y in area.y..area.bottom() {
            let cy = y as f32 + 0.5 - a.1;
            for x in area.x..area.right() {
                let cx = x as f32 + 0.5 - a.0;
                let t = ((cx * dx + cy * dy) * inv).clamp(0.0, 1.0);
                let (ex, ey) = (cx - t * dx, cy - t * dy);
                let cov = self.profile.at(ex * ex + ey * ey);
                if cov > 0 {
                    let m = self.mask.at(x, y);
                    *m = (*m).max(cov);
                }
                keep_scalar();
            }
        }
        self.bounds = union(self.bounds, area);
        area
    }

    /// Sets the whole pixels of a line from (`x0`, `y0`) to (`x1`, `y1`), a square of the
    /// tip's size at each.
    fn pencil_line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32) -> Rect {
        let n = libm::roundf(self.style.size).max(1.0) as i32;
        // Only the part of the line that can reach the picture is walked.
        let margin = n as f32 + 1.0;
        let bounds = (-margin, -margin, self.mask.width as f32 + margin, self.mask.height as f32 + margin);
        let Some(((x0, y0), (x1, y1))) = clip_segment((x0, y0), (x1, y1), bounds) else { return Rect::default() };
        let (mut x, mut y) = (pixel(x0), pixel(y0));
        let (tx, ty) = (pixel(x1), pixel(y1));
        // Bresenham's line.
        let (dx, dy) = ((tx - x).abs(), -(ty - y).abs());
        let (sx, sy) = (if x < tx { 1 } else { -1 }, if y < ty { 1 } else { -1 });
        let mut err = dx + dy;
        let mut changed = Rect::default();
        let bounds = self.mask.bounds();
        loop {
            let square = Rect::new(x - (n - 1) / 2, y - (n - 1) / 2, n, n).intersect(&bounds);
            for py in square.y..square.bottom() {
                for px in square.x..square.right() {
                    *self.mask.at(px, py) = 255;
                }
            }
            changed = union(changed, square);
            if x == tx && y == ty {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x += sx;
            }
            if e2 <= dx {
                err += dx;
                y += sy;
            }
        }
        self.bounds = union(self.bounds, changed);
        changed
    }

    /// Sprays `dots` dots at random in the tip's disc around (`x`, `y`), each adding a little
    /// paint.
    fn spray_at(&mut self, x: f32, y: f32, dots: i32) -> Rect {
        let radius = self.style.size / 2.0;
        let dot = Self::dot_radius(self.style.size);
        let mut changed = Rect::default();
        let bounds = self.mask.bounds();
        for _ in 0..dots {
            // Uniform over the disc's area.
            let r = radius * libm::sqrtf(random(&mut self.seed));
            let a = random(&mut self.seed) * core::f32::consts::TAU;
            let (cx, cy) = (x + r * libm::cosf(a), y + r * libm::sinf(a));
            let reach = dot + 1.0;
            let side = (2.0 * reach) as i32 + 2;
            let area = Rect::new(pixel(cx - reach), pixel(cy - reach), side, side).intersect(&bounds);
            for py in area.y..area.bottom() {
                for px in area.x..area.right() {
                    let (ex, ey) = (px as f32 + 0.5 - cx, py as f32 + 0.5 - cy);
                    let cov = self.profile.at(ex * ex + ey * ey) as u32;
                    if cov > 0 {
                        let m = self.mask.at(px, py);
                        // A dot adds a fifth of its coverage: paint builds up.
                        *m = (*m as u32 + cov / 5 + 1).min(255) as u8;
                    }
                }
            }
            changed = union(changed, area);
        }
        self.bounds = union(self.bounds, changed);
        changed
    }

    /// The picture in `r`: its original pixels (as `history` has them) with the stroke over
    /// them. The edit must have kept `r`'s tiles first.
    pub fn composite(&self, image: &mut Bitmap, history: &History, r: Rect) {
        self.lay_over(image, r, |image, y, x0, x1, row| history.original_row(image, y, x0, x1, row));
    }

    /// Lays the whole stroke, ended, over the picture as it is (once: twice is two strokes).
    pub fn lay(&self, image: &mut Bitmap) {
        self.lay_over(image, self.bounds, |image, y, x0, x1, row| {
            row.clear();
            row.extend_from_slice(&image.pixels[(y * image.width + x0) as usize..(y * image.width + x1) as usize]);
        });
    }

    /// The picture in `r`: the stroke over the pixels `under` gives (row `y` from `x0` to `x1`,
    /// into the row it is given).
    fn lay_over(&self, image: &mut Bitmap, r: Rect, under: impl Fn(&Bitmap, i32, i32, i32, &mut Vec<u32>)) {
        let r = r.intersect(&image.rect());
        if r.is_empty() {
            return;
        }
        let color = premultiplied(self.style.color, 255);
        let opacity = self.style.opacity as u32;
        let erase = self.style.tip == Tip::Eraser;
        let mut row = Vec::with_capacity(r.w as usize);
        let width = image.width;
        // A tile's columns at a time: a tile without coverage is left as it is.
        let mut x0 = r.x;
        while x0 < r.right() {
            let x1 = ((x0 / TILE + 1) * TILE).min(r.right());
            let mut y0 = r.y;
            while y0 < r.bottom() {
                let y1 = ((y0 / TILE + 1) * TILE).min(r.bottom());
                if self.mask.has_tile(x0, y0) {
                    for y in y0..y1 {
                        under(image, y, x0, x1, &mut row);
                        let out = &mut image.pixels[(y * width + x0) as usize..(y * width + x1) as usize];
                        for (i, (dst, &orig)) in out.iter_mut().zip(&row).enumerate() {
                            let m = self.mask.get(x0 + i as i32, y) as u32;
                            let a = (m * opacity + 127) / 255;
                            *dst = match (a, erase) {
                                (0, _) => orig,
                                (_, true) => scale(orig, 255 - a),
                                (_, false) => over(scale(color, a), orig),
                            };
                            keep_scalar();
                        }
                    }
                }
                y0 = y1;
            }
            x0 = x1;
        }
    }
}

/// The smallest rectangle holding both (an empty one holds nothing).
pub fn union(a: Rect, b: Rect) -> Rect {
    match (a.is_empty(), b.is_empty()) {
        (true, _) => b,
        (_, true) => a,
        _ => a.union(&b),
    }
}

/// A straight line of `style` from `a` to `b`, as Shift and a click draw one from where the
/// last stroke ended: its stroke, already ended.
pub fn line(style: Style, width: i32, height: i32, a: (f32, f32), b: (f32, f32)) -> Stroke {
    let mut s = Stroke::new(style, width, height);
    s.to(a.0, a.1);
    s.line_to(b.0, b.1);
    s
}

/// A picture of `w` by `h` all of the premultiplied pixel `px`.
pub fn filled(w: i32, h: i32, px: u32) -> Bitmap {
    Bitmap { width: w, height: h, pixels: vec![px; (w.max(0) * h.max(0)) as usize] }
}

#[cfg(test)]
#[path = "../../../../verification/unit/applications/paint/brush/tests.rs"]
mod tests;
