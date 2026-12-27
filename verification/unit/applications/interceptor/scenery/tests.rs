// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `interceptor::scenery`.

use super::*;
use crate::world::World;

#[test]
fn trees_grow_off_the_road_and_the_bridge_stands_over_the_water() {
    let w = World::new();
    let trees = &w.trees;
    let pines = trees.iter().filter(|t| t.kind == TreeKind::Pine).count();
    std::println!("{} trees ({} pines)", trees.len(), pines);
    assert!(trees.len() > 800 && pines > 100 && pines < trees.len());
    for t in trees {
        let at = w.road.locate(t.base, None);
        let (_, wall) = w.road.widths(at.s);
        assert!(at.lateral.abs() > wall + 2.5, "a tree on the road");
        assert!(!w.terrain.is_water(t.base.x, t.base.z), "a tree in the sea");
    }
    let (mesh, beacons, lights) = bridge(&w.road);
    std::println!(
        "the bridge: {} triangles, {} beacons, {} lights",
        mesh.indices.len() / 3,
        beacons.len(),
        lights.len()
    );
    assert_eq!(beacons.len(), 4);
    assert!(lights.len() > 20 && mesh.indices.len() > 1000);
    for b in &beacons {
        assert!(b.y > 60.0 && w.terrain.is_water(b.x, b.z), "a tower at {b:?}");
    }
    std::println!("{} billboards, {} neon signs", w.billboards.len(), w.neons.len());
    assert!(w.billboards.len() >= 6 && w.neons.len() >= 3);
    for b in &w.billboards {
        let at = w.road.locate(b.base, None);
        let (_, wall) = w.road.widths(at.s);
        assert!(at.lateral.abs() > wall + 3.0, "a billboard on the road");
    }
    for n in &w.neons {
        assert!(n.base.y > 40.0, "a neon sign low at {:?}", n.base);
    }
    assert!(!neon_mesh().indices.is_empty() && board_face_mesh().indices.len() == 6);
}
