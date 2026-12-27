// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `shell::agentic::layout`.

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
