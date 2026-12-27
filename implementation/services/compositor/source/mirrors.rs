// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Mirrors: live pictures of windows that the shell shows in one of its own
//! (see `proto::display`), as the agent's window shows the applications
//! that work in the background.
//!
//! A mirror is a subsurface of the shell's window whose pictures are not
//! its client's: the window system makes them from its source window's
//! frames as they are shown (its buffer, its subsurfaces, its overlays),
//! scaled down to fit where the shell's frames place the mirror, centred,
//! the placement's background around them ([`fit`], [`scale`]). The shell
//! never reads the source's pixels.
//!
//! * **When.** A picture is made again once its source has changed (a frame,
//!   one of its subsurfaces' frames, a new size) or its place has another
//!   size, at most every [`PERIOD_NS`], and only while the mirror is placed
//!   in a window on the screen: no one sees the others. Only what changed of
//!   the source is made again ([`Due::changed`]): a line a terminal prints
//!   costs a line of the picture.
//! * **Pacing.** A headless source is drawn for what is seen of it: its
//!   frames, and its subsurfaces', are acknowledged as its pictures are made
//!   ([`Wm::mirror_made`]), so that it draws a few frames a second while
//!   its mirror is seen, and no more than the heartbeat's frame a second
//!   while it is not (`crate::headless`).
//! * **Gone.** A mirror whose source is gone shows its placement's
//!   background; it goes with its window, its connection, or when the shell
//!   destroys it as any subsurface.

use alloc::vec::Vec;

use gfx::Rect;
use proto::display::{DisplayError, WindowKind};

use crate::clients::Role;
use crate::limits;
use crate::subsurfaces::Subsurface;
use crate::wm::Wm;

/// The least time between two pictures of a mirror: twenty a second, which
/// a picture a few hundred pixels wide needs no more of.
pub const PERIOD_NS: u64 = 50_000_000;

/// What a mirror shows, and what its picture lacks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mirror {
    /// The window it shows.
    pub source: u32,
    /// What of the source's client area changed since its picture was made
    /// (`Some(None)`: all of it), or nothing.
    stale: Option<Option<Rect>>,
    /// When its picture was made (0: never), and the size it was made at.
    made: u64,
    size: (i32, i32),
}

impl Mirror {
    /// A mirror of `source`, whose picture is yet to be made.
    pub fn new(source: u32) -> Mirror {
        Mirror { source, stale: Some(None), made: 0, size: (0, 0) }
    }

    /// What of the source changed since the picture was made: `changed`
    /// (`None`: all of it).
    fn changed(&mut self, changed: Option<Rect>) {
        self.stale = match (self.stale, changed) {
            (Some(None), _) | (_, None) => Some(None),
            (Some(Some(a)), Some(b)) => Some(Some(a.union(&b))),
            (None, Some(b)) => Some(Some(b)),
        };
    }
}

/// A mirror whose picture is to be made now ([`Wm::mirrors_due`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Due {
    /// The mirror.
    pub id: u32,
    /// The window it shows, if it is still there.
    pub source: Option<u32>,
    /// Its place's size: the picture's.
    pub size: (i32, i32),
    /// What of the source changed (its client area), or `None`: all of
    /// the picture is made again (the first, or one of another size).
    pub changed: Option<Rect>,
    /// The placement's background, `0xFF_RRGGBB`.
    pub background: u32,
}

impl<M> Wm<M> {
    /// `client`, the shell, makes a mirror of window `source` for its own
    /// window `window` (see `display::create_mirror`); its id.
    pub fn create_mirror(&mut self, client: u64, window: u32, source: u32) -> Result<u32, DisplayError> {
        if self.role(client) != Role::Shell {
            return Err(DisplayError::Denied);
        }
        self.own(client, window)?;
        let s = self.windows.get(&source).ok_or(DisplayError::NoSuchWindow)?;
        if !matches!(s.kind, WindowKind::Normal | WindowKind::Borderless) {
            return Err(DisplayError::Invalid);
        }
        let koid = self.clients.get(&client).map_or(0, |c| c.identity.koid);
        let theirs =
            self.subsurfaces.values().filter(|s| self.clients.get(&s.client).is_some_and(|c| c.identity.koid == koid));
        if theirs.count() >= limits::SUBSURFACES_PER_PROCESS {
            return Err(DisplayError::NoMemory);
        }
        let id = self.allocate_subsurface();
        let mut m = Subsurface::new(id, window, client);
        m.mirror = Some(Mirror::new(source));
        self.subsurfaces.insert(id, m);
        Ok(id)
    }

    /// What window `source` shows changed: `changed` of its client area
    /// (`None`: all of it, as when it is gone). Its mirrors' pictures are
    /// to be made again.
    pub(crate) fn mirrored_changed(&mut self, source: u32, changed: Option<Rect>) {
        for s in self.subsurfaces.values_mut() {
            if let Some(m) = s.mirror.as_mut().filter(|m| m.source == source) {
                m.changed(changed);
            }
        }
    }

    /// Where subsurface `s`, a mirror, is placed in its window, and that
    /// placement's background, if its window is on the screen.
    fn mirror_placement(&self, s: &Subsurface<M>) -> Option<(Rect, u32)> {
        let w = self.windows.get(&s.window).filter(|w| self.shown(w))?;
        let p = w.placements.of(s.id)?;
        Some((p.rect, p.background)).filter(|(r, _)| !r.is_empty())
    }

    /// The mirrors placed where they are seen whose pictures lack
    /// something, with when each may be made again: at once for a mirror
    /// that has none of its place's size (a first picture, or a place of
    /// another size), the period after the last otherwise.
    fn stale_mirrors(&self) -> impl Iterator<Item = (&Subsurface<M>, &Mirror, Rect, u32, u64)> + '_ {
        self.subsurfaces.values().filter_map(|s| {
            let m = s.mirror.as_ref()?;
            let (rect, background) = self.mirror_placement(s)?;
            let resized = m.made == 0 || m.size != (rect.w, rect.h);
            let at = if resized { 0 } else { m.made.saturating_add(PERIOD_NS) };
            (resized || m.stale.is_some()).then_some((s, m, rect, background, at))
        })
    }

    /// The mirrors whose pictures are to be made at `now` (see the module's
    /// documentation).
    pub fn mirrors_due(&self, now: u64) -> Vec<Due> {
        self.stale_mirrors()
            .filter(|&(.., at)| at <= now)
            .map(|(s, m, rect, background, _)| {
                let source = Some(m.source).filter(|id| self.windows.contains_key(id));
                let fresh = m.size != (rect.w, rect.h) || source.is_none();
                let changed = if fresh { None } else { m.stale.flatten() };
                Due { id: s.id, source, size: (rect.w, rect.h), changed, background }
            })
            .collect()
    }

    /// When the next mirror's picture is due, if one is to be made.
    pub fn mirror_deadline(&self) -> Option<u64> {
        self.stale_mirrors().map(|(.., at)| at).min()
    }

    /// The picture of mirror `id` was made at `now`, `size`, from what its
    /// source shows now: its place is composed again, and a headless source
    /// hears that its frame (and its subsurfaces') was shown.
    pub fn mirror_made(&mut self, id: u32, now: u64, size: (i32, i32)) {
        let Some(m) = self.subsurfaces.get_mut(&id).and_then(|s| s.mirror.as_mut()) else { return };
        m.stale = None;
        // Never 0, which says no picture was made.
        m.made = now.max(1);
        m.size = size;
        let source = m.source;
        self.damage_subsurface(id, None);
        self.release_headless(source, now, PERIOD_NS);
    }
}

/// Where a picture of a source of `source` pixels goes in a place of
/// `place` pixels: scaled down to fit, its shape kept, never scaled up, and
/// centred. Empty if either is.
pub fn fit(source: (i32, i32), place: (i32, i32)) -> Rect {
    let ((sw, sh), (pw, ph)) = (source, place);
    if sw <= 0 || sh <= 0 || pw <= 0 || ph <= 0 {
        return Rect::default();
    }
    // The larger of the two ratios decides, in integers: pw / sw against
    // ph / sh.
    let (w, h) = if sw <= pw && sh <= ph {
        (sw, sh)
    } else if (pw as i64) * (sh as i64) <= (ph as i64) * (sw as i64) {
        (pw, ((sh as i64 * pw as i64) / sw as i64).max(1) as i32)
    } else {
        (((sw as i64 * ph as i64) / sh as i64).max(1) as i32, ph)
    };
    Rect::new((pw - w) / 2, (ph - h) / 2, w, h)
}

/// The first source pixel (of `source` in all) that output pixel `i` (of
/// `out` in all) covers: output pixel `i` is the mean of source pixels
/// `first(i)..first(i + 1)`, of which there is one at least when the
/// output is no larger than the source.
fn first(i: i32, out: i32, source: i32) -> i32 {
    ((i as i64 * source as i64) / out.max(1) as i64) as i32
}

/// Makes the picture of a source of `source` pixels, `at` of a place of
/// `place` pixels (as [`fit`] says), into `out`: the place's pixels, rows
/// `place.0` apart. Only what covers `changed` of the source is made again
/// (`None`: all of the place, its `background` around the picture). Each
/// pixel is the mean of the source pixels it covers, a box filter, which
/// keeps text legible as it shrinks; a source that is `opaque` is taken so
/// (an opaque window's pixels' alpha is not its), another blended over
/// `background` (`0xFF_RRGGBB`). `row(y, x, pixels)` gives row `y` of the
/// source from column `x` on, `pixels.len()` of them, or `false` (a row the
/// source's buffer does not hold, taken for the background).
#[allow(clippy::too_many_arguments)]
pub fn scale(
    out: &mut [u32],
    place: (i32, i32),
    at: Rect,
    source: (i32, i32),
    changed: Option<Rect>,
    background: u32,
    opaque: bool,
    row: &mut dyn FnMut(i32, i32, &mut [u32]) -> bool,
) {
    let (pw, ph) = place;
    if pw <= 0 || ph <= 0 || out.len() < pw as usize * ph as usize {
        return;
    }
    let background = background | 0xFF00_0000;
    let at = at.intersect(&Rect::new(0, 0, pw, ph));
    let (sw, sh) = source;
    if changed.is_none() {
        out[..pw as usize * ph as usize].fill(background);
    }
    if at.is_empty() || sw < at.w || sh < at.h {
        return;
    }
    // The output's columns and rows that cover what changed.
    let (cols, rows) = match changed {
        None => ((0, at.w), (0, at.h)),
        Some(c) => {
            let c = c.intersect(&Rect::new(0, 0, sw, sh));
            if c.is_empty() {
                return;
            }
            let cover = |a: i32, b: i32, out: i32, src: i32| {
                let lo = ((a as i64 * out as i64) / src as i64) as i32;
                let hi = ((b as i64 * out as i64 + src as i64 - 1) / src as i64) as i32;
                (lo.clamp(0, out), hi.clamp(0, out))
            };
            (cover(c.x, c.right(), at.w, sw), cover(c.y, c.bottom(), at.h, sh))
        }
    };
    if cols.0 >= cols.1 || rows.0 >= rows.1 {
        return;
    }
    let bounds: Vec<i32> = (cols.0..=cols.1).map(|i| first(i, at.w, sw)).collect();
    let (x0, x1) = (bounds[0], bounds[bounds.len() - 1]);
    let mut line = alloc::vec![0u32; (x1 - x0) as usize];
    let mut sums = alloc::vec![[0u32; 4]; (cols.1 - cols.0) as usize];
    let alpha = if opaque { 0xFF00_0000 } else { 0 };
    for j in rows.0..rows.1 {
        let (y0, y1) = (first(j, at.h, sh), first(j + 1, at.h, sh));
        sums.fill([0; 4]);
        for y in y0..y1 {
            if !row(y, x0, &mut line) {
                line.fill(background);
            }
            for (k, sum) in sums.iter_mut().enumerate() {
                let (a, b) = ((bounds[k] - x0) as usize, (bounds[k + 1] - x0) as usize);
                for &px in &line[a..b] {
                    // Kept scalar: vectorised, these become SSE shuffles,
                    // which QEMU's TCG emulates slowly (`decor::blend_row`).
                    let px = core::hint::black_box(px | alpha);
                    sum[0] += px >> 24;
                    sum[1] += (px >> 16) & 0xFF;
                    sum[2] += (px >> 8) & 0xFF;
                    sum[3] += px & 0xFF;
                }
            }
        }
        let start = ((at.y + j) * pw + at.x) as usize;
        for (k, sum) in sums.iter().enumerate() {
            let n = ((bounds[k + 1] - bounds[k]) * (y1 - y0)).max(1) as u32;
            let [a, r, g, b] = sum.map(|c| c / n);
            let px = a << 24 | r << 16 | g << 8 | b;
            out[start + cols.0 as usize + k] = if a >= 255 { px } else { over(px, background) };
        }
    }
}

/// Premultiplied `src` over opaque `dst`.
fn over(src: u32, dst: u32) -> u32 {
    let keep = 255 - (src >> 24);
    let channel = |shift: u32| {
        let s = (src >> shift) & 0xFF;
        let d = (dst >> shift) & 0xFF;
        (s + (d * keep + 127) / 255).min(255) << shift
    };
    0xFF00_0000 | channel(16) | channel(8) | channel(0)
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/compositor/mirrors/tests.rs"]
mod tests;
