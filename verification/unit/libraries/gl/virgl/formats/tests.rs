// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `gl::virgl::formats`.

use super::*;
use crate::backend::{Attrib, AttribType};

#[test]
fn color_renderable_formats_are_the_tables() {
    use Format::*;
    for f in [Rgbx8Unorm, Rgba8Srgb, R11G11B10Float, Rgba16Float, Rgbx16Float, Rg32Sint, Rgb10A2Uint, D16Unorm, S8Uint]
    {
        assert!(gl_renderable(f), "{f:?}");
    }
    for f in [Rgbx8Srgb, Rgb9E5Float, Rgbx32Float, L8Unorm, Rgba8Snorm, Rgbx8Uint] {
        assert!(!gl_renderable(f), "{f:?}");
    }
}

#[test]
fn vertex_formats_count_up_their_families() {
    let attrib = |ty, size, normalized, integer| Attrib {
        buffer: None,
        offset: 0,
        stride: 4,
        size,
        ty,
        normalized,
        integer,
        divisor: 0,
        current: [0; 4],
    };
    // Values of `enum virgl_formats`.
    let cases = [
        (attrib(AttribType::Float, 4, false, false), 31),
        (attrib(AttribType::Float, 2, false, false), 29),
        (attrib(AttribType::UnsignedByte, 4, true, false), 67),
        (attrib(AttribType::UnsignedByte, 4, false, false), 72),
        (attrib(AttribType::Short, 2, true, false), 57),
        (attrib(AttribType::Fixed, 4, false, false), 90),
        (attrib(AttribType::HalfFloat, 4, false, false), 94),
        (attrib(AttribType::Byte, 4, false, true), 184),
        (attrib(AttribType::UnsignedInt, 4, false, true), 196),
        (attrib(AttribType::Int2101010Rev, 4, true, false), 173),
    ];
    for (a, want) in cases {
        assert_eq!(vertex_format(&a), want, "{:?} x{}", a.ty, a.size);
    }
}
