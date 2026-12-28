// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `interceptor::lamps`.

use super::*;
use crate::layout::VEDA_BAY;

#[test]
fn lamps_line_the_road_and_stand_off_the_tarmac() {
    let road = Road::new(VEDA_BAY);
    let lamps = place(&road);
    assert!(lamps.len() > 150, "{} lamps", lamps.len());
    assert!(lamps.iter().any(|l| l.kind == Kind::Ceiling));
    assert!(lamps.iter().any(|l| l.kind == Kind::Double));
    for l in &lamps {
        if l.kind == Kind::Post {
            let at = road.locate(l.base, None);
            let (paved, _) = road.widths(at.s);
            assert!(at.lateral.abs() > paved, "a post on the tarmac at {:?}", l.base);
            assert!(l.heads[0].y > l.base.y + 8.0);
        }
    }
}

#[test]
fn a_tunnels_lights_hang_under_its_roof() {
    let road = Road::new(VEDA_BAY);
    let depth = road.section_depths();
    for l in place(&road).iter().filter(|l| l.kind == Kind::Ceiling) {
        let at = road.locate(l.base, None);
        let roofed = road.roofed(&depth, at.index) && road.roofed(&depth, at.index + 1);
        assert!(roofed, "a tunnel's light outside its roof, {:.0} m along the road", at.s);
    }
}
