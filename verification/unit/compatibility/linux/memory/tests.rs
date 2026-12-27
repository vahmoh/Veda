// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `linux_compatibility::memory`.

use super::*;

fn map(areas: &[(u64, u64)]) -> Map {
    let mut m = Map { areas: BTreeMap::new(), brk: (0, 0) };
    for &(s, e) in areas {
        let kind = Kind::Mapped { anonymous: true, shared: false };
        m.areas.insert(s, Area { end: e, prot: PROT_READ, kind, inherit: 0 });
    }
    m
}

#[test]
fn changing_splits_the_areas_it_reaches() {
    let mut m = map(&[(0x1000, 0x5000), (0x6000, 0x8000)]);
    m.change(0x2000, 0x7000, |a| a.prot = PROT_READ | PROT_WRITE);
    let left: Vec<(u64, u64, u32)> = m.areas.iter().map(|(s, a)| (*s, a.end, a.prot)).collect();
    let rw = PROT_READ | PROT_WRITE;
    assert_eq!(
        left,
        [(0x1000, 0x2000, PROT_READ), (0x2000, 0x5000, rw), (0x6000, 0x7000, rw), (0x7000, 0x8000, PROT_READ)]
    );
}

#[test]
fn a_child_has_no_area_kept_from_it() {
    let mut m = map(&[(0x1000, 0x5000), (0x6000, 0x8000)]);
    m.change(0x2000, 0x3000, |a| a.inherit |= inherit_flags::OMIT);
    m.change(0x6000, 0x8000, |a| a.inherit |= inherit_flags::ZERO);
    m.forked();
    let left: Vec<(u64, u64)> = m.areas.iter().map(|(s, a)| (*s, a.end)).collect();
    assert_eq!(left, [(0x1000, 0x2000), (0x3000, 0x5000), (0x6000, 0x8000)]);
}

#[test]
fn the_break_grows_only_an_area_like_its_new_memory() {
    let rw = PROT_READ | PROT_WRITE;
    let mut m = map(&[]);
    m.break_grown(0x1000, 0x2000);
    m.break_grown(0x2000, 0x3000);
    // Not after memory the program protected otherwise, or wiped for a
    // child.
    m.change(0x2000, 0x3000, |a| a.prot = PROT_READ);
    m.break_grown(0x3000, 0x4000);
    m.change(0x3000, 0x4000, |a| a.prot = rw | PROT_EXEC);
    m.break_grown(0x4000, 0x5000);
    m.change(0x4000, 0x5000, |a| a.inherit = inherit_flags::ZERO);
    m.break_grown(0x5000, 0x6000);
    m.break_grown(0x6000, 0x7000);
    let left: Vec<(u64, u64, u32, usize)> = m.areas.iter().map(|(s, a)| (*s, a.end, a.prot, a.inherit)).collect();
    assert_eq!(
        left,
        [
            (0x1000, 0x2000, rw, 0),
            (0x2000, 0x3000, PROT_READ, 0),
            (0x3000, 0x4000, rw | PROT_EXEC, 0),
            (0x4000, 0x5000, rw, inherit_flags::ZERO),
            (0x5000, 0x7000, rw, 0),
        ]
    );
}

#[test]
fn an_area_grown_in_place_is_one_area() {
    // Grown in place twice, as `mremap` grows it: one area, like the
    // one it grew from, which holds the whole, as `mremap` needs of a
    // range.
    let mut m = map(&[(0x1000, 0x2000), (0x5000, 0x6000)]);
    m.change(0x1000, 0x2000, |a| a.inherit = inherit_flags::ZERO);
    m.grown(0x1000, 0x3000);
    m.grown(0x1000, 0x4000);
    let whole = m.holding(0x1000, 0x4000).map(|(s, a)| (s, a.end, a.prot, a.inherit));
    assert_eq!(whole, Some((0x1000, 0x4000, PROT_READ, inherit_flags::ZERO)));
    let left: Vec<(u64, u64)> = m.areas.iter().map(|(s, a)| (*s, a.end)).collect();
    assert_eq!(left, [(0x1000, 0x4000), (0x5000, 0x6000)]);
    // Areas side by side do not hold a range together.
    assert!(map(&[(0x1000, 0x2000), (0x2000, 0x3000)]).holding(0x1000, 0x3000).is_none());
}

#[test]
fn gaps_are_what_no_area_has() {
    let m = map(&[(0x1000, 0x3000), (0x3000, 0x4000), (0x6000, 0x8000)]);
    assert_eq!(m.gaps(0x1000, 0x4000), []);
    assert_eq!(m.gaps(0x2000, 0x7000), [(0x4000, 0x6000)]);
    assert_eq!(m.gaps(0, 0x9000), [(0, 0x1000), (0x4000, 0x6000), (0x8000, 0x9000)]);
    assert_eq!(m.gaps(0x4000, 0x5000), [(0x4000, 0x5000)]);
    assert_eq!(m.gaps(0x5000, 0x5000), []);
    assert!(m.covers(0x1000, 0x4000) && m.covers(0x7000, 0x8000) && !m.covers(0x3000, 0x5000));
}

#[test]
fn an_empty_range_reaches_no_area() {
    // What `mremap` to the same length unmaps after the range: nothing.
    let mut m = map(&[(0x1000, 0x5000)]);
    m.cut(0x2000, 0x2000);
    m.change(0x3000, 0x3000, |a| a.prot = PROT_READ | PROT_WRITE);
    assert!(m.pieces(0x2000, 0x2000).is_empty());
    let left: Vec<(u64, u64, u32)> = m.areas.iter().map(|(s, a)| (*s, a.end, a.prot)).collect();
    assert_eq!(left, [(0x1000, 0x5000, PROT_READ)]);
}

#[test]
fn cutting_splits_the_areas_it_reaches() {
    let mut m = map(&[(0x1000, 0x5000), (0x6000, 0x8000)]);
    m.cut(0x2000, 0x7000);
    let left: Vec<(u64, u64)> = m.areas.iter().map(|(s, a)| (*s, a.end)).collect();
    assert_eq!(left, [(0x1000, 0x2000), (0x7000, 0x8000)]);
}

#[test]
fn pieces_and_coverage() {
    let m = map(&[(0x1000, 0x3000), (0x3000, 0x4000), (0x6000, 0x8000)]);
    assert_eq!(m.pieces(0x2000, 0x7000), [(0x2000, 0x3000), (0x3000, 0x4000), (0x6000, 0x7000)]);
    assert!(m.covers(0x1000, 0x4000));
    assert!(!m.covers(0x1000, 0x7000));
    assert!(!m.covers(0x0, 0x2000));
}
