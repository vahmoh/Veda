// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `compositor::buffers`.

use super::*;

const MAX: (i32, i32) = (1920, 1080);

#[test]
fn buffers_are_checked_against_their_memory() {
    let l = Layout::new(100, 50, 100, 2, MAX, 100 * 50 * 4 * 2).unwrap();
    assert_eq!((l.bytes(), l.buffer_pixels()), (40_000, 5000));
    assert_eq!(Layout::new(100, 50, 100, 2, MAX, 100 * 50 * 4 * 2 - 1), Err(DisplayError::BadBuffer));
    // Rows may be a little longer than the buffer is wide, no more.
    assert!(Layout::new(100, 50, 100 + STRIDE_SLACK, 1, MAX, usize::MAX).is_ok());
    assert!(Layout::new(100, 50, 101 + STRIDE_SLACK, 1, MAX, usize::MAX).is_err());
    assert!(Layout::new(100, 50, 99, 1, MAX, usize::MAX).is_err());
    // No buffers, too many, or larger than the screen.
    for (w, h, count) in [(100, 50, 0), (100, 50, MAX_BUFFERS + 1), (1921, 50, 1), (100, 1081, 1), (0, 50, 1)] {
        assert!(Layout::new(w, h, w, count, MAX, usize::MAX).is_err());
    }
}

#[test]
fn rows_long_enough_to_wrap_are_refused() {
    // A 1-pixel-wide buffer whose rows are a million pixels apart:
    // their product overflowed `i32` and the compositor read gigabytes
    // before the memory. Its rows are far longer than it is wide.
    assert!(Layout::new(1, 2048, 1_048_577, 2, (8192, 8192), usize::MAX).is_err());
    assert!(Layout::new(u32::MAX, u32::MAX, u32::MAX, 3, (i32::MAX, i32::MAX), usize::MAX).is_err());
}

#[test]
fn spans_stay_inside_their_buffer() {
    let l = Layout::new(10, 4, 12, 2, MAX, usize::MAX).unwrap();
    assert_eq!(l.span(0, 0, 0, 10), Some(0));
    assert_eq!(l.span(1, 2, 3, 8), Some(48 + 3 * 12 + 2));
    for (index, x, y, n) in
        [(2, 0, 0, 1), (0, 3, 0, 8), (0, -1, 0, 1), (0, 0, 4, 1), (0, 0, -1, 1), (0, 9, 0, i32::MAX)]
    {
        assert_eq!(l.span(index, x, y, n), None);
    }
    let last = l.span(1, 9, 3, 1).unwrap();
    assert!(last < l.bytes() / 4);
}

fn buffers(width: u32, height: u32, count: u8) -> Buffers<()> {
    Buffers { layout: Layout::new(width, height, width, count, MAX, usize::MAX).unwrap(), memory: () }
}

#[test]
fn attached_buffers_wait_for_their_first_present() {
    let mut s = Surface::default();
    assert_eq!(s.present(0, &[]), Err(DisplayError::BadBuffer));
    s.attach(buffers(100, 50, 2));
    assert_eq!(s.size(), None);
    assert_eq!(s.present(0, &[]), Ok(Presented { first: true, new_buffers: true }));
    assert_eq!(s.size(), Some((100, 50)));
    // Resized: the new buffers wait while the old are shown.
    s.attach(buffers(200, 80, 2));
    assert_eq!((s.size(), s.bytes()), (Some((100, 50)), 100 * 50 * 8 + 200 * 80 * 8));
    assert_eq!(s.present(1, &[]), Ok(Presented { first: false, new_buffers: true }));
    assert_eq!((s.size(), s.shown().map(|(_, i)| i)), (Some((200, 80)), Some(1)));
    assert_eq!(s.bytes(), 200 * 80 * 8);
    // An index of the buffers presented.
    assert_eq!(s.present(2, &[]), Err(DisplayError::BadBuffer));
}

#[test]
fn what_changed_is_kept_for_the_gpu() {
    let mut s = Surface::default();
    s.attach(buffers(100, 50, 2));
    s.present(0, &[]).unwrap();
    s.upload_all = false;
    s.present(1, &[Rect::new(90, 40, 50, 50)]).unwrap();
    assert!(!s.upload_all);
    assert_eq!(s.upload.rects(), &[Rect::new(90, 40, 10, 10)]);
    // New buffers: all of it.
    s.attach(buffers(100, 50, 2));
    s.present(0, &[Rect::new(0, 0, 1, 1)]).unwrap();
    assert!(s.upload_all && s.upload.is_empty());
}
