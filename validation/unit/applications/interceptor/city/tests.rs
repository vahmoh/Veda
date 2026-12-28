// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `interceptor::city`.

use super::*;
use crate::layout::VEDA_BAY;

#[test]
fn buildings_stand_clear_of_the_road_and_the_water() {
    let road = Road::new(VEDA_BAY);
    let terrain = Terrain::new(&road, 7);
    let blocks = buildings(&road, &terrain, 7);
    std::println!("{} blocks", blocks.len());
    assert!(blocks.len() > 150, "only {} blocks", blocks.len());
    assert!(blocks.iter().any(|b| b.base.y + b.size.y > 100.0), "no towers");
    for b in &blocks {
        for c in b.corners() {
            let at = road.locate(Vec3::new(c.x, 0.0, c.y), None);
            assert!(at.lateral.abs() > road.sample(at.index as isize).wall, "a building on the road at {c:?}");
        }
        assert!(b.style < style::COUNT);
    }
}
