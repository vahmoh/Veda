// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `interceptor::terrain`.

use super::*;
use crate::layout::VEDA_BAY;

#[test]
fn the_ground_meets_the_road_and_the_bay_is_water() {
    let road = Road::new(VEDA_BAY);
    let t = Terrain::new(&road, 7);
    // Under the road (but in the tunnel and on the bridge) the ground
    // is just below the surface.
    for (k, s) in road.samples().iter().enumerate().step_by(5) {
        if matches!(s.section, Section::Tunnel | Section::Bridge) {
            continue;
        }
        for lateral in [-6.0, 0.0, 6.0] {
            let p = road.point(k as f32 * road.spacing(), lateral);
            let g = t.height(p.x, p.z);
            assert!(
                g < p.y - 0.2 && g > p.y - 3.0,
                "sample {k} ({:?}): ground {g:.1} under road {:.1}",
                s.section,
                p.y
            );
        }
    }
    // The middle of the bay is water, the city north of the avenue
    // land, the ocean south of the coast water.
    assert!(t.is_water(0.0, 100.0));
    assert!(!t.is_water(0.0, -900.0));
    assert!(t.is_water(300.0, 1200.0));
    // Over the tunnel there is a hill.
    let mid = road.samples().iter().position(|s| s.section == Section::Tunnel).unwrap() + 60;
    let p = road.samples()[mid].pos;
    assert!(t.height(p.x, p.z) > p.y + 12.0, "only {:.1} m over the tunnel", t.height(p.x, p.z) - p.y);
}

#[test]
fn the_cuts_at_the_tunnels_mouths_are_inside_their_headwalls() {
    use crate::road::{HEADWALL_FOOT, PORTAL_DEPTH};
    let road = Road::new(VEDA_BAY);
    let t = Terrain::new(&road, 7);
    let portals = road.portals();
    assert_eq!(t.cuts().len(), 2);
    let depth = road.section_depths();
    // The headwall is as wide as the tunnel's ring, which is no
    // narrower than its stretch's.
    let tunnel = Section::Tunnel.profile();
    for (c, portal) in t.cuts().iter().zip(&portals) {
        assert!(depth[portal.index] >= PORTAL_DEPTH - road.spacing());
        let ring = road.samples()[portal.index];
        let into = ring.forward * portal.inward;
        let reach = tunnel.wall + HEADWALL_REACH;
        // Where the ground meets the cut, either side: in the slab of
        // the headwall, under its top, and not in its opening (under
        // the road before the cut, over the roof behind it). Past the
        // cut's ends, the same either side, under the headwall's top.
        for k in -40..=40 {
            let x = k as f32 / 40.0 * reach;
            let p = c.point(x);
            let (before, behind) = c.heights(x);
            for (h, past) in [(before, false), (behind, true)] {
                let q = Vec3::new(p.x, h, p.y) - ring.pos;
                let (d, across, up) = (q.dot(into), q.dot(ring.right), q.dot(ring.up));
                assert!(up < HEADWALL_TOP - 0.2, "the ground at {up:.1} m on the headwall, {x:.1} m across");
                if x.abs() > c.reach() {
                    assert_eq!(before, behind, "a step past the cut's end, {x:.1} m across");
                    continue;
                }
                assert!(d > 0.1 && d < HEADWALL_THICKNESS - 0.1, "the cut {d:.2} m into the headwall");
                assert!(across.abs() < reach - 0.5, "the cut beyond the headwall, {across:.1} m across");
                assert!(up > -HEADWALL_FOOT, "the ground {up:.1} m under the headwall's foot");
                if across.abs() < ring.wall {
                    assert!(if past { up > 7.6 } else { up < 0.0 }, "the ground in the opening, {up:.1} m up");
                }
            }
        }
    }
}
