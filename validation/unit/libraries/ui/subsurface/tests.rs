// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `ui::subsurface`.

use alloc::vec::Vec;

use super::*;

const PAGE: Rect = Rect::new(0, 100, 800, 500);

/// Two buffers, the frame drawn into `back`, the other on the screen
/// once a frame was.
fn buffers(back: u8, shown: bool) -> Buffers {
    Buffers { surface: 1, back, shown: shown.then_some(1 - back) }
}

fn rects(d: &Damage) -> Vec<Rect> {
    let mut v = d.rects().to_vec();
    v.sort_by_key(|r| (r.y, r.x));
    v
}

/// Draws a frame into `back` showing the page with `over` drawn over
/// it: what was erased, where it may differ from the screen, and its
/// overlays.
fn frame(k: &mut Kept, back: u8, shown: bool, over: &[Rect]) -> (Vec<Rect>, Vec<Rect>, Vec<Rect>) {
    let tracked = k.begin(buffers(back, shown), false);
    let erase = k.show(PAGE);
    let touched = tracked.map(|area| {
        let mut d = Damage::new();
        for o in over {
            d.add(o.intersect(&area));
        }
        d
    });
    let s = k.end(touched).unwrap();
    assert_eq!(s.rect, PAGE);
    (rects(&erase), rects(&s.maybe), rects(&s.overlays))
}

/// The page shown in four frames, two in each buffer: the first frame
/// that shows it is not tracked (the canvas tracks the last frame's
/// place), so what it drew over it is taken as all of it.
fn settled() -> Kept {
    let mut k = Kept::default();
    // Both buffers hold nothing of it at first.
    assert_eq!(frame(&mut k, 0, false, &[]), (alloc::vec![PAGE], alloc::vec![PAGE], alloc::vec![PAGE]));
    assert_eq!(frame(&mut k, 1, true, &[]), (alloc::vec![PAGE], alloc::vec![PAGE], alloc::vec![]));
    // Buffer 0's first frame was not tracked: all of it is erased again.
    assert_eq!(frame(&mut k, 0, true, &[]), (alloc::vec![PAGE], alloc::vec![], alloc::vec![]));
    assert_eq!(frame(&mut k, 1, true, &[]), (alloc::vec![], alloc::vec![], alloc::vec![]));
    k
}

#[test]
fn what_was_drawn_over_it_is_overlaid_then_erased() {
    let mut k = settled();
    // A menu over the page in buffer 0, partly outside it.
    let menu = Rect::new(600, 80, 100, 200);
    let over = menu.intersect(&PAGE);
    assert_eq!(frame(&mut k, 0, true, &[menu]), (alloc::vec![], alloc::vec![over], alloc::vec![over]));
    // Buffer 1 never had it, but the screen did: it differs there.
    assert_eq!(frame(&mut k, 1, true, &[]), (alloc::vec![], alloc::vec![over], alloc::vec![]));
    // Buffer 0 is erased where the menu was.
    assert_eq!(frame(&mut k, 0, true, &[]), (alloc::vec![over], alloc::vec![], alloc::vec![]));
    assert_eq!(frame(&mut k, 1, true, &[]), (alloc::vec![], alloc::vec![], alloc::vec![]));
}

#[test]
fn frames_that_draw_nothing_over_it_cost_nothing() {
    let mut k = settled();
    for back in [0, 1, 0, 1] {
        assert_eq!(frame(&mut k, back, true, &[]), (alloc::vec![], alloc::vec![], alloc::vec![]));
    }
}

#[test]
fn another_place_surface_or_a_cleared_frame_erases_it_whole() {
    let mut k = settled();
    // Another place: and the canvas tracked the old one, so what was
    // drawn over it is not known.
    let moved = Rect::new(0, 0, 800, 600);
    k.begin(buffers(0, true), false);
    assert_eq!(rects(&k.show(moved)), [moved]);
    assert_eq!(rects(&k.end(Some(Damage::new())).unwrap().overlays), [moved]);
    // A frame without it, then it again: erased whole.
    k.begin(buffers(1, true), false);
    assert!(k.end(None).is_none());
    let tracked = k.begin(buffers(0, true), false);
    assert_eq!(tracked, None);
    assert_eq!(rects(&k.show(moved)), [moved]);
    k.end(None);
    // A new surface, whose buffers hold nothing.
    k.begin(Buffers { surface: 2, back: 0, shown: None }, false);
    assert_eq!(rects(&k.show(moved)), [moved]);
    k.end(Some(Damage::new()));
    k.begin(Buffers { surface: 2, back: 1, shown: Some(0) }, false);
    k.show(moved);
    k.end(Some(Damage::new()));
    // A frame cleared first.
    k.begin(Buffers { surface: 2, back: 0, shown: Some(1) }, true);
    assert_eq!(rects(&k.show(moved)), [moved]);
    k.end(Some(Damage::new()));
}

#[test]
fn a_second_is_erased_and_overlaid_whole_and_the_first_kept() {
    let mut k = settled();
    let menu = Rect::new(600, 80, 100, 200);
    let over = menu.intersect(&PAGE);
    let other = Rect::new(0, 620, 800, 100);
    for (back, drawn, erased) in [(0, &[menu][..], None), (1, &[], None), (0, &[], Some(over))] {
        let tracked = k.begin(buffers(back, true), false);
        assert_eq!(tracked, Some(PAGE));
        assert_eq!(rects(&k.show(PAGE)), erased.into_iter().collect::<Vec<_>>());
        // The other is erased whole each frame, whatever was drawn.
        assert_eq!(rects(&k.show(other)), [other]);
        let mut touched = Damage::new();
        for o in drawn {
            touched.add(o.intersect(&PAGE));
        }
        let s = k.end(Some(touched)).unwrap();
        assert_eq!(s.rect, PAGE);
        // Over the first, what was drawn; over the other, all of it.
        let mut overlays: Vec<Rect> = drawn.iter().map(|o| o.intersect(&PAGE)).collect();
        overlays.push(other);
        overlays.sort_by_key(|r| (r.y, r.x));
        assert_eq!(rects(&s.overlays), overlays);
    }
}

#[test]
fn outside_frames_it_is_erased_whole() {
    let mut k = Kept::default();
    assert_eq!(rects(&k.show(PAGE)), [PAGE]);
}
