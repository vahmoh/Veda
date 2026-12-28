// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `interceptor::groundmesh`.

use super::*;
use crate::layout::VEDA_BAY;
use crate::road::{HEADWALL_THICKNESS, Road};

fn faces_up(m: &Mesh, idx: &[u32]) -> (usize, usize) {
    let (mut up, mut down) = (0, 0);
    for t in idx.chunks(3) {
        let (a, b, c) = (m.vertices[t[0] as usize].pos, m.vertices[t[1] as usize].pos, m.vertices[t[2] as usize].pos);
        let n = (b - a).cross(c - a);
        if n.y > 1e-3 {
            up += 1;
        } else if n.y < -1e-3 {
            down += 1;
        }
    }
    (up, down)
}

#[test]
fn ground_and_sea_face_up() {
    let road = Road::new(VEDA_BAY);
    let t = Terrain::new(&road, 7);
    let chunks = ground_chunks(&t);
    assert!(chunks.len() > 50, "{} chunks", chunks.len());
    for c in &chunks {
        for idx in [&c.fine, &c.coarse] {
            let (up, down) = faces_up(&c.mesh, idx);
            assert!(up > 0 && down == 0, "{up} up, {down} down");
        }
        assert!(c.coarse.len() < c.fine.len() / 8);
        // The skirts face away from the chunk's middle.
        for t in c.fine.chunks(3) {
            let (a, b, cc) = (
                c.mesh.vertices[t[0] as usize].pos,
                c.mesh.vertices[t[1] as usize].pos,
                c.mesh.vertices[t[2] as usize].pos,
            );
            let n = (b - a).cross(cc - a);
            if n.y.abs() < 1e-3 && n.length() > 1e-3 {
                let out = Vec2::new(a.x - c.center.x, a.z - c.center.z);
                assert!(Vec2::new(n.x, n.z).dot(out) > 0.0, "a skirt facing in");
            }
        }
    }
    let sea = sea(&t);
    let all: Vec<u32> = sea.indices.clone();
    let (up, down) = faces_up(&sea, &all);
    assert!(up > 100 && down == 0, "{up} up, {down} down");
}

/// The ground's triangles (not the skirts) at the fine or the coarse
/// level whose corners are all within `r` of `p` on the ground.
fn ground_near(chunks: &[GroundChunk], coarse: bool, p: Vec2, r: f32) -> Vec<[Vec3; 3]> {
    let mut out = Vec::new();
    for c in chunks {
        for t in (if coarse { &c.coarse } else { &c.fine }).chunks(3) {
            let v = [t[0], t[1], t[2]].map(|i| c.mesh.vertices[i as usize].pos);
            if (v[1] - v[0]).cross(v[2] - v[0]).y != 0.0 && v.iter().all(|q| q.xz().distance(p) < r) {
                out.push(v);
            }
        }
    }
    out
}

/// The height of the ground of `tris` at `p`.
fn height_at(tris: &[[Vec3; 3]], p: Vec2) -> Option<f32> {
    tris.iter().find_map(|&[a, b, c]| {
        let (a2, b2, c2) = (a.xz(), b.xz(), c.xz());
        let area = (b2 - a2).perp_dot(c2 - a2);
        let u = (c2 - b2).perp_dot(p - b2) / area;
        let v = (a2 - c2).perp_dot(p - c2) / area;
        let w = 1.0 - u - v;
        (u >= -1e-4 && v >= -1e-4 && w >= -1e-4).then_some(a.y * u + b.y * v + c.y * w)
    })
}

#[test]
fn the_road_into_a_tunnel_is_open() {
    let road = Road::new(VEDA_BAY);
    let t = Terrain::new(&road, 7);
    let chunks = ground_chunks(&t);
    let portals = road.portals();
    assert_eq!(portals.len(), 2, "the tunnel's two mouths");
    for portal in &portals {
        let ring = road.samples()[portal.index];
        let s = portal.index as f32 * road.spacing();
        let tris = ground_near(&chunks, false, ring.pos.xz(), 80.0);
        // Through the mouth, across the tunnel's width: the ground is
        // under the road before the headwall, over the roof behind it.
        for d in (-40..=40).map(|d| d as f32) {
            if (-1.0..=HEADWALL_THICKNESS + 1.0).contains(&d) {
                continue;
            }
            for x in (-9..=9).map(|x| x as f32) {
                let p = road.point(s + d * portal.inward, x);
                let g = height_at(&tris, p.xz()).expect("a hole in the ground");
                if d < 0.0 {
                    assert!(g < p.y - 0.2, "the ground {:.1} m over the road, {d} m from a mouth", g - p.y);
                } else {
                    assert!(g > p.y + 8.0, "the ground {:.1} m over the road, {d} m into a mouth", g - p.y);
                }
            }
        }
    }
}

#[test]
fn the_ground_is_whole_but_where_a_headwall_hides_its_cut() {
    let road = Road::new(VEDA_BAY);
    let t = Terrain::new(&road, 7);
    let chunks = ground_chunks(&t);
    // Edges by their ends, as exactly as the ends are.
    let key = |p: Vec3| [p.x.to_bits(), p.y.to_bits(), p.z.to_bits()];
    let point = |k: [u32; 3]| Vec3::from_array(k.map(f32::from_bits));
    for c in t.cuts() {
        let middle = c.point(0.0);
        for coarse in [false, true] {
            let mut edges = BTreeMap::new();
            for tri in ground_near(&chunks, coarse, middle, 140.0) {
                for (a, b) in [(tri[0], tri[1]), (tri[1], tri[2]), (tri[2], tri[0])] {
                    *edges.entry((key(a).min(key(b)), key(a).max(key(b)))).or_insert(0) += 1;
                }
            }
            let mut cut = 0.0;
            for ((a, b), n) in edges {
                let (a, b) = (point(a), point(b));
                assert!(n <= 2, "an edge of {n} triangles");
                // Away from the edge of the patch, an edge of one
                // triangle is on the cut, within its reach.
                if n == 1 && a.xz().distance(middle) < 70.0 && b.xz().distance(middle) < 70.0 {
                    for p in [a, b] {
                        assert!(c.along(p.xz()).abs() < 1e-3, "a crack {:.2} m off the cut", c.along(p.xz()));
                        assert!(c.across(p.xz()).abs() < c.reach() + 1e-3, "the cut beyond its reach");
                    }
                    cut += a.xz().distance(b.xz());
                }
            }
            // Both sides of the cut, from end to end.
            assert!((cut - 4.0 * c.reach()).abs() < 0.01, "{cut} m of cut edges");
        }
    }
}
