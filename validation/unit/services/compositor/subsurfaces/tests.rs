// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `compositor::subsurfaces`.

use super::*;

const MAX: (i32, i32) = (1920, 1080);

#[test]
fn a_subsurface_beside_a_row_has_no_columns_of_it() {
    let place = Rect::new(300, 0, 50, 10);
    // Within, and cut at either end.
    assert_eq!(across(&place, 0, 400), Some((300, 350)));
    assert_eq!(across(&place, 310, 320), Some((310, 320)));
    assert_eq!(across(&place, 340, 400), Some((340, 350)));
    // To the right of the row, to its left, and touching it: none, and
    // never columns outside the row.
    assert_eq!(across(&place, 0, 100), None);
    assert_eq!(across(&place, 400, 500), None);
    assert_eq!(across(&place, 350, 400), None);
    assert_eq!(across(&Rect::new(10, 0, 0, 10), 0, 100), None);
}

fn buffer(w: u32, h: u32) -> Buffers<()> {
    Buffers { layout: layout(w, h, w, MAX, usize::MAX).unwrap(), memory: () }
}

#[test]
fn buffers_are_named_once() {
    let mut s = Subsurface::new(1, 2, 3);
    assert_eq!(s.attach(0, 0, buffer(10, 10)), Err(DisplayError::Invalid));
    s.attach(7, 7, buffer(10, 10)).unwrap();
    assert_eq!(s.attach(7, 7, buffer(10, 10)), Err(DisplayError::Invalid));
    // One buffer to a memory object, no more.
    let two = Buffers { layout: Layout::new(10, 10, 10, 2, MAX, usize::MAX).unwrap(), memory: () };
    assert_eq!(s.attach(8, 8, two), Err(DisplayError::Invalid));
    for name in 8..8 + BUFFERS_MAX as u32 - 1 {
        s.attach(name, u64::from(name), buffer(10, 10)).unwrap();
    }
    assert_eq!(s.attach(99, 99, buffer(10, 10)), Err(DisplayError::NoMemory));
    assert_eq!(s.bytes(), 10 * 10 * 4 * BUFFERS_MAX);
}

#[test]
fn presenting_gives_the_buffer_shown_before_back() {
    let mut s = Subsurface::new(1, 2, 3);
    s.attach(1, 1, buffer(100, 50)).unwrap();
    s.attach(2, 2, buffer(100, 50)).unwrap();
    assert_eq!(s.present(3, &[], 0), Err(DisplayError::BadBuffer));
    assert_eq!(s.present(1, &[], 0), Ok(Presented { released: None, releasing: None, resized: true }));
    assert_eq!(
        s.present(2, &[Rect::new(0, 0, 5, 5)], 0),
        Ok(Presented { released: Some(1), releasing: None, resized: false })
    );
    // The same buffer again (the client drew into it while it was shown):
    // nothing to give back.
    assert_eq!(s.present(2, &[], 0).unwrap().released, None);
    assert_eq!(s.present(1, &[], 0).unwrap().released, Some(2));
    assert_eq!(s.size(), Some((100, 50)));
}

#[test]
fn a_buffer_the_gpu_may_still_read_goes_back_once_it_does_not() {
    let mut s = Subsurface::new(1, 2, 3);
    for name in 1..=3 {
        s.attach(name, u64::from(name), buffer(100, 50)).unwrap();
    }
    s.present(1, &[], 0).unwrap();
    // A frame read buffer 1 in place, its fence 7 not yet passed: 1 goes
    // back once it has, not as 2 is presented.
    s.sampled(7);
    assert_eq!(s.present(2, &[], 6), Ok(Presented { released: None, releasing: Some((1, 7)), resized: false }));
    assert!(!s.gpu_passed(6) && s.released.is_empty());
    assert!(s.gpu_passed(7));
    assert_eq!(s.released, [1]);
    // One whose last frame is done goes back at once.
    s.sampled(8);
    assert_eq!(s.present(3, &[], 8).unwrap().released, Some(2));
    // Shown again, or detached, before it went back: nothing to give.
    s.sampled(9);
    assert_eq!(s.present(1, &[], 8).unwrap().releasing, Some((3, 9)));
    s.detach(3).unwrap();
    assert!(!s.gpu_passed(u64::MAX));
    s.released.clear();
    s.sampled(10);
    s.present(2, &[], 0).unwrap();
    s.present(1, &[], 0).unwrap();
    assert!(s.gpu_passed(u64::MAX) && s.released == [2]);
}

#[test]
fn a_buffer_detached_while_shown_stays_until_another_is_presented() {
    let mut s = Subsurface::new(1, 2, 3);
    s.attach(1, 1, buffer(100, 50)).unwrap();
    s.present(1, &[], 0).unwrap();
    s.detach(1).unwrap();
    assert_eq!(s.size(), Some((100, 50)));
    // It cannot be presented again, nor detached twice.
    assert_eq!(s.present(1, &[], 0), Err(DisplayError::BadBuffer));
    assert_eq!(s.detach(1), Err(DisplayError::BadBuffer));
    // Larger buffers come: the old one goes as the first is presented,
    // and nobody is given it back.
    s.attach(2, 2, buffer(200, 80)).unwrap();
    assert_eq!(s.bytes(), 100 * 50 * 4 + 200 * 80 * 4);
    assert_eq!(s.present(2, &[], 0), Ok(Presented { released: None, releasing: None, resized: true }));
    assert_eq!(s.bytes(), 200 * 80 * 4);
    // A buffer not shown goes at once.
    s.attach(3, 3, buffer(200, 80)).unwrap();
    s.detach(3).unwrap();
    assert_eq!(s.bytes(), 200 * 80 * 4);
}

#[test]
fn a_name_detached_but_shown_is_in_use_still() {
    let mut s = Subsurface::new(1, 2, 3);
    s.attach(1, 1, buffer(100, 50)).unwrap();
    s.present(1, &[], 0).unwrap();
    s.detach(1).unwrap();
    assert_eq!(s.attach(1, 1, buffer(10, 10)), Err(DisplayError::Invalid));
    // Free again once another is shown.
    s.attach(2, 2, buffer(10, 10)).unwrap();
    s.present(2, &[], 0).unwrap();
    assert_eq!(s.attach(1, 1, buffer(10, 10)), Ok(()));
}

#[test]
fn what_changed_is_kept_for_the_gpu() {
    let mut s = Subsurface::new(1, 2, 3);
    s.attach(1, 1, buffer(100, 50)).unwrap();
    s.attach(2, 2, buffer(100, 50)).unwrap();
    s.present(1, &[], 0).unwrap();
    assert!(s.upload_all);
    s.upload_all = false;
    s.present(2, &[Rect::new(90, 40, 50, 50)], 0).unwrap();
    assert!(!s.upload_all);
    assert_eq!(s.upload.rects(), &[Rect::new(90, 40, 10, 10)]);
    // Everything, when the client says so.
    s.present(1, &[], 0).unwrap();
    assert!(s.upload_all && s.upload.is_empty());
}

#[test]
fn placements_differ_where_they_show_differently() {
    let page = Placed { subsurface: 1, rect: Rect::new(0, 100, 800, 500), background: 0xFFFF_FFFF };
    let bar = Rect::new(400, 110, 380, 42);
    let a = Placements { placed: alloc::vec![page], overlays: alloc::vec![bar] };
    assert!(a.differences(&a.clone()).is_empty());
    // Another subsurface in the same place: there.
    let other = Placements { placed: alloc::vec![Placed { subsurface: 2, ..page }], ..a.clone() };
    assert_eq!(a.differences(&other), [page.rect, page.rect]);
    // The bar gone: where it was.
    let without = Placements { overlays: Vec::new(), ..a.clone() };
    assert_eq!(a.differences(&without), [bar]);
    assert_eq!(a.of(1), Some(&page));
    assert_eq!(a.of(2), None);
}
