// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of the rest of the pipeline: uniform blocks, transform feedback,
//! queries, points and lines, clipping, sync objects.

use std::format;
use std::string::String;

use super::*;

fn floats(c: &mut Context, p: u32, name: &str, size: i32, data: &[f32]) {
    buffer_f32(c, gl::ARRAY_BUFFER, data);
    let loc = c.get_attrib_location(p, name);
    assert!(loc >= 0, "no attribute {name}");
    c.vertex_attrib_pointer(loc as u32, size, gl::FLOAT, false, 0, 0);
    c.enable_vertex_attrib_array(loc as u32);
}

fn screen(c: &mut Context, p: u32) {
    floats(c, p, "pos", 2, &[-1.0, -1.0, 1.0, -1.0, -1.0, 1.0, -1.0, 1.0, 1.0, -1.0, 1.0, 1.0]);
}

#[test]
fn uniform_blocks_use_std140() {
    let mut c = context(1, 1);
    let p = program(
        &mut c,
        "#version 300 es
        in vec2 pos; void main() { gl_Position = vec4(pos, 0, 1); }",
        "#version 300 es
        precision highp float;
        layout(std140) uniform Params { float scale; vec3 tint; float extra[2]; mat2 m; };
        out vec4 color;
        void main() { color = vec4(tint * scale, extra[1] + m[1][0]); }",
    );
    c.use_program(p);
    screen(&mut c, p);
    let index = c.get_uniform_block_index(p, "Params");
    assert_ne!(index, gl::INVALID_INDEX);
    let mut size = [0];
    c.get_active_uniform_blockiv(p, index, gl::UNIFORM_BLOCK_DATA_SIZE, &mut size);
    // scale 0, tint 16 (vec3 aligned to 16), extra at 32 with stride 16,
    // m at 64 (columns 16 apart): 96 bytes.
    assert_eq!(size[0], 96);
    let names = ["tint", "extra[0]", "m"];
    let idx = c.get_uniform_indices(p, &names);
    let mut offsets = [0; 3];
    c.get_active_uniformsiv(p, &idx, gl::UNIFORM_OFFSET, &mut offsets);
    assert_eq!(offsets, [16, 32, 64]);
    let mut strides = [0; 3];
    c.get_active_uniformsiv(p, &idx, gl::UNIFORM_ARRAY_STRIDE, &mut strides);
    assert_eq!(strides[1], 16);
    let mut data = [0f32; 24];
    data[0] = 0.5; // scale
    data[4..7].copy_from_slice(&[1.0, 0.5, 0.25]); // tint
    data[12] = 0.125; // extra[1] at 48
    data[20] = 0.25; // m[1][0] at 64 + 16
    let ub = buffer_f32(&mut c, gl::UNIFORM_BUFFER, &data);
    c.uniform_block_binding(p, index, 3);
    c.bind_buffer_base(gl::UNIFORM_BUFFER, 3, ub);
    c.draw_arrays(gl::TRIANGLES, 0, 6);
    no_error(&mut c);
    assert_close(&px(&read_rgba(&mut c, 1, 1), 1, 0, 0), &[128, 64, 32, 96]);
    // A range that is not aligned is refused.
    c.bind_buffer_range(gl::UNIFORM_BUFFER, 0, ub, 4, 16);
    assert_eq!(c.get_error(), gl::INVALID_VALUE);
}

/// Draws a screen with as many uniform blocks as each stage may have, no two
/// of them shared, and a buffer for each. Returns what its pixels are: every
/// block has an amount to add.
pub(super) fn draw_with_all_uniform_blocks(c: &mut Context) -> [u8; 4] {
    let most = c.get_integer(gl::MAX_VERTEX_UNIFORM_BLOCKS) as u32;
    assert_eq!(c.get_integer(gl::MAX_COMBINED_UNIFORM_BLOCKS) as u32, 2 * most);
    let blocks = |stage: &str| -> String {
        (0..most).map(|i| format!("layout(std140) uniform {stage}{i} {{ vec4 {stage}m{i}; }};\n")).collect()
    };
    let sum = |stage: &str, part: &str| -> String { (0..most).map(|i| format!(" + {stage}m{i}.{part}")).collect() };
    let p = program(
        c,
        &format!(
            "#version 300 es\nin vec2 pos; out vec2 q;\n{}
            void main() {{ gl_Position = vec4(pos, 0, 1); q = vec2(0){}; }}",
            blocks("a"),
            sum("a", "xy")
        ),
        &format!(
            "#version 300 es\nprecision highp float; in vec2 q; out vec4 o;\n{}
            void main() {{ o = vec4(q, vec2(0){}); }}",
            blocks("b"),
            sum("b", "zw")
        ),
    );
    c.use_program(p);
    screen(c, p);
    let mut total = [0u8; 4];
    for (at, stage) in [(0, "a"), (1, "b")] {
        for i in 0..most {
            let block = c.get_uniform_block_index(p, &format!("{stage}{i}"));
            assert_ne!(block, gl::INVALID_INDEX);
            // What the stage does not read would show.
            let mut data = [9.0; 4];
            for (part, amount) in [i as u8 + 1, 2 * at as u8 + 1].into_iter().enumerate() {
                data[2 * at + part] = f32::from(amount) / 255.0;
                total[2 * at + part] += amount;
            }
            let buffer = buffer_f32(c, gl::UNIFORM_BUFFER, &data);
            let unit = at as u32 * most + i;
            c.uniform_block_binding(p, block, unit);
            c.bind_buffer_base(gl::UNIFORM_BUFFER, unit, buffer);
        }
    }
    c.draw_arrays(gl::TRIANGLES, 0, 6);
    no_error(c);
    total
}

#[test]
fn each_stage_has_uniform_blocks_of_its_own() {
    let mut c = context(1, 1);
    let want = draw_with_all_uniform_blocks(&mut c);
    assert_close(&px(&read_rgba(&mut c, 1, 1), 1, 0, 0), &want);
}

/// A uniform block's array read at indices computed in a loop that breaks
/// and continues, as a shader walking a list of lights does.
#[test]
fn uniform_block_arrays_indexed_in_loops() {
    let mut c = context(1, 1);
    let p = program(
        &mut c,
        "#version 300 es
        in vec2 pos; void main() { gl_Position = vec4(pos, 0, 1); }",
        "#version 300 es
        precision highp float;
        layout(std140) uniform Frame { mat4 m; vec4 header; vec4 lights[12]; };
        out vec4 color;
        void main() {
            vec3 sum = vec3(0.0);
            int count = int(header.x);
            for (int i = 0; i < 4; i++) {
                if (i >= count) {
                    break;
                }
                vec4 at = lights[i * 3];
                if (at.w < 0.5) {
                    continue;
                }
                sum += lights[i * 3 + 1].rgb * lights[i * 3 + 2].w;
            }
            color = vec4(sum, 1.0);
        }",
    );
    c.use_program(p);
    screen(&mut c, p);
    let index = c.get_uniform_block_index(p, "Frame");
    let mut data = [0f32; 16 + 4 + 48];
    data[16] = 3.0; // three lights
    let light = |data: &mut [f32], i: usize, on: f32, color: [f32; 3], k: f32| {
        let at = 20 + i * 12;
        data[at + 3] = on;
        data[at + 4..at + 7].copy_from_slice(&color);
        data[at + 11] = k;
    };
    light(&mut data, 0, 1.0, [0.25, 0.0, 0.0], 1.0);
    // Off: skipped by the `continue`.
    light(&mut data, 1, 0.0, [0.0, 1.0, 0.0], 1.0);
    light(&mut data, 2, 1.0, [0.0, 0.0, 1.0], 0.5);
    // Beyond the count: never read.
    light(&mut data, 3, 1.0, [0.0, 1.0, 0.0], 1.0);
    let ub = buffer_f32(&mut c, gl::UNIFORM_BUFFER, &data);
    c.uniform_block_binding(p, index, 0);
    c.bind_buffer_base(gl::UNIFORM_BUFFER, 0, ub);
    c.draw_arrays(gl::TRIANGLES, 0, 6);
    no_error(&mut c);
    assert_close(&px(&read_rgba(&mut c, 1, 1), 1, 0, 0), &[64, 0, 128, 255]);
}

#[test]
fn uniforms_are_kept_per_draw() {
    // Uniform changes between recorded draws do not reach earlier ones.
    let mut c = context(2, 1);
    let p = program(
        &mut c,
        "#version 300 es
        in vec2 pos; void main() { gl_Position = vec4(pos, 0, 1); }",
        "#version 300 es
        precision mediump float; uniform vec4 u; out vec4 color; void main() { color = u; }",
    );
    c.use_program(p);
    screen(&mut c, p);
    let u = c.get_uniform_location(p, "u");
    c.enable(gl::SCISSOR_TEST);
    for x in 0..2 {
        c.scissor(x, 0, 1, 1);
        c.uniform4f(u, x as f32, 1.0 - x as f32, 0.0, 1.0);
        c.draw_arrays(gl::TRIANGLES, 0, 6);
    }
    let img = read_rgba(&mut c, 2, 1);
    assert_eq!(px(&img, 2, 0, 0), [0, 255, 0, 255]);
    assert_eq!(px(&img, 2, 1, 0), [255, 0, 0, 255]);
}

#[test]
fn transform_feedback_records_vertices() {
    let mut c = context(1, 1);
    let v = c.create_shader(gl::VERTEX_SHADER);
    c.shader_source(
        v,
        &["#version 300 es
        in float x; out float doubled; out vec2 pair; flat out int id;
        void main() { gl_Position = vec4(0); doubled = 2.0 * x; pair = vec2(x, -x); id = gl_VertexID; }"],
    );
    c.compile_shader(v);
    let f = c.create_shader(gl::FRAGMENT_SHADER);
    c.shader_source(
        f,
        &["#version 300 es
        precision mediump float; out vec4 color; void main() { color = vec4(1); }"],
    );
    c.compile_shader(f);
    let p = c.create_program();
    c.attach_shader(p, v);
    c.attach_shader(p, f);
    c.transform_feedback_varyings(p, &["pair", "doubled", "id"], gl::INTERLEAVED_ATTRIBS);
    c.link_program(p);
    assert_eq!(c.get_programiv(p, gl::LINK_STATUS), 1, "{}", c.get_program_info_log(p));
    assert_eq!(c.get_programiv(p, gl::TRANSFORM_FEEDBACK_VARYINGS), 3);
    c.use_program(p);
    floats(&mut c, p, "x", 1, &[1.0, 2.0, 3.0, 4.0, 5.0]);
    let out = c.gen_buffer();
    c.bind_buffer_base(gl::TRANSFORM_FEEDBACK_BUFFER, 0, out);
    c.buffer_data_size(gl::TRANSFORM_FEEDBACK_BUFFER, 4 * 4 * 6, gl::STREAM_READ);
    let q = c.gen_query();
    c.begin_query(gl::TRANSFORM_FEEDBACK_PRIMITIVES_WRITTEN, q);
    c.enable(gl::RASTERIZER_DISCARD);
    c.begin_transform_feedback(gl::POINTS);
    // Only POINTS may be drawn, and no indexed draws.
    c.draw_arrays(gl::LINES, 0, 2);
    assert_eq!(c.get_error(), gl::INVALID_OPERATION);
    c.draw_arrays(gl::POINTS, 1, 4);
    no_error(&mut c);
    // Overflow: 4 recorded of 6, 3 more do not fit.
    c.draw_arrays(gl::POINTS, 0, 3);
    assert_eq!(c.get_error(), gl::INVALID_OPERATION);
    c.end_transform_feedback();
    c.end_query(gl::TRANSFORM_FEEDBACK_PRIMITIVES_WRITTEN);
    c.disable(gl::RASTERIZER_DISCARD);
    no_error(&mut c);
    assert_eq!(c.get_query_objectuiv(q, gl::QUERY_RESULT), 4);
    let bytes = c.map_buffer_range(gl::TRANSFORM_FEEDBACK_BUFFER, 0, 4 * 4 * 4, gl::MAP_READ_BIT).unwrap().to_vec();
    c.unmap_buffer(gl::TRANSFORM_FEEDBACK_BUFFER);
    let w = |i: usize| u32::from_le_bytes([bytes[4 * i], bytes[4 * i + 1], bytes[4 * i + 2], bytes[4 * i + 3]]);
    let f = |i: usize| f32::from_bits(w(i));
    // Each vertex: pair.x, pair.y, doubled, id.
    for (k, x) in [2.0f32, 3.0, 4.0, 5.0].iter().enumerate() {
        assert_eq!([f(4 * k), f(4 * k + 1), f(4 * k + 2)], [*x, -*x, 2.0 * x]);
        assert_eq!(w(4 * k + 3), k as u32 + 1);
    }
}

#[test]
fn separate_feedback_buffers() {
    let mut c = context(1, 1);
    let v = c.create_shader(gl::VERTEX_SHADER);
    c.shader_source(
        v,
        &["#version 300 es
        in vec2 p; out float a; out float b;
        void main() { gl_Position = vec4(p, 0, 1); a = p.x; b = p.y; }"],
    );
    c.compile_shader(v);
    let f = c.create_shader(gl::FRAGMENT_SHADER);
    c.shader_source(
        f,
        &["#version 300 es
        precision mediump float; out vec4 color; void main() { color = vec4(1); }"],
    );
    c.compile_shader(f);
    let p = c.create_program();
    c.attach_shader(p, v);
    c.attach_shader(p, f);
    c.transform_feedback_varyings(p, &["b", "a"], gl::SEPARATE_ATTRIBS);
    c.link_program(p);
    c.use_program(p);
    floats(&mut c, p, "p", 2, &[0.1, 0.2, 0.3, 0.4, 0.5, 0.6]);
    let (ba, bb) = (c.gen_buffer(), c.gen_buffer());
    for (i, b) in [ba, bb].into_iter().enumerate() {
        c.bind_buffer_base(gl::TRANSFORM_FEEDBACK_BUFFER, i as u32, b);
        c.buffer_data_size(gl::TRANSFORM_FEEDBACK_BUFFER, 12, gl::STREAM_READ);
    }
    // The triangle is still rasterized (the 1x1 framebuffer is unaffected).
    c.begin_transform_feedback(gl::TRIANGLES);
    c.draw_arrays(gl::TRIANGLES, 0, 3);
    c.end_transform_feedback();
    no_error(&mut c);
    let read = |c: &mut Context, b: u32| {
        c.bind_buffer(gl::COPY_READ_BUFFER, b);
        let v = c.map_buffer_range(gl::COPY_READ_BUFFER, 0, 12, gl::MAP_READ_BIT).unwrap().to_vec();
        c.unmap_buffer(gl::COPY_READ_BUFFER);
        v.chunks(4).map(|x| f32::from_le_bytes([x[0], x[1], x[2], x[3]])).collect::<Vec<_>>()
    };
    assert_eq!(read(&mut c, ba), [0.2, 0.4, 0.6]);
    assert_eq!(read(&mut c, bb), [0.1, 0.3, 0.5]);
}

/// A GPU's driver leaves out of a shader what makes no difference, and the
/// attributes only that reads: here one the fragment shader does not look at,
/// and one that is multiplied by zero.
#[test]
fn attributes_without_effect_leave_the_others_in_place() {
    let mut c = context(4, 1);
    let p = program(
        &mut c,
        "#version 300 es
        layout(location = 0) in vec4 a_ignored;
        layout(location = 1) in vec4 a_zero;
        layout(location = 2) in vec4 a_color;
        layout(location = 3) in float a_middle;
        out vec4 ignored;
        out vec4 color;
        void main() {
            ignored = a_ignored;
            color = a_color + a_zero * 0.0;
            gl_Position = vec4((float(gl_VertexID) + a_middle) * 0.5 - 1.0, 0.0, 0.0, 1.0);
            gl_PointSize = 1.0;
        }",
        "#version 300 es
        precision mediump float;
        in vec4 ignored;
        in vec4 color;
        out vec4 o;
        void main() { o = color; }",
    );
    c.use_program(p);
    c.vertex_attrib4f(0, 3.0, 3.0, 3.0, 3.0);
    c.vertex_attrib4f(1, 5.0, 5.0, 5.0, 5.0);
    let colors: [u8; 16] = [255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255];
    let b = c.gen_buffer();
    c.bind_buffer(gl::ARRAY_BUFFER, b);
    c.buffer_data(gl::ARRAY_BUFFER, &colors, gl::STATIC_DRAW);
    c.vertex_attrib_pointer(2, 4, gl::UNSIGNED_BYTE, true, 0, 0);
    c.enable_vertex_attrib_array(2);
    c.vertex_attrib4f(3, 0.5, 0.0, 0.0, 1.0);
    c.draw_arrays(gl::POINTS, 0, 4);
    no_error(&mut c);
    assert_eq!(read_rgba(&mut c, 4, 1), colors);
}

/// A vertex shader that reads as many attributes as there are, and many
/// uniforms: a GPU's registers have to do for both, and for what the shader
/// computes.
#[test]
fn every_attribute_is_read_beside_many_uniforms() {
    if on_virgl() {
        // Mesa's driver for Intel GPUs, where it is the host's, ends its
        // process at them; the one Veda builds is patched.
        std::println!("skipped: the host's own driver has to manage these");
        return;
    }
    for (attributes, uniforms) in [(14, 224), (15, 128), (16, 120), (16, 224)] {
        let mut c = context(1, 1);
        assert!(attributes <= c.get_integer(gl::MAX_VERTEX_ATTRIBS));
        let list = |n: i32, f: &dyn Fn(i32) -> String| (0..n).map(f).collect::<String>();
        let p = program(
            &mut c,
            &format!(
                "#version 300 es
                {} uniform vec4 u[{uniforms}]; out vec4 sum;
                void main() {{
                    sum = vec4(0); {} {}
                    gl_Position = vec4(gl_VertexID == 1 ? 3 : -1, gl_VertexID == 2 ? 3 : -1, 0, 1);
                }}",
                list(attributes, &|i| format!("layout(location = {i}) in vec4 a{i};\n")),
                list(attributes, &|i| format!("sum += a{i};\n")),
                list(uniforms, &|i| format!("sum += u[{i}];\n")),
            ),
            "#version 300 es
            precision highp float; in vec4 sum; out vec4 color; void main() { color = sum / 255.0; }",
        );
        c.use_program(p);
        let mut want = [0; 4];
        let mut add = |v: [i32; 4]| {
            want = std::array::from_fn(|k| want[k] + v[k]);
            v.map(|x| x as f32)
        };
        for i in 0..attributes {
            let [x, y, z, w] = add([i % 5, i % 2, 0, 1]);
            c.vertex_attrib4f(i as u32, x, y, z, w);
        }
        let values: Vec<f32> =
            (0..uniforms).flat_map(|i| add([i % 2, i / 64 % 2, i % 3 / 2, i32::from(i % 7 == 0)])).collect();
        let u = c.get_uniform_location(p, "u");
        c.uniformfv(u, 4, &values);
        c.draw_arrays(gl::TRIANGLES, 0, 3);
        no_error(&mut c);
        let got = px(&read_rgba(&mut c, 1, 1), 1, 0, 0);
        assert_eq!(got.map(i32::from), want, "{attributes} attributes, {uniforms} uniforms");
    }
}

#[test]
fn attributes_of_every_type_reach_the_shader() {
    /// Vertices: each component takes every pattern in one of them.
    const N: usize = 8;
    // Zero, one, the largest and smallest numbers with and without a sign,
    // and some between.
    let bytes = [0, 1, 0xFF, 0x80, 0x81, 0x7F, 0x55, 0xA9];
    let shorts = [0, 1, 0xFFFF, 0x8000, 0x8001, 0x7FFF, 0x5555, 0xA9C3];
    let words = [0, 1, u32::MAX, 1 << 31, (1 << 31) + 1, i32::MAX as u32, 0x5555_5555, 0xA9C3_1234];
    // 0, 1, -2.5, the largest, the smallest not a denormal one, and so on.
    let halves = [0, 0x3C00, 0xC100, 0x7BFF, 0x0400, 0xFBFF, 0x3555, 0x8400];
    let floats = [0.0f32, 1.0, -2.5, f32::MAX, f32::MIN_POSITIVE, f32::MIN, 1.0 / 3.0, -1e-30].map(f32::to_bits);
    let half = |x: u32| {
        let (exponent, fraction) = ((x >> 10 & 31) as i32, f64::from(x & 0x3FF));
        let sign = if x >> 15 == 0 { 1.0 } else { -1.0 };
        if exponent == 0 { 0.0 } else { sign * (1.0 + fraction / 1024.0) * f64::from(exponent - 15).exp2() }
    };
    // Each type: its bytes, the patterns, and what a pattern stands for: the
    // number, and the largest one, which normalizing makes 1.
    type Value<'a> = &'a dyn Fn(u32) -> f64;
    let types: [(u32, usize, [u32; N], Value<'_>, f64); 9] = [
        (gl::BYTE, 1, bytes, &|x| f64::from(x as i8), 127.0),
        (gl::UNSIGNED_BYTE, 1, bytes, &|x| f64::from(x), 255.0),
        (gl::SHORT, 2, shorts, &|x| f64::from(x as i16), 32767.0),
        (gl::UNSIGNED_SHORT, 2, shorts, &|x| f64::from(x), 65535.0),
        (gl::INT, 4, words, &|x| f64::from(x as i32), 2_147_483_647.0),
        (gl::UNSIGNED_INT, 4, words, &|x| f64::from(x), 4_294_967_295.0),
        (gl::HALF_FLOAT, 2, halves, &half, 1.0),
        (gl::FLOAT, 4, floats, &|x| f64::from(f32::from_bits(x)), 1.0),
        (gl::FIXED, 4, words, &|x| f64::from(x as i32) / 65536.0, 1.0),
    ];
    let mut c = context(1, 1);
    let captured = c.gen_buffer();
    c.bind_buffer_base(gl::TRANSFORM_FEEDBACK_BUFFER, 0, captured);
    c.buffer_data_size(gl::TRANSFORM_FEEDBACK_BUFFER, 16 * N, gl::STREAM_READ);
    let source = c.gen_buffer();
    c.bind_buffer(gl::ARRAY_BUFFER, source);
    c.enable_vertex_attrib_array(0);
    // What the shader gets of the attribute as it is set.
    let fetch = |c: &mut Context, p: u32, data: &[u8]| -> Vec<[u32; 4]> {
        c.use_program(p);
        c.buffer_data(gl::ARRAY_BUFFER, data, gl::STREAM_DRAW);
        c.begin_transform_feedback(gl::POINTS);
        c.draw_arrays(gl::POINTS, 0, N as i32);
        c.end_transform_feedback();
        no_error(c);
        let bytes = c.map_buffer_range(gl::TRANSFORM_FEEDBACK_BUFFER, 0, 16 * N, gl::MAP_READ_BIT).unwrap().to_vec();
        c.unmap_buffer(gl::TRANSFORM_FEEDBACK_BUFFER);
        let words: Vec<u32> = bytes.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b)).collect();
        words.as_chunks::<4>().0.to_vec()
    };
    let shader = |c: &mut Context, vector: &str| {
        let vs = format!(
            "#version 300 es
            layout(location = 0) in {vector} a; flat out {vector} v;
            void main() {{ v = a; gl_Position = vec4(0.0, 0.0, 0.0, 1.0); gl_PointSize = 1.0; }}"
        );
        capturing(c, &vs, "void main() { o = vec4(1.0); }", &["v"], gl::INTERLEAVED_ATTRIBS)
    };
    let programs = [shader(&mut c, "vec4"), shader(&mut c, "ivec4"), shader(&mut c, "uvec4")];
    let near = |got: u32, want: f64| (f64::from(f32::from_bits(got)) - want).abs() <= want.abs() * 1e-6;
    for (ty, size, patterns, value, largest) in types {
        let pattern = |vertex: usize, i: usize| patterns[(vertex + 3 * i) % N];
        for components in 1..=4 {
            // One vertex after the other, and with room before and between
            // them.
            for (offset, stride) in [(0, 0), (8, 24)] {
                let step = if stride == 0 { components * size } else { stride };
                let mut data = std::vec![0xEEu8; offset + step * N];
                for vertex in 0..N {
                    for i in 0..components {
                        let at = offset + vertex * step + i * size;
                        data[at..at + size].copy_from_slice(&pattern(vertex, i).to_le_bytes()[..size]);
                    }
                }
                for normalized in [false, true] {
                    c.vertex_attrib_pointer(0, components as i32, ty, normalized, stride as i32, offset);
                    for (vertex, got) in fetch(&mut c, programs[0], &data).into_iter().enumerate() {
                        let want: [f64; 4] = std::array::from_fn(|i| match value(pattern(vertex, i)) {
                            _ if i >= components => f64::from(u8::from(i == 3)),
                            x if normalized && largest != 1.0 => (x / largest).max(-1.0),
                            x => x,
                        });
                        let what = format!("{components} of {ty:#x}, normalized: {normalized}, every {step} bytes");
                        let ok = got.iter().zip(want).all(|(g, w)| near(*g, w));
                        assert!(ok, "{what}, vertex {vertex}: {:?} != {want:?}", got.map(f32::from_bits));
                    }
                }
                if matches!(ty, gl::HALF_FLOAT | gl::FLOAT | gl::FIXED) {
                    continue;
                }
                let signed = matches!(ty, gl::BYTE | gl::SHORT | gl::INT);
                c.vertex_attrib_i_pointer(0, components as i32, ty, stride as i32, offset);
                for (vertex, got) in fetch(&mut c, programs[if signed { 1 } else { 2 }], &data).into_iter().enumerate()
                {
                    let want: [u32; 4] = std::array::from_fn(|i| {
                        if i < components { value(pattern(vertex, i)) as i64 as u32 } else { u32::from(i == 3) }
                    });
                    assert_eq!(got, want, "{components} of {ty:#x} as integers, every {step} bytes, vertex {vertex}");
                }
            }
        }
    }
    // Three of ten bits and one of two, in one word.
    let fields: [[i32; 4]; N] = [
        [0, 0, 0, 0],
        [1, 2, 3, 1],
        [1023, 512, 511, 2],
        [512, 511, 1023, 3],
        [511, 1023, 512, 0],
        [513, 100, 900, 1],
        [300, 700, 5, 2],
        [1000, 1, 513, 3],
    ];
    let packed: Vec<u8> =
        fields.iter().flat_map(|f| (f[0] | f[1] << 10 | f[2] << 20 | f[3] << 30).to_le_bytes()).collect();
    for signed in [false, true] {
        let ty = if signed { gl::INT_2_10_10_10_REV } else { gl::UNSIGNED_INT_2_10_10_10_REV };
        for normalized in [false, true] {
            c.vertex_attrib_pointer(0, 4, ty, normalized, 0, 0);
            for (field, got) in fields.iter().zip(fetch(&mut c, programs[0], &packed)) {
                let want: [f64; 4] = std::array::from_fn(|i| {
                    let range = if i == 3 { 4 } else { 1024 };
                    let x = if signed && field[i] >= range / 2 { field[i] - range } else { field[i] };
                    let largest = if signed { range / 2 - 1 } else { range - 1 };
                    if normalized { (f64::from(x) / f64::from(largest)).max(-1.0) } else { f64::from(x) }
                });
                let ok = got.iter().zip(want).all(|(g, w)| near(*g, w));
                assert!(ok, "{ty:#x}, normalized: {normalized}: {:?} != {want:?}", got.map(f32::from_bits));
            }
        }
    }
}

/// Links a program that captures `names`, with a fragment shader reading
/// `read` of what the vertex shader passes.
fn capturing(c: &mut Context, vs: &str, read: &str, names: &[&str], mode: u32) -> u32 {
    let v = c.create_shader(gl::VERTEX_SHADER);
    c.shader_source(v, &[vs]);
    c.compile_shader(v);
    assert_eq!(c.get_shaderiv(v, gl::COMPILE_STATUS), 1, "{}", c.get_shader_info_log(v));
    let f = c.create_shader(gl::FRAGMENT_SHADER);
    c.shader_source(f, &["#version 300 es\nprecision highp float; out vec4 o;", read]);
    c.compile_shader(f);
    assert_eq!(c.get_shaderiv(f, gl::COMPILE_STATUS), 1, "{}", c.get_shader_info_log(f));
    let p = c.create_program();
    c.attach_shader(p, v);
    c.attach_shader(p, f);
    c.transform_feedback_varyings(p, names, mode);
    c.link_program(p);
    assert_eq!(c.get_programiv(p, gl::LINK_STATUS), 1, "{}", c.get_program_info_log(p));
    c.use_program(p);
    p
}

/// Fixed-point arrays (`GL_FIXED`) give a draw the elements it reads,
/// however far apart its indices are, and each at its own rate per
/// instance; also where the host fetches only floats (virgl's).
#[test]
fn fixed_point_arrays_are_read_wherever_draws_read_them() {
    let mut c = context(4, 4);
    let p = program(
        &mut c,
        "#version 300 es
        layout(location = 0) in vec2 pos; layout(location = 1) in float across; layout(location = 2) in vec3 color;
        out vec3 v; void main() { gl_Position = vec4(pos.x + across, pos.y, 0.0, 1.0); v = color; }",
        "#version 300 es
        precision mediump float; in vec3 v; out vec4 o; void main() { o = vec4(v, 1.0); }",
    );
    c.use_program(p);
    let array = |c: &mut Context, location: u32, size: i32, values: &[f32]| {
        let data: Vec<u8> = values.iter().flat_map(|x| ((x * 65536.0) as i32).to_le_bytes()).collect();
        let b = c.gen_buffer();
        c.bind_buffer(gl::ARRAY_BUFFER, b);
        c.buffer_data(gl::ARRAY_BUFFER, &data, gl::STATIC_DRAW);
        c.vertex_attrib_pointer(location, size, gl::FIXED, false, 0, 0);
        c.enable_vertex_attrib_array(location);
    };
    let indices = c.gen_buffer();
    c.bind_buffer(gl::ELEMENT_ARRAY_BUFFER, indices);
    let image = |c: &mut Context| {
        no_error(c);
        let img = read_rgba(c, 4, 4);
        c.clear(gl::COLOR_BUFFER_BIT);
        [0, 1, 2, 3].map(|x| px(&img, 4, x, 2))
    };
    let (black, red, green) = ([0, 0, 0, 0], [255, 0, 0, 255], [0, 255, 0, 255]);

    // The corners of a triangle over everything, far apart among others.
    let mut corners = [5.0; 2 * 300];
    for (i, corner) in [(7, [-1.0, -1.0]), (150, [3.0, -1.0]), (299, [-1.0, 3.0])] {
        corners[2 * i..][..2].copy_from_slice(&corner);
    }
    array(&mut c, 0, 2, &corners);
    c.vertex_attrib4f(2, 1.0, 0.0, 0.0, 1.0);
    let far = [7u16, 150, 299].map(u16::to_le_bytes).concat();
    c.buffer_data(gl::ELEMENT_ARRAY_BUFFER, &far, gl::STATIC_DRAW);
    c.draw_elements(gl::TRIANGLES, 3, gl::UNSIGNED_SHORT, 0);
    assert_eq!(image(&mut c), [red; 4]);

    // No vertex at all: every index begins another primitive.
    c.enable(gl::PRIMITIVE_RESTART_FIXED_INDEX);
    c.buffer_data(gl::ELEMENT_ARRAY_BUFFER, &[0xFF; 6], gl::STATIC_DRAW);
    c.draw_elements(gl::TRIANGLES, 3, gl::UNSIGNED_SHORT, 0);
    assert_eq!(image(&mut c), [black; 4]);
    c.disable(gl::PRIMITIVE_RESTART_FIXED_INDEX);

    // Four instances of a column, each further across, in colors of which
    // each does for two.
    array(&mut c, 0, 2, &[-1.0, -1.0, -0.5, -1.0, -1.0, 1.0, -0.5, 1.0]);
    array(&mut c, 1, 1, &[0.0, 0.5, 1.0, 1.5]);
    c.vertex_attrib_divisor(1, 1);
    array(&mut c, 2, 3, &[1.0, 0.0, 0.0, 0.0, 1.0, 0.0]);
    c.vertex_attrib_divisor(2, 2);
    c.draw_arrays_instanced(gl::TRIANGLE_STRIP, 0, 4, 4);
    assert_eq!(image(&mut c), [red, red, green, green]);
}

/// OpenGL ES 3.0 lets elements be any distance apart, and GPUs do not.
#[test]
fn vertices_are_read_from_however_far_apart_they_are() {
    for stride in [2048, 2052, 4096, 70_000] {
        let mut c = context(3, 1);
        let p = program(
            &mut c,
            "#version 300 es
            layout(location = 0) in vec2 pos; layout(location = 1) in vec3 shade; out vec3 v;
            void main() { v = shade; gl_Position = vec4(pos, 0, 1); gl_PointSize = 1.0; }",
            "#version 300 es
            precision highp float; in vec3 v; out vec4 color; void main() { color = vec4(v, 1); }",
        );
        c.use_program(p);
        // A point for each pixel after two that are not drawn: a place, and
        // three bytes of color.
        let points: [([f32; 2], [u8; 3]); 5] = [
            ([0.0, 0.0], [9, 9, 9]),
            ([0.0, 0.0], [8, 8, 8]),
            ([-2.0 / 3.0, 0.0], [255, 0, 1]),
            ([0.0, 0.0], [0, 255, 2]),
            ([2.0 / 3.0, 0.0], [3, 4, 255]),
        ];
        let mut data = vec![0; 4 * stride + 11];
        for (i, (place, color)) in points.into_iter().enumerate() {
            let at = i * stride;
            data[at..at + 4].copy_from_slice(&place[0].to_le_bytes());
            data[at + 4..at + 8].copy_from_slice(&place[1].to_le_bytes());
            data[at + 8..at + 11].copy_from_slice(&color);
        }
        let b = c.gen_buffer();
        c.bind_buffer(gl::ARRAY_BUFFER, b);
        c.buffer_data(gl::ARRAY_BUFFER, &data, gl::STATIC_DRAW);
        c.vertex_attrib_pointer(0, 2, gl::FLOAT, false, stride as i32, 0);
        c.vertex_attrib_pointer(1, 3, gl::UNSIGNED_BYTE, true, stride as i32, 8);
        c.enable_vertex_attrib_array(0);
        c.enable_vertex_attrib_array(1);
        let want = [255, 0, 1, 255, 0, 255, 2, 255, 3, 4, 255, 255];
        c.draw_arrays(gl::POINTS, 2, 3);
        no_error(&mut c);
        assert_eq!(read_rgba(&mut c, 3, 1), want, "{stride} bytes apart");
        // By their numbers, and one for each instance.
        c.clear(gl::COLOR_BUFFER_BIT);
        let indices = c.gen_buffer();
        c.bind_buffer(gl::ELEMENT_ARRAY_BUFFER, indices);
        c.buffer_data(gl::ELEMENT_ARRAY_BUFFER, &[4, 2, 3], gl::STATIC_DRAW);
        c.draw_elements(gl::POINTS, 3, gl::UNSIGNED_BYTE, 0);
        assert_eq!(read_rgba(&mut c, 3, 1), want, "{stride} bytes apart, by indices");
        c.clear(gl::COLOR_BUFFER_BIT);
        for loc in [0, 1] {
            c.vertex_attrib_divisor(loc, 1);
        }
        c.draw_arrays_instanced(gl::POINTS, 0, 1, 5);
        no_error(&mut c);
        assert_eq!(read_rgba(&mut c, 3, 1), want, "{stride} bytes apart, by instances");
    }
}

/// Hosts take a range of a buffer to record into that has something in it,
/// and whole numbers of four bytes.
#[test]
fn feedback_goes_on_until_a_buffer_of_any_size_is_full() {
    let mut c = context(1, 1);
    let vs = "#version 300 es
        in vec2 p; out vec2 two; out float one;
        void main() { two = p; one = p.x + p.y; gl_Position = vec4(4.0 * p - 1.0, 0, 1); }";
    let read = "in vec2 two; void main() { o = vec4(1, 0, 1, 1); }";
    let p = capturing(&mut c, vs, read, &["two", "one"], gl::SEPARATE_ATTRIBS);
    let points = [0.0f32, 0.0, 1.0, 0.0, 0.0, 1.0];
    // Three vertices fill them, but for bytes that hold no number.
    for more in [0, 1, 2, 3] {
        floats(&mut c, p, "p", 2, &points);
        let buffers = [24, 12].map(|bytes| (c.gen_buffer(), bytes));
        for (i, (b, bytes)) in (0..).zip(buffers) {
            c.bind_buffer_base(gl::TRANSFORM_FEEDBACK_BUFFER, i, b);
            c.buffer_data(gl::TRANSFORM_FEEDBACK_BUFFER, &vec![0xEE; bytes + more], gl::STREAM_READ);
        }
        c.clear(gl::COLOR_BUFFER_BIT);
        c.begin_transform_feedback(gl::TRIANGLES);
        c.draw_arrays(gl::TRIANGLES, 0, 3);
        // Nothing of less than a triangle is recorded, or drawn.
        c.draw_arrays(gl::TRIANGLES, 0, 2);
        c.draw_arrays(gl::TRIANGLES, 0, 0);
        no_error(&mut c);
        c.draw_arrays(gl::TRIANGLES, 0, 3);
        assert_eq!(c.get_error(), gl::INVALID_OPERATION);
        c.end_transform_feedback();
        assert_eq!(read_rgba(&mut c, 1, 1), [255, 0, 255, 255]);
        for ((b, bytes), want) in buffers.into_iter().zip([&points[..], &[0.0, 1.0, 1.0]]) {
            c.bind_buffer(gl::COPY_READ_BUFFER, b);
            let got = c.map_buffer_range(gl::COPY_READ_BUFFER, 0, bytes + more, gl::MAP_READ_BIT).unwrap().to_vec();
            c.unmap_buffer(gl::COPY_READ_BUFFER);
            let mut want: Vec<u8> = want.iter().flat_map(|x| x.to_le_bytes()).collect();
            want.resize(bytes + more, 0xEE);
            assert_eq!(got, want, "with {more} bytes more");
        }
        no_error(&mut c);
    }
}

#[test]
fn feedback_of_every_shape() {
    // Varyings share the registers that pass them, so what is captured of
    // one may begin or end inside a register, and go on in the next: beside
    // what the fragment shader reads, what only the capture does, and what
    // neither does.
    let vs = "#version 300 es
        in vec4 p; out float one; out vec3 three; out mat2x3 m; flat out ivec2 whole; out vec2 list[3];
        out vec4 unused[9]; flat out uint bits; out vec3 seen;
        void main() {
            one = p.x; three = p.xyz * 2.0; m = mat2x3(p.x, p.y, p.z, p.w, 0.5, 0.25);
            whole = ivec2(p.xy) - 7; for (int i = 0; i < 3; i++) list[i] = p.zw + float(i);
            for (int i = 0; i < 9; i++) unused[i] = p * float(i);
            bits = 0xFF800001u + uint(p.x); seen = p.wzy; gl_Position = vec4(p.xy * 0.01, 0.0, 1.0); gl_PointSize = 1.0;
        }";
    let read = "in vec3 seen; flat in ivec2 whole; void main() { o = vec4(seen * float(whole.x), 1.0); }";
    let values = |v: &[f32; 4]| -> Vec<(&str, Vec<u32>)> {
        let f = |x: &[f32]| x.iter().map(|x| x.to_bits()).collect::<Vec<u32>>();
        let i = |x: f32| (x as i32 - 7) as u32;
        std::vec![
            ("three", f(&[v[0] * 2.0, v[1] * 2.0, v[2] * 2.0])),
            ("bits", std::vec![0xFF80_0001 + v[0] as u32]),
            ("seen", f(&[v[3], v[2], v[1]])),
            ("list[1]", f(&[v[2] + 1.0, v[3] + 1.0])),
            ("m", f(&[v[0], v[1], v[2], v[3], 0.5, 0.25])),
            ("gl_Position", f(&[v[0] * 0.01, v[1] * 0.01, 0.0, 1.0])),
            ("whole", std::vec![i(v[0]), i(v[1])]),
            ("one", f(&[v[0]])),
        ]
    };
    let points: [[f32; 4]; 3] = [[1.0, 2.0, 3.0, 4.0], [10.0, 20.0, 30.0, 40.0], [5.0, 6.0, 7.0, 8.0]];
    let mut c = context(1, 1);
    let words = |c: &mut Context, buffer: u32, n: usize| -> Vec<u32> {
        c.bind_buffer(gl::COPY_READ_BUFFER, buffer);
        let bytes = c.map_buffer_range(gl::COPY_READ_BUFFER, 0, n * 4, gl::MAP_READ_BIT).unwrap().to_vec();
        c.unmap_buffer(gl::COPY_READ_BUFFER);
        bytes.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b)).collect()
    };
    let capture = |c: &mut Context, p: u32, sizes: &[usize]| -> Vec<u32> {
        floats(c, p, "p", 4, points.as_flattened());
        let buffers: Vec<u32> = sizes.iter().map(|_| c.gen_buffer()).collect();
        for (i, (&b, n)) in buffers.iter().zip(sizes).enumerate() {
            c.bind_buffer_base(gl::TRANSFORM_FEEDBACK_BUFFER, i as u32, b);
            c.buffer_data_size(gl::TRANSFORM_FEEDBACK_BUFFER, n * 4 * points.len(), gl::STREAM_READ);
        }
        c.begin_transform_feedback(gl::POINTS);
        c.draw_arrays(gl::POINTS, 0, points.len() as i32);
        c.end_transform_feedback();
        no_error(c);
        buffers
    };
    // All of them, one after the other.
    let names: Vec<&str> = values(&points[0]).iter().map(|(n, _)| *n).collect();
    let p = capturing(&mut c, vs, read, &names, gl::INTERLEAVED_ATTRIBS);
    let size: usize = values(&points[0]).iter().map(|(_, v)| v.len()).sum();
    let buffers = capture(&mut c, p, &[size]);
    let got = words(&mut c, buffers[0], size * points.len());
    let want: Vec<u32> = points.iter().flat_map(|v| values(v).into_iter().flat_map(|(_, w)| w)).collect();
    assert_eq!(got, want);
    // Four at a time, each in a buffer of its own (which takes no more than
    // four components).
    let small: Vec<&str> = names.into_iter().filter(|n| *n != "m").collect();
    for names in small.chunks(4) {
        let p = capturing(&mut c, vs, read, names, gl::SEPARATE_ATTRIBS);
        let of = |v: &[f32; 4], name: &str| values(v).into_iter().find(|(n, _)| *n == name).unwrap().1;
        let sizes: Vec<usize> = names.iter().map(|n| of(&points[0], n).len()).collect();
        let buffers = capture(&mut c, p, &sizes);
        for ((name, b), n) in names.iter().zip(buffers).zip(sizes) {
            let want: Vec<u32> = points.iter().flat_map(|v| of(v, name)).collect();
            assert_eq!(words(&mut c, b, n * points.len()), want, "{name}");
        }
    }
}

/// How deep [`nested_branches_run_as_written`]'s branches go: past what the
/// GPU's renderer follows (`glsl::tgsi::MAX_BRANCHES`).
const NEST: i32 = 36;

/// Its shader's code from the branch at `k` on: of each other one the branch
/// taken goes on, of the rest the one not taken, and each does something
/// after what is inside it.
fn nested_code(k: i32) -> std::string::String {
    if k == NEST {
        return "if (x % 7 == i) continue; if (x % 11 == 3) break; s += 100;".into();
    }
    let inner = nested_code(k + 1);
    if k % 2 == 0 {
        std::format!("if (x >= {k}) {{ s += {k}; {inner} s = (s * 3 + {k}) & 1023; }} else s += 2;\n")
    } else {
        std::format!("if (x == {k}) s ^= 21; else {{ s += {k}; {inner} s = (s * 5 + {k}) & 1023; }}\n")
    }
}

/// What that does to `s` in the loop's turn `i`; `Break(true)` for a
/// `continue`, `Break(false)` for a `break`.
fn nested(k: i32, x: i32, i: i32, s: &mut i32) -> std::ops::ControlFlow<bool> {
    use std::ops::ControlFlow::{Break, Continue};
    if k == NEST {
        if x % 7 == i {
            return Break(true);
        }
        if x % 11 == 3 {
            return Break(false);
        }
        *s += 100;
    } else if k % 2 == 0 && x < k {
        *s += 2;
    } else if k % 2 == 1 && x == k {
        *s ^= 21;
    } else {
        *s += k;
        nested(k + 1, x, i, s)?;
        *s = (*s * if k % 2 == 0 { 3 } else { 5 } + k) & 1023;
    }
    Continue(())
}

#[test]
fn nested_branches_run_as_written() {
    // Deeper than TGSI's interpreter follows, the branches go side by side,
    // each under a flag: every path through them must still do what the
    // source says, in its order, however a loop goes on or ends inside.
    let width = 96;
    let mut c = context(width, 1);
    let p = program(
        &mut c,
        "#version 300 es\nin vec2 pos; void main() { gl_Position = vec4(pos, 0.0, 1.0); }",
        &std::format!(
            "#version 300 es\nprecision highp float; precision highp int; out vec4 o;\n\
             void main() {{ int x = int(gl_FragCoord.x); int s = x;\n\
             for (int i = 0; i < 4; i++) {{ s += i;\n{} s += 3; }}\n\
             o = vec4(float(s & 255), float(s >> 8), 0.0, 255.0) / 255.0; }}",
            nested_code(0)
        ),
    );
    c.use_program(p);
    screen(&mut c, p);
    c.draw_arrays(gl::TRIANGLES, 0, 6);
    let mut want = Vec::new();
    for x in 0..width as i32 {
        let mut s = x;
        for i in 0..4 {
            s += i;
            match nested(0, x, i, &mut s) {
                std::ops::ControlFlow::Continue(()) => s += 3,
                std::ops::ControlFlow::Break(true) => {}
                std::ops::ControlFlow::Break(false) => break,
            }
        }
        want.push(s);
    }
    let got: Vec<i32> = read_rgba(&mut c, width, 1).chunks(4).map(|p| i32::from(p[0]) | i32::from(p[1]) << 8).collect();
    assert_eq!(got, want);
}

#[test]
fn the_longest_shaders_run() {
    // Every line of it needs the one before. Mesa's compilers call
    // themselves once for each such step, in threads of their own and in
    // the one that draws: the longest shader that links must have room on
    // the stacks these have in the renderer (8 MiB, as elsewhere on Linux).
    if on_softpipe() {
        return std::println!("skipped: softpipe's interpreter holds 4,096 values");
    }
    let longest = || {
        let mut c = context(4, 4);
        let p = program(
            &mut c,
            "#version 300 es\nin vec2 pos; void main() { gl_Position = vec4(pos, 0.0, 1.0); }",
            &std::format!(
                "#version 300 es\nprecision highp float; uniform vec2 by; out vec4 o;\n\
                 void main() {{ float x = by.x;\n{}o = vec4(x, 0.0, 0.0, 1.0); }}",
                "x = x * by.y + by.x;\n".repeat(glsl::program::MAX_VALUES / 2 - 8)
            ),
        );
        c.use_program(p);
        let by = c.get_uniform_location(p, "by");
        c.uniform2f(by, 0.5, 0.25);
        screen(&mut c, p);
        c.draw_arrays(gl::TRIANGLES, 0, 6);
        // What x comes to: 0.5 / (1 - 0.25), of 255.
        assert_eq!(read_rgba(&mut c, 4, 4).chunks(4).map(|p| p[0]).collect::<Vec<_>>(), [170; 16]);
    };
    std::thread::Builder::new().stack_size(8 << 20).spawn(longest).unwrap().join().unwrap();
}

#[test]
fn arrays_larger_than_a_gpus_registers_keep_what_is_in_them() {
    // 512 numbers for each pixel, at places that the pixel chooses: more than
    // a GPU's thread has registers for. Its compiler moves them to memory and
    // back, and must lose none.
    if on_softpipe() {
        return std::println!("skipped: softpipe's interpreter holds 4,096 values");
    }
    const LEN: i32 = 128;
    let width = 64;
    let mut c = context(width, 1);
    let p = program(
        &mut c,
        "#version 300 es\nin vec2 pos; void main() { gl_Position = vec4(pos, 0.0, 1.0); }",
        &std::format!(
            "#version 300 es\nprecision highp float; precision highp int; uniform int n; out vec4 o;\n\
             void main() {{ int x = int(gl_FragCoord.x); ivec4 t[{LEN}];\n\
             for (int i = 0; i < {LEN}; i++) t[i] = ivec4(i, i * 3 + x, i ^ x, x - i);\n\
             t[(x * 5) % n] += 1000;\n\
             ivec4 s = ivec4(0);\n\
             for (int i = 0; i < {LEN}; i++) s = s * 3 + t[(i * 7 + x) % n];\n\
             int all = s.x ^ s.y ^ s.z ^ s.w;\n\
             o = vec4(all & 255, (all >> 8) & 255, (all >> 16) & 255, (all >> 24) & 255) / 255.0; }}"
        ),
    );
    c.use_program(p);
    let n = c.get_uniform_location(p, "n");
    c.uniform1i(n, LEN);
    screen(&mut c, p);
    c.draw_arrays(gl::TRIANGLES, 0, 6);
    let want = (0..width as i32).map(|x| {
        let mut t: std::vec::Vec<[i32; 4]> = (0..LEN).map(|i| [i, i * 3 + x, i ^ x, x - i]).collect();
        t[(x * 5 % LEN) as usize].iter_mut().for_each(|v| *v += 1000);
        let all = (0..LEN).fold([0i32; 4], |s, i| {
            let v = t[((i * 7 + x) % LEN) as usize];
            std::array::from_fn(|k| s[k].wrapping_mul(3).wrapping_add(v[k]))
        });
        (all[0] ^ all[1] ^ all[2] ^ all[3]) as u32
    });
    let got = read_rgba(&mut c, width, 1);
    let got = got.chunks(4).map(|p| u32::from_le_bytes([p[0], p[1], p[2], p[3]]));
    assert_eq!(got.collect::<Vec<_>>(), want.collect::<Vec<_>>());
}

#[test]
fn a_long_chain_of_else_if_runs_each_of_its_links() {
    // As a page's shader chooses among many effects: each link is inside the
    // one before.
    let links: std::string::String = (1..100)
        .map(|k| match k % 3 {
            0 => std::format!("else if (x < {k}) s = x * 2 + {k};\n"),
            1 => std::format!("else if (x < {k}) {{ s += {k}; if ((x & 2) == 0) s ^= 5; s += 1; }}\n"),
            _ => {
                std::format!("else if (x < {k}) for (int i = 0; i < x; i++) {{ if (i % 4 == 1) continue; s += i; }}\n")
            }
        })
        .collect();
    let width = 110;
    let mut c = context(width, 1);
    let p = program(
        &mut c,
        "#version 300 es\nin vec2 pos; void main() { gl_Position = vec4(pos, 0.0, 1.0); }",
        &std::format!(
            "#version 300 es\nprecision highp float; precision highp int; out vec4 o;\n\
             void main() {{ int x = int(gl_FragCoord.x); int s = 9;\nif (x < 0) s = 0;\n{links}else s = 1000 + x;\n\
             o = vec4(float(s & 255), float(s >> 8), 0.0, 255.0) / 255.0; }}"
        ),
    );
    c.use_program(p);
    screen(&mut c, p);
    c.draw_arrays(gl::TRIANGLES, 0, 6);
    // Column `x` takes the link `x + 1`.
    let want = (0..width as i32).map(|x| match (x + 1, (x + 1) % 3) {
        (100.., _) => 1000 + x,
        (k, 0) => x * 2 + k,
        (k, 1) => (if x & 2 == 0 { (9 + k) ^ 5 } else { 9 + k }) + 1,
        _ => 9 + (0..x).filter(|i| i % 4 != 1).sum::<i32>(),
    });
    let got = read_rgba(&mut c, width, 1);
    let got = got.chunks(4).map(|p| i32::from(p[0]) | i32::from(p[1]) << 8);
    assert_eq!(got.collect::<Vec<_>>(), want.collect::<Vec<_>>());
}

#[test]
fn occlusion_queries_count() {
    let mut c = context(4, 4);
    let p = program(
        &mut c,
        "#version 300 es
        in vec2 pos; uniform float z; void main() { gl_Position = vec4(pos, z, 1); }",
        "#version 300 es
        precision mediump float; out vec4 color; void main() { color = vec4(1); }",
    );
    c.use_program(p);
    screen(&mut c, p);
    let z = c.get_uniform_location(p, "z");
    c.enable(gl::DEPTH_TEST);
    c.clear(gl::DEPTH_BUFFER_BIT);
    c.uniform1f(z, 0.0);
    c.draw_arrays(gl::TRIANGLES, 0, 6);
    let q = c.gen_query();
    // Behind: nothing passes.
    c.begin_query(gl::ANY_SAMPLES_PASSED, q);
    c.uniform1f(z, 0.5);
    c.draw_arrays(gl::TRIANGLES, 0, 6);
    c.end_query(gl::ANY_SAMPLES_PASSED);
    // The result becomes available (at once with the software renderer,
    // once the GPU is done otherwise).
    let mut tries = 0;
    while c.get_query_objectuiv(q, gl::QUERY_RESULT_AVAILABLE) == 0 {
        tries += 1;
        assert!(tries < 10_000, "the query never finished");
        c.flush();
        std::thread::yield_now();
    }
    assert_eq!(c.get_query_objectuiv(q, gl::QUERY_RESULT), 0);
    // In front: some pass.
    c.begin_query(gl::ANY_SAMPLES_PASSED_CONSERVATIVE, q);
    assert_eq!(c.get_error(), gl::INVALID_OPERATION, "the query's target cannot change");
    let q2 = c.gen_query();
    c.begin_query(gl::ANY_SAMPLES_PASSED, q2);
    c.uniform1f(z, -0.5);
    c.draw_arrays(gl::TRIANGLES, 0, 6);
    // Only one occlusion query at a time.
    c.begin_query(gl::ANY_SAMPLES_PASSED_CONSERVATIVE, q);
    assert_eq!(c.get_error(), gl::INVALID_OPERATION);
    c.end_query(gl::ANY_SAMPLES_PASSED);
    assert_eq!(c.get_query_objectuiv(q2, gl::QUERY_RESULT), 1);
    // Names that were never generated are refused.
    c.begin_query(gl::ANY_SAMPLES_PASSED, 777);
    assert_eq!(c.get_error(), gl::INVALID_OPERATION);
}

/// The result of an occlusion query, once it is available.
fn occlusion_result(c: &mut Context, q: u32) -> u32 {
    let mut tries = 0;
    while c.get_query_objectuiv(q, gl::QUERY_RESULT_AVAILABLE) == 0 {
        tries += 1;
        assert!(tries < 10_000, "the query never finished");
        c.flush();
        std::thread::yield_now();
    }
    c.get_query_objectuiv(q, gl::QUERY_RESULT)
}

#[test]
fn occlusion_queries_count_only_draws() {
    // Clears, blits and reads generate no fragments; a renderer that does
    // them by drawing must not count those draws.
    let mut c = context(4, 4);
    let p = program(
        &mut c,
        "#version 300 es
        in vec2 pos; uniform float z; void main() { gl_Position = vec4(pos, z, 1); }",
        "#version 300 es
        precision mediump float; out vec4 color; void main() { color = vec4(1); }",
    );
    c.use_program(p);
    screen(&mut c, p);
    let z = c.get_uniform_location(p, "z");
    c.uniform1f(z, 2.0);
    let t = c.gen_texture();
    c.bind_texture(gl::TEXTURE_3D, t);
    c.tex_storage_3d(gl::TEXTURE_3D, 1, gl::RGBA8, 4, 4, 2);
    let f = c.gen_framebuffer();
    let others = |c: &mut Context| {
        // A scissored clear and a masked one.
        c.enable(gl::SCISSOR_TEST);
        c.scissor(1, 1, 2, 2);
        c.clear(gl::COLOR_BUFFER_BIT);
        c.disable(gl::SCISSOR_TEST);
        c.color_mask(true, false, true, true);
        c.clear(gl::COLOR_BUFFER_BIT);
        c.color_mask(true, true, true, true);
        // A slice of a 3D texture: read, cleared, blitted into.
        c.bind_framebuffer(gl::FRAMEBUFFER, f);
        c.framebuffer_texture_layer(gl::FRAMEBUFFER, gl::COLOR_ATTACHMENT0, t, 0, 1);
        let mut out = [0u8; 64];
        c.read_pixels(0, 0, 4, 4, gl::RGBA, gl::UNSIGNED_BYTE, &mut out[..]);
        c.clear(gl::COLOR_BUFFER_BIT);
        c.bind_framebuffer(gl::READ_FRAMEBUFFER, 0);
        c.blit_framebuffer(0, 0, 4, 4, 0, 0, 2, 2, gl::COLOR_BUFFER_BIT, gl::LINEAR);
        c.bind_framebuffer(gl::FRAMEBUFFER, 0);
    };
    let q = c.gen_query();
    // Outside the clip volume (z = 2): no draw passes.
    c.begin_query(gl::ANY_SAMPLES_PASSED, q);
    c.draw_arrays(gl::TRIANGLES, 0, 6);
    others(&mut c);
    c.draw_arrays(gl::TRIANGLES, 0, 6);
    c.end_query(gl::ANY_SAMPLES_PASSED);
    no_error(&mut c);
    assert_eq!(occlusion_result(&mut c, q), 0);
    // A draw that passes, after the others, still counts.
    c.begin_query(gl::ANY_SAMPLES_PASSED, q);
    others(&mut c);
    c.uniform1f(z, 0.0);
    c.draw_arrays(gl::TRIANGLES, 0, 6);
    c.end_query(gl::ANY_SAMPLES_PASSED);
    assert_eq!(occlusion_result(&mut c, q), 1);
}

#[test]
fn draws_into_no_buffer_count_and_write_nothing() {
    // An image no output goes to makes the framebuffer complete all the
    // same, and gives it its size.
    let mut c = context(4, 4);
    let p = program(
        &mut c,
        "#version 300 es
        in vec2 pos; void main() { gl_Position = vec4(pos, 0, 1); }",
        "#version 300 es
        precision mediump float; out vec4 color; void main() { color = vec4(1); }",
    );
    c.use_program(p);
    screen(&mut c, p);
    let q = c.gen_query();
    for attachment in [gl::COLOR_ATTACHMENT0, gl::COLOR_ATTACHMENT1] {
        let t = c.gen_texture();
        c.bind_texture(gl::TEXTURE_2D, t);
        c.tex_storage_2d(gl::TEXTURE_2D, 1, gl::RGBA8, 4, 4);
        let f = c.gen_framebuffer();
        c.bind_framebuffer(gl::FRAMEBUFFER, f);
        c.framebuffer_texture_2d(gl::FRAMEBUFFER, attachment, gl::TEXTURE_2D, t, 0);
        assert_eq!(c.check_framebuffer_status(gl::FRAMEBUFFER), gl::FRAMEBUFFER_COMPLETE);
        // The second is not among the draw buffers of a new framebuffer.
        if attachment == gl::COLOR_ATTACHMENT0 {
            c.draw_buffers(&[gl::NONE]);
        }
        c.begin_query(gl::ANY_SAMPLES_PASSED, q);
        c.draw_arrays(gl::TRIANGLES, 0, 6);
        c.end_query(gl::ANY_SAMPLES_PASSED);
        no_error(&mut c);
        assert_eq!(occlusion_result(&mut c, q), 1);
        c.read_buffer(attachment);
        let mut out = [1u8; 64];
        c.read_pixels(0, 0, 4, 4, gl::RGBA, gl::UNSIGNED_BYTE, &mut out[..]);
        no_error(&mut c);
        assert_eq!(out, [0; 64]);
    }
    // Later draws are drawn.
    c.bind_framebuffer(gl::FRAMEBUFFER, 0);
    c.draw_arrays(gl::TRIANGLES, 0, 6);
    let mut out = [0u8; 64];
    c.read_pixels(0, 0, 4, 4, gl::RGBA, gl::UNSIGNED_BYTE, &mut out[..]);
    assert_eq!(out, [255; 64]);
}

#[test]
fn framebuffers_of_depth_alone_need_no_other_draw_buffers() {
    // As shadows are drawn. A new framebuffer's draw buffer is its first
    // color attachment, which this one lacks.
    let mut c = context(4, 4);
    let p = program(
        &mut c,
        "#version 300 es
        in vec2 pos; uniform float z; void main() { gl_Position = vec4(pos, z, 1); }",
        "#version 300 es
        precision mediump float; out vec4 color; void main() { color = vec4(1); }",
    );
    c.use_program(p);
    screen(&mut c, p);
    let z = c.get_uniform_location(p, "z");
    let t = c.gen_texture();
    c.bind_texture(gl::TEXTURE_2D, t);
    c.tex_storage_2d(gl::TEXTURE_2D, 1, gl::DEPTH_COMPONENT24, 4, 4);
    let f = c.gen_framebuffer();
    c.bind_framebuffer(gl::FRAMEBUFFER, f);
    c.framebuffer_texture_2d(gl::FRAMEBUFFER, gl::DEPTH_ATTACHMENT, gl::TEXTURE_2D, t, 0);
    assert_eq!(c.check_framebuffer_status(gl::FRAMEBUFFER), gl::FRAMEBUFFER_COMPLETE);
    c.enable(gl::DEPTH_TEST);
    c.clear(gl::COLOR_BUFFER_BIT | gl::DEPTH_BUFFER_BIT);
    let q = c.gen_query();
    // The second is behind the first.
    for (at, passes) in [(0.0, 1), (0.5, 0)] {
        c.uniform1f(z, at);
        c.begin_query(gl::ANY_SAMPLES_PASSED, q);
        c.draw_arrays(gl::TRIANGLES, 0, 6);
        c.end_query(gl::ANY_SAMPLES_PASSED);
        no_error(&mut c);
        assert_eq!(occlusion_result(&mut c, q), passes, "at {at}");
    }
    // Later draws are drawn.
    c.disable(gl::DEPTH_TEST);
    c.bind_framebuffer(gl::FRAMEBUFFER, 0);
    c.draw_arrays(gl::TRIANGLES, 0, 6);
    let mut out = [0u8; 64];
    c.read_pixels(0, 0, 4, 4, gl::RGBA, gl::UNSIGNED_BYTE, &mut out[..]);
    assert_eq!(out, [255; 64]);
}

#[test]
fn an_occlusion_query_counts_any_number_of_draws() {
    let mut c = context(2, 2);
    let p = program(
        &mut c,
        "#version 300 es
        in vec2 pos; uniform float z; void main() { gl_Position = vec4(pos, z, 1); }",
        "#version 300 es
        precision mediump float; out vec4 color; void main() { color = vec4(1); }",
    );
    c.use_program(p);
    screen(&mut c, p);
    let z = c.get_uniform_location(p, "z");
    let q = c.gen_query();
    // More than a renderer keeps results for; outside the clip volume, but
    // for one of the second time's.
    for passes in [false, true] {
        c.begin_query(gl::ANY_SAMPLES_PASSED, q);
        for i in 0..2000 {
            c.uniform1f(z, if passes && i == 1000 { 0.0 } else { 2.0 });
            c.draw_arrays(gl::TRIANGLES, 0, 3);
        }
        c.end_query(gl::ANY_SAMPLES_PASSED);
        no_error(&mut c);
        assert_eq!(occlusion_result(&mut c, q), u32::from(passes));
    }
}

#[test]
fn lines_are_no_wider_than_the_widest() {
    let mut c = context(4, 64);
    let p = program(
        &mut c,
        "#version 300 es
        in vec2 pos; void main() { gl_Position = vec4(pos, 0, 1); }",
        "#version 300 es
        precision mediump float; out vec4 color; void main() { color = vec4(1); }",
    );
    c.use_program(p);
    floats(&mut c, p, "pos", 2, &[-1.0, 0.0, 1.0, 0.0]);
    let mut range = [0.0f32; 2];
    c.get_floatv(gl::ALIASED_LINE_WIDTH_RANGE, &mut range);
    let mut rows = |width: f32| {
        c.line_width(width);
        c.clear(gl::COLOR_BUFFER_BIT);
        c.draw_arrays(gl::LINES, 0, 2);
        no_error(&mut c);
        read_rgba(&mut c, 4, 64).chunks(16).filter(|row| row[4] == 255).count()
    };
    let widest = rows(range[1]);
    assert!(widest > 0);
    for wider in [range[1] + 1.0, 2500.0, 1.0e9, f32::MAX, f32::INFINITY] {
        assert_eq!(rows(wider), widest, "{wider} wide");
    }
}

#[test]
fn points_have_size_and_coordinates() {
    let mut c = context(8, 8);
    let p = program(
        &mut c,
        "#version 300 es
        in vec2 pos; void main() { gl_Position = vec4(pos, 0, 1); gl_PointSize = 4.0; }",
        "#version 300 es
        precision highp float; out vec4 color; void main() { color = vec4(gl_PointCoord, 0, 1); }",
    );
    c.use_program(p);
    // Centre at window (4, 4): covers pixels 2..5.
    floats(&mut c, p, "pos", 2, &[0.0, 0.0]);
    c.draw_arrays(gl::POINTS, 0, 1);
    no_error(&mut c);
    let img = read_rgba(&mut c, 8, 8);
    assert_eq!(img.chunks(4).filter(|p| p[3] == 255).count(), 16);
    // gl_PointCoord: s from the left, t from the top: pixel (2, 5) is the
    // top-left one, coordinates (1/8, 1/8). (Softpipe's are a 32nd off.)
    let t = if on_softpipe() { 8 } else { 0 };
    let near = |got: [u8; 4], want: [u8; 4]| got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= t);
    assert!(near(px(&img, 8, 2, 5), [32, 32, 0, 255]), "{:?}", px(&img, 8, 2, 5));
    assert!(near(px(&img, 8, 5, 2), [223, 223, 0, 255]), "{:?}", px(&img, 8, 5, 2));
    // So has a point that the program draws after something else.
    c.clear_color(0.0, 0.0, 0.0, 0.0);
    c.clear(gl::COLOR_BUFFER_BIT);
    floats(&mut c, p, "pos", 2, &[2.0, 2.0, 3.0, 2.0, 2.0, 3.0, 0.0, 0.0]);
    c.draw_arrays(gl::TRIANGLES, 0, 3);
    c.draw_arrays(gl::POINTS, 3, 1);
    no_error(&mut c);
    let after = read_rgba(&mut c, 8, 8);
    assert!(after == img, "after a triangle: {:?}, {:?}", px(&after, 8, 2, 5), px(&after, 8, 5, 2));
}

/// The coordinates in a point do not count among what a vertex shader passes,
/// which may fill every register there is for it: values that are
/// interpolated differently share none.
#[test]
fn points_have_coordinates_beside_all_that_vertices_pass() {
    let mut c = context(8, 8);
    // As the link counts them, one vector less than the most.
    let vectors = c.get_integer(gl::MAX_VARYING_VECTORS) - 1;
    let list = |f: &dyn Fn(i32) -> String| (0..vectors).map(f).collect::<String>();
    let vs = format!(
        "#version 300 es
        in vec2 pos;
        flat out int whole; centroid out float inside; {}
        void main() {{ gl_Position = vec4(pos, 0, 1); gl_PointSize = 4.0; whole = 7; inside = pos.x + 9.0; {} }}",
        list(&|i| format!("out vec4 v{i};\n")),
        list(&|i| format!("v{i} = vec4({i}, 1, 2, pos.y + 3.0);\n")),
    );
    let fs = format!(
        "#version 300 es
        precision highp float; precision highp int;
        flat in int whole; centroid in float inside; {}
        out vec4 color;
        void main() {{
            vec4 sum = vec4(whole, inside, 0, 0); {}
            color = vec4(gl_PointCoord, distance(sum, vec4({}, {}, {}, {})) < 0.01, 1);
        }}",
        list(&|i| format!("in vec4 v{i};\n")),
        list(&|i| format!("sum += v{i};\n")),
        7 + vectors * (vectors - 1) / 2,
        9 + vectors,
        2 * vectors,
        3 * vectors,
    );
    let p = program(&mut c, &vs, &fs);
    c.use_program(p);
    floats(&mut c, p, "pos", 2, &[0.0, 0.0]);
    c.draw_arrays(gl::POINTS, 0, 1);
    no_error(&mut c);
    let img = read_rgba(&mut c, 8, 8);
    let t = if on_softpipe() { 8 } else { 0 };
    let near = |got: [u8; 4], want: [u8; 4]| got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= t);
    assert!(near(px(&img, 8, 2, 5), [32, 32, 255, 255]), "{:?}", px(&img, 8, 2, 5));
    assert!(near(px(&img, 8, 5, 2), [223, 223, 255, 255]), "{:?}", px(&img, 8, 5, 2));
}

#[test]
fn lines_cover_one_pixel_per_column() {
    let mut c = context(8, 8);
    let p = program(
        &mut c,
        "#version 300 es
        in vec2 pos; void main() { gl_Position = vec4(pos, 0, 1); }",
        "#version 300 es
        precision mediump float; out vec4 color; void main() { color = vec4(1); }",
    );
    c.use_program(p);
    // A gentle slope across the framebuffer.
    floats(&mut c, p, "pos", 2, &[-1.0, -0.9, 1.0, 0.3]);
    c.draw_arrays(gl::LINES, 0, 2);
    no_error(&mut c);
    let img = read_rgba(&mut c, 8, 8);
    for x in 0..8 {
        let n = (0..8).filter(|&y| px(&img, 8, x, y)[0] == 255).count();
        assert_eq!(n, 1, "column {x}");
    }
    // A line loop closes; a strip does not.
    c.clear(gl::COLOR_BUFFER_BIT);
    floats(&mut c, p, "pos", 2, &[-0.75, -0.75, 0.75, -0.75, 0.75, 0.75]);
    c.draw_arrays(gl::LINE_LOOP, 0, 3);
    let img = read_rgba(&mut c, 8, 8);
    // The closing diagonal passes through the middle.
    assert_eq!(px(&img, 8, 4, 4)[0], 255);
}

#[test]
fn clips_against_near_and_far() {
    let mut c = context(8, 8);
    let p = program(
        &mut c,
        "#version 300 es
        in vec4 pos; void main() { gl_Position = pos; }",
        "#version 300 es
        precision mediump float; out vec4 color; void main() { color = vec4(1); }",
    );
    c.use_program(p);
    // A quad whose left half is behind the near plane (z < -w).
    let v = [
        -1.0f32, -1.0, -3.0, 1.0, 1.0, -1.0, 1.0, 1.0, -1.0, 1.0, -3.0, 1.0, -1.0, 1.0, -3.0, 1.0, 1.0, -1.0, 1.0, 1.0,
        1.0, 1.0, 1.0, 1.0,
    ];
    floats(&mut c, p, "pos", 4, &v);
    c.draw_arrays(gl::TRIANGLES, 0, 6);
    no_error(&mut c);
    let img = read_rgba(&mut c, 8, 8);
    // z_ndc = -3 + 4 t: inside from t = 0.5, i.e. the right half.
    for y in 0..8 {
        let n = (0..8).filter(|&x| px(&img, 8, x, y)[0] == 255).count();
        assert_eq!(n, 4, "row {y}");
    }
    // A huge triangle (far beyond the guard band) still covers everything.
    c.clear(gl::COLOR_BUFFER_BIT);
    let big = [-1e7f32, -1e7, 0.0, 1.0, 1e7, -1e7, 0.0, 1.0, 0.0, 1e7, 0.0, 1.0];
    floats(&mut c, p, "pos", 4, &big);
    c.draw_arrays(gl::TRIANGLES, 0, 3);
    let img = read_rgba(&mut c, 8, 8);
    assert!(img.chunks(4).all(|p| p[0] == 255));
    // Vertices behind the eye (w < 0) are clipped away.
    c.clear(gl::COLOR_BUFFER_BIT);
    let behind = [-1.0f32, -1.0, 0.0, -1.0, 1.0, -1.0, 0.0, -1.0, 0.0, 1.0, 0.0, -1.0];
    floats(&mut c, p, "pos", 4, &behind);
    c.draw_arrays(gl::TRIANGLES, 0, 3);
    let img = read_rgba(&mut c, 8, 8);
    assert!(img.chunks(4).all(|p| p[0] == 0));
}

#[test]
fn polygon_offset_and_discard() {
    let mut c = context(2, 1);
    let p = program(
        &mut c,
        "#version 300 es
        in vec2 pos; uniform vec4 col; void main() { gl_Position = vec4(pos, 0, 1); }",
        "#version 300 es
        precision mediump float; uniform vec4 col; out vec4 color;
        void main() { if (gl_FragCoord.x > 1.0 && col.b > 0.5) discard; color = col; }",
    );
    c.use_program(p);
    screen(&mut c, p);
    let col = c.get_uniform_location(p, "col");
    c.enable(gl::DEPTH_TEST);
    c.clear(gl::COLOR_BUFFER_BIT | gl::DEPTH_BUFFER_BIT);
    c.uniform4f(col, 1.0, 0.0, 0.0, 1.0);
    c.draw_arrays(gl::TRIANGLES, 0, 6);
    // The same depth fails LESS unless offset towards the viewer.
    c.uniform4f(col, 0.0, 1.0, 0.0, 1.0);
    c.draw_arrays(gl::TRIANGLES, 0, 6);
    assert_eq!(px(&read_rgba(&mut c, 2, 1), 2, 0, 0), [255, 0, 0, 255]);
    c.enable(gl::POLYGON_OFFSET_FILL);
    c.polygon_offset(0.0, -2.0);
    c.draw_arrays(gl::TRIANGLES, 0, 6);
    assert_eq!(px(&read_rgba(&mut c, 2, 1), 2, 0, 0), [0, 255, 0, 255]);
    // Discarded fragments write nothing (pixel 1), the others write.
    c.polygon_offset(0.0, -4.0);
    c.uniform4f(col, 0.0, 0.0, 1.0, 1.0);
    c.draw_arrays(gl::TRIANGLES, 0, 6);
    let img = read_rgba(&mut c, 2, 1);
    assert_eq!(px(&img, 2, 0, 0), [0, 0, 255, 255]);
    assert_eq!(px(&img, 2, 1, 0), [0, 255, 0, 255]);
}

/// A discarded pixel ends, also in loops that it has no other way out of.
#[test]
fn discarding_ends_a_loop_without_another_end() {
    let mut c = context(8, 1);
    let p = program(
        &mut c,
        "#version 300 es
        in vec2 pos; void main() { gl_Position = vec4(pos, 0, 1); }",
        "#version 300 es
        precision mediump float;
        out vec4 color;
        void main() {
            int x = int(gl_FragCoord.x);
            for (;;) {
                for (;;) {
                    if (x > 5) discard;
                    if (x == 5) break;
                    x++;
                }
                if (x == 5) break;
            }
            color = vec4(1.0);
        }",
    );
    c.use_program(p);
    screen(&mut c, p);
    c.draw_arrays(gl::TRIANGLES, 0, 6);
    no_error(&mut c);
    let img = read_rgba(&mut c, 8, 1);
    for x in 0..8 {
        assert_eq!(px(&img, 8, x, 0), if x > 5 { [0; 4] } else { [255; 4] }, "pixel {x}");
    }
}

/// A program made after another is gone, perhaps where that one was, draws
/// its own vertices.
#[test]
fn programs_made_after_others_draw_their_own_vertices() {
    let mut c = context(8, 1);
    for k in 0..8 {
        let p = program(
            &mut c,
            &format!(
                "#version 300 es
                void main() {{ gl_Position = vec4({k}.5 / 4.0 - 1.0, 0.0, 0.0, 1.0); gl_PointSize = 1.0; }}"
            ),
            "#version 300 es
            precision mediump float; out vec4 color; void main() { color = vec4(1.0); }",
        );
        c.use_program(p);
        c.draw_arrays(gl::POINTS, 0, 1);
        c.use_program(0);
        c.delete_program(p);
    }
    no_error(&mut c);
    assert_eq!(read_rgba(&mut c, 8, 1), [255; 32]);
}

#[test]
fn sync_objects() {
    let mut c = context(1, 1);
    let s = c.fence_sync(gl::SYNC_GPU_COMMANDS_COMPLETE, 0);
    assert!(c.is_sync(s));
    // Up to 10 s: a host GPU busy with other work (the other tests, which
    // run at the same time, or virtual machines) can take far longer than
    // a millisecond to reach the fence.
    assert_eq!(c.client_wait_sync(s, gl::SYNC_FLUSH_COMMANDS_BIT, 10_000_000_000), gl::CONDITION_SATISFIED);
    assert_eq!(c.client_wait_sync(s, 0, 0), gl::ALREADY_SIGNALED);
    assert_eq!(c.get_synciv(s, gl::SYNC_STATUS), gl::SIGNALED as i32);
    c.wait_sync(s, 0, gl::TIMEOUT_IGNORED);
    no_error(&mut c);
    c.wait_sync(s, 0, 5);
    assert_eq!(c.get_error(), gl::INVALID_VALUE);
    c.delete_sync(s);
    assert!(!c.is_sync(s));
    c.delete_sync(s);
    assert_eq!(c.get_error(), gl::INVALID_VALUE);
    assert_eq!(c.fence_sync(0x1234, 0), 0);
    assert_eq!(c.get_error(), gl::INVALID_ENUM);
}

#[test]
fn attributes_at_scattered_locations() {
    // Locations 0, 3 and 5 (none between): two arrays, interleaved with
    // an unused attribute between them, and a current value. The vertex
    // shader reads its inputs packed, as Gallium's drivers take them.
    let mut c = context(8, 8);
    let v = c.create_shader(gl::VERTEX_SHADER);
    c.shader_source(
        v,
        &["#version 300 es
        in vec3 pos; in float life; in vec4 tint; out vec4 vColor;
        void main() { gl_Position = vec4(pos, 1.0); gl_PointSize = 4.0; vColor = vec4(life, tint.g, tint.b, 1.0); }"],
    );
    c.compile_shader(v);
    let f = c.create_shader(gl::FRAGMENT_SHADER);
    c.shader_source(
        f,
        &["#version 300 es
        precision mediump float; in vec4 vColor; out vec4 color; void main() { color = vColor; }"],
    );
    c.compile_shader(f);
    let p = c.create_program();
    c.attach_shader(p, v);
    c.attach_shader(p, f);
    c.bind_attrib_location(p, 0, "pos");
    c.bind_attrib_location(p, 5, "life");
    c.bind_attrib_location(p, 3, "tint");
    c.link_program(p);
    assert_eq!(c.get_programiv(p, gl::LINK_STATUS), 1, "{}", c.get_program_info_log(p));
    c.use_program(p);
    // Each vertex: pos (3), something unused (3), life (1).
    let data: Vec<u8> = [0.0f32, 0.0, 0.0, 9.0, 9.0, 9.0, 1.0].iter().flat_map(|x| x.to_le_bytes()).collect();
    let b = c.gen_buffer();
    c.bind_buffer(gl::ARRAY_BUFFER, b);
    c.buffer_data(gl::ARRAY_BUFFER, &data, gl::STATIC_DRAW);
    let vao = c.gen_vertex_array();
    c.bind_vertex_array(vao);
    c.vertex_attrib_pointer(0, 3, gl::FLOAT, false, 28, 0);
    c.vertex_attrib_pointer(5, 1, gl::FLOAT, false, 28, 24);
    c.enable_vertex_attrib_array(0);
    c.enable_vertex_attrib_array(5);
    c.vertex_attrib4f(3, 0.0, 1.0, 0.0, 1.0);
    c.draw_arrays(gl::POINTS, 0, 1);
    no_error(&mut c);
    let img = read_rgba(&mut c, 8, 8);
    assert_eq!(img.chunks(4).filter(|p| p == &[255, 255, 0, 255]).count(), 16);
}
