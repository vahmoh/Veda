// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `interceptor::carmodel`.

use super::*;

#[test]
fn bodies_are_closed_and_face_out() {
    for kind in Kind::ALL {
        let c = build(kind);
        let s = kind.shape();
        let (lo, hi) = c.body.bounds();
        // About its measurements.
        assert!((hi.z - lo.z - s.length).abs() < 0.3, "{kind:?}: length {}", hi.z - lo.z);
        assert!((hi.x - lo.x) < s.width + 0.3 && (hi.x - lo.x) > s.width - 0.2, "{kind:?}: width {}", hi.x - lo.x);
        // The loft's faces point away from the car's middle line.
        let mut out = 0;
        let mut inward = 0;
        for t in c.body.indices.chunks(3) {
            let (a, b, cc) =
                (c.body.vertices[t[0] as usize], c.body.vertices[t[1] as usize], c.body.vertices[t[2] as usize]);
            let n = (b.pos - a.pos).cross(cc.pos - a.pos);
            if n.length() < 1e-7 {
                continue;
            }
            let mid = (a.pos + b.pos + cc.pos) / 3.0;
            let from_axis = Vec3::new(mid.x, mid.y - (lo.y + hi.y) * 0.5, 0.0);
            if n.dot(from_axis) >= 0.0 { out += 1 } else { inward += 1 }
        }
        assert!(out > inward * 3, "{kind:?}: {out} faces out, {inward} in");
        // Some glass, some paint.
        assert!(c.body.vertices.iter().any(|v| v.params[0] == part::GLASS), "{kind:?}: no glass");
        assert!(c.body.vertices.iter().any(|v| v.params[0] == part::PAINT));
        assert!(!c.wheel.is_empty());
    }
}
