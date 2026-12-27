// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `interceptor::roadmesh`.

use super::*;
use crate::layout::VEDA_BAY;

#[test]
fn chunks_cover_the_road_and_face_up() {
    let road = Road::new(VEDA_BAY);
    let chunks = chunks(&road);
    assert_eq!(chunks.len(), road.len().div_ceil(CHUNK));
    let quads: usize = chunks.iter().map(|c| c.tarmac.indices.len() / 6).sum();
    assert_eq!(quads, road.len() * 5);
    for c in &chunks {
        for t in c.tarmac.indices.chunks(3) {
            let (a, b, cc) =
                (c.tarmac.vertices[t[0] as usize], c.tarmac.vertices[t[1] as usize], c.tarmac.vertices[t[2] as usize]);
            let face = (b.pos - a.pos).cross(cc.pos - a.pos);
            assert!(face.y > 0.0, "the tarmac faces down");
        }
        assert!(!c.sides.is_empty());
        // Every side face faces the way its vertices' normals say.
        for t in c.sides.indices.chunks(3) {
            let (a, b, cc) =
                (c.sides.vertices[t[0] as usize], c.sides.vertices[t[1] as usize], c.sides.vertices[t[2] as usize]);
            let face = (b.pos - a.pos).cross(cc.pos - a.pos);
            if face.length() > 1e-6 {
                assert!(face.normalize().dot(a.normal) > 0.0, "a side face facing away from its normal");
            }
        }
        for v in c.tarmac.vertices.iter().chain(&c.sides.vertices) {
            assert!(v.pos.distance(c.center) <= c.radius + 0.01);
        }
    }
}
