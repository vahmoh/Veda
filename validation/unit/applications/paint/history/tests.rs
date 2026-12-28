// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `paint::history`.

use super::*;

fn picture(w: i32, h: i32) -> Bitmap {
    let mut b = Bitmap::new(w, h);
    for (i, p) in b.pixels.iter_mut().enumerate() {
        *p = 0xFF00_0000 | i as u32;
    }
    b
}

fn paint(h: &mut History, b: &mut Bitmap, r: Rect, px: u32) {
    h.touch(b, r);
    for y in r.y..r.bottom() {
        for x in r.x..r.right() {
            b.pixels[(y * b.width + x) as usize] = px;
        }
    }
}

#[test]
fn undo_and_redo_swap_tiles() {
    let mut b = picture(150, 100);
    let before = b.clone();
    let mut h = History::new(1 << 20);
    assert!(!h.is_modified() && !h.can_undo());
    h.begin("Stroke", &b);
    paint(&mut h, &mut b, Rect::new(60, 10, 10, 70), 0xFFFF_0000);
    // Two tiles across, two down: four kept.
    assert_eq!(h.open.as_ref().map(|o| o.patches.len()), Some(4));
    assert!(h.commit());
    let after = b.clone();
    assert!(h.is_modified());
    assert_eq!(h.undo_name(), Some("Stroke"));
    let undone = h.undo(&mut b).unwrap();
    assert_eq!(undone.area, Some(Rect::new(0, 0, 128, 100)));
    assert_eq!(b.pixels, before.pixels);
    assert!(!h.is_modified());
    assert_eq!(h.redo(&mut b).unwrap().name, "Stroke");
    assert_eq!(b.pixels, after.pixels);
    // A new edit forgets what was undone.
    h.undo(&mut b);
    h.begin("Fill", &b);
    paint(&mut h, &mut b, Rect::new(0, 0, 5, 5), 0xFF00_FF00);
    h.commit();
    assert!(!h.can_redo());
    // An edit that changes nothing is no step.
    h.begin("Nothing", &b);
    assert!(!h.commit());
    assert_eq!(h.names().collect::<Vec<_>>(), ["Fill"]);
}

#[test]
fn the_original_shows_through_an_edit() {
    let mut b = picture(130, 70);
    let before = b.clone();
    let mut h = History::new(1 << 20);
    h.begin("Shape", &b);
    paint(&mut h, &mut b, Rect::new(60, 30, 20, 20), 0xFF12_3456);
    for (x, y) in [(60, 30), (79, 49), (0, 0), (129, 69), (64, 64)] {
        assert_eq!(h.original(&b, x, y), before.get(x, y), "({x}, {y})");
    }
    let mut row = Vec::new();
    h.original_row(&b, 35, 50, 129, &mut row);
    assert_eq!(row, &before.pixels[(35 * 130 + 50) as usize..(35 * 130 + 129) as usize]);
    h.restore(&mut b, Rect::new(0, 0, 70, 70));
    assert_eq!(b.get(65, 35), before.get(65, 35), "restored");
    assert_eq!(b.get(75, 35), 0xFF12_3456, "outside what was restored");
    h.abort(&mut b);
    assert_eq!(b.pixels, before.pixels);
    assert!(!h.is_modified());
}

#[test]
fn a_new_size_keeps_the_whole_picture() {
    let mut b = picture(40, 30);
    let before = b.clone();
    let mut h = History::new(1 << 20);
    h.begin("Crop", &b);
    paint(&mut h, &mut b, Rect::new(0, 0, 4, 4), 0);
    let cropped = b.crop(Rect::new(0, 0, 20, 10));
    h.replace_whole(core::mem::replace(&mut b, cropped));
    h.commit();
    assert_eq!((b.width, b.height), (20, 10));
    assert_eq!(h.undo(&mut b).unwrap().area, None);
    assert_eq!(b.pixels, before.pixels, "the picture before the whole edit");
    h.redo(&mut b);
    assert_eq!((b.width, b.height), (20, 10));
}

#[test]
fn the_budget_drops_the_oldest_steps() {
    let mut b = picture(256, 256);
    // Room for about three steps of one tile each.
    let mut h = History::new(3 * (64 * 64 * 4 + 32));
    for i in 0..6 {
        h.begin("Dot", &b);
        paint(&mut h, &mut b, Rect::new(i * 40, 0, 1, 1), 0);
        h.commit();
    }
    assert_eq!(h.names().count(), 3);
    assert!(h.bytes() <= 3 * (64 * 64 * 4 + 32));
    // The saved picture is gone from the history: it is modified for good.
    assert!(h.is_modified());
    while h.undo(&mut b).is_some() {}
    assert!(h.is_modified());
    // One step larger than the budget is still kept.
    let mut h = History::new(10);
    h.begin("Big", &b);
    paint(&mut h, &mut b, Rect::new(0, 0, 200, 200), 1);
    h.commit();
    assert!(h.can_undo());
}

#[test]
fn saving_marks_the_picture() {
    let mut b = picture(10, 10);
    let mut h = History::new(1 << 20);
    h.begin("A", &b);
    paint(&mut h, &mut b, Rect::new(0, 0, 1, 1), 0);
    h.mark_saved();
    assert!(!h.is_modified());
    h.undo(&mut b);
    assert!(h.is_modified());
    h.redo(&mut b);
    assert!(!h.is_modified());
    let old = h.version();
    h.clear();
    assert!(!h.is_modified() && !h.can_undo());
    // The first edit of a new picture is one to save, and a save of the picture before it
    // says nothing of this one.
    h.begin("First", &b);
    paint(&mut h, &mut b, Rect::new(0, 0, 1, 1), 1);
    h.commit();
    assert!(h.is_modified());
    assert_ne!(h.version(), old);
    h.undo(&mut b);
    assert!(!h.is_modified());
}

/// What the steps take is counted, whatever size of picture each holds: undone, redone,
/// and forgotten.
#[test]
fn steps_that_change_the_size_are_counted() {
    let mut b = picture(20, 10);
    let mut h = History::new(1 << 20);
    let counted = |h: &History| h.undo.iter().chain(&h.redo).map(|s| s.change.bytes()).sum::<usize>();
    let dot = |h: &mut History, b: &mut Bitmap| {
        h.begin("Dot", b);
        paint(h, b, Rect::new(0, 0, 1, 1), 7);
        h.commit();
    };
    dot(&mut h, &mut b);
    h.begin("Enlarge", &b);
    h.replace_whole(core::mem::replace(&mut b, picture(200, 100)));
    h.commit();
    for _ in 0..2 {
        assert!(h.undo(&mut b).is_some());
        assert_eq!((b.width, h.bytes()), (20, counted(&h)));
        assert!(h.redo(&mut b).is_some());
        assert_eq!((b.width, h.bytes()), (200, counted(&h)));
    }
    h.undo(&mut b);
    // A new step forgets the undone one, and no other.
    dot(&mut h, &mut b);
    assert_eq!((h.names().count(), h.bytes()), (2, counted(&h)));
}
