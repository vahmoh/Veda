// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `interceptor::mesh`.

use super::*;

#[test]
fn cuboid_faces_point_out_and_wind_counter_clockwise() {
    let m = cuboid(Vec3::new(-1.0, 0.0, -2.0), Vec3::new(1.0, 3.0, 2.0), [0; 4]);
    assert_eq!(m.vertices.len(), 24);
    assert_eq!(m.indices.len(), 36);
    for t in m.indices.chunks(3) {
        let (a, b, c) = (m.vertices[t[0] as usize], m.vertices[t[1] as usize], m.vertices[t[2] as usize]);
        let face = (b.pos - a.pos).cross(c.pos - a.pos).normalize();
        assert!(face.dot(a.normal) > 0.99, "a triangle facing {face:?}, normal {:?}", a.normal);
    }
    assert_eq!(m.bounds(), (Vec3::new(-1.0, 0.0, -2.0), Vec3::new(1.0, 3.0, 2.0)));
}

#[test]
fn lathe_and_sphere_face_out() {
    // A capped cylinder, and a sphere.
    for m in [lathe(&[(1.0, 0.0), (1.0, 2.0)], 12, true, [0; 4]), sphere(2.0, 8, 12, [0; 4])] {
        let center = (m.bounds().0 + m.bounds().1) * 0.5;
        for t in m.indices.chunks(3) {
            let (a, b, c) = (m.vertices[t[0] as usize], m.vertices[t[1] as usize], m.vertices[t[2] as usize]);
            let face = (b.pos - a.pos).cross(c.pos - a.pos);
            if face.length() < 1e-6 {
                continue;
            }
            let mid = (a.pos + b.pos + c.pos) / 3.0;
            assert!(face.dot(mid - center) > 0.0, "a triangle facing in");
        }
    }
}

#[test]
fn bytes_have_the_stride() {
    let m = cuboid(Vec3::ZERO, Vec3::ONE, [1, 2, 3, 4]);
    let b = m.vertex_bytes();
    assert_eq!(b.len(), m.vertices.len() * STRIDE);
    assert_eq!(&b[32..36], &[1, 2, 3, 4]);
}
