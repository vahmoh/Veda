// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The virgl renderer's own logic, on a fake host (`virgl::fake`) that runs
//! anywhere: what it asks the host for, what it keeps, and when it waits.

use super::*;
use crate::virgl::fake;

fn fake_context(w: u32, h: u32) -> (Context, fake::Shared) {
    fake::context(Config { width: w, height: h, ..Config::default() })
}

#[test]
fn client_waits_end_when_their_time_does() {
    let (mut c, host) = fake_context(1, 1);
    host.borrow_mut().signals = fake::Signals::WhenTold;
    let sync = c.fence_sync(gl::SYNC_GPU_COMMANDS_COMPLETE, 0);
    // The GPU has not finished: a wait of a millisecond times out, and the
    // context is not taken for lost.
    assert_eq!(c.client_wait_sync(sync, 0, 1_000_000), gl::TIMEOUT_EXPIRED);
    assert_eq!(c.get_synciv(sync, gl::SYNC_STATUS), gl::UNSIGNALED as i32);
    let fence = c.fence();
    assert!(fence != 0 && !c.wait_fence(fence, 1_000));
    // Once it has, waits are satisfied.
    let mut h = host.borrow_mut();
    h.signaled = h.fences;
    drop(h);
    assert_eq!(c.client_wait_sync(sync, 0, 1_000_000), gl::CONDITION_SATISFIED);
    assert_eq!(c.client_wait_sync(sync, 0, 1_000_000), gl::ALREADY_SIGNALED);
    assert!(c.wait_fence(fence, 0));
    no_error(&mut c);
}

/// A program drawing a triangle from attribute `pos` (location 0), its
/// buffer bound and enabled.
fn triangle(c: &mut Context) -> u32 {
    let p = program(
        c,
        "#version 300 es\nin vec4 pos; void main() { gl_Position = pos; }",
        "#version 300 es\nprecision mediump float; out vec4 o; void main() { o = vec4(1.0); }",
    );
    c.bind_attrib_location(p, 0, "pos");
    c.link_program(p);
    c.use_program(p);
    buffer_f32(c, gl::ARRAY_BUFFER, &[-1.0, -1.0, 0.0, 1.0, 3.0, -1.0, 0.0, 1.0, -1.0, 3.0, 0.0, 1.0]);
    c.vertex_attrib_pointer(0, 4, gl::FLOAT, false, 0, 0);
    c.enable_vertex_attrib_array(0);
    p
}

#[test]
fn re_specified_buffers_reuse_their_resources() {
    let (mut c, host) = fake_context(4, 4);
    let b = c.gen_buffer();
    c.bind_buffer(gl::ARRAY_BUFFER, b);
    let frame = |c: &mut Context, n: usize| {
        let data: Vec<u8> = (0..n).map(|i| i as u8).collect();
        c.buffer_data(gl::ARRAY_BUFFER, &data, gl::STREAM_DRAW);
        c.flush();
    };
    // Two buffers (one the GPU may still read, one to write) serve sizes
    // that vary a little.
    frame(&mut c, 1100);
    frame(&mut c, 1100);
    let (creates, destroys) = (host.borrow().creates, host.borrow().destroys);
    // Frame after frame, no resource is made or destroyed.
    for k in 0..20 {
        frame(&mut c, 1100 + 7 * k);
    }
    assert_eq!((host.borrow().creates, host.borrow().destroys), (creates, destroys));
    // A buffer made of a reused one reads as zero where it was not written.
    c.buffer_data_size(gl::ARRAY_BUFFER, 1100, gl::STREAM_DRAW);
    let got = c.map_buffer_range(gl::ARRAY_BUFFER, 0, 1100, gl::MAP_READ_BIT).unwrap().to_vec();
    assert!(got.iter().all(|&x| x == 0));
    c.unmap_buffer(gl::ARRAY_BUFFER);
    no_error(&mut c);
}

#[test]
fn buffers_specified_anew_for_each_draw_keep_their_storage() {
    let (mut c, host) = fake_context(4, 4);
    triangle(&mut c);
    // As librw streams vertices: for each draw, the buffer specified anew,
    // empty and large, and the draw's vertices written at its start; with
    // no flush between, no buffer's fence passes for the pool to reuse it.
    const SIZE: usize = 280_000;
    let vertices: Vec<u8> = [-1.0f32, -1.0, 0.0, 1.0, 3.0, -1.0, 0.0, 1.0, -1.0, 3.0, 0.0, 1.0]
        .iter()
        .flat_map(|f| f.to_le_bytes())
        .collect();
    let draw = |c: &mut Context| {
        c.buffer_data_size(gl::ARRAY_BUFFER, SIZE, gl::STREAM_DRAW);
        c.buffer_sub_data(gl::ARRAY_BUFFER, 0, &vertices);
        c.draw_arrays(gl::TRIANGLES, 0, 3);
    };
    // Its storage made, and what the first draws make, once.
    draw(&mut c);
    draw(&mut c);
    let (creates, destroys) = (host.borrow().creates, host.borrow().destroys);
    for _ in 0..100 {
        draw(&mut c);
    }
    c.flush();
    // The buffer kept its storage: no resource was made or destroyed (each
    // a call to the renderer), and it holds the vertices, zeros after them.
    assert_eq!((host.borrow().creates, host.borrow().destroys), (creates, destroys));
    let got = c.map_buffer_range(gl::ARRAY_BUFFER, 0, SIZE, gl::MAP_READ_BIT).unwrap().to_vec();
    assert_eq!(got[..vertices.len()], vertices[..]);
    assert!(got[vertices.len()..].iter().all(|&x| x == 0));
    c.unmap_buffer(gl::ARRAY_BUFFER);
    // Specified with data, it keeps it too, the data whole.
    let data: Vec<u8> = (0..SIZE).map(|i| (i % 251) as u8).collect();
    c.buffer_data(gl::ARRAY_BUFFER, &data, gl::STREAM_DRAW);
    assert_eq!((host.borrow().creates, host.borrow().destroys), (creates, destroys));
    let got = c.map_buffer_range(gl::ARRAY_BUFFER, 0, SIZE, gl::MAP_READ_BIT).unwrap().to_vec();
    assert!(got == data);
    c.unmap_buffer(gl::ARRAY_BUFFER);
    // Far smaller, it takes storage of its size (a buffer the pool kept).
    c.buffer_data(gl::ARRAY_BUFFER, &vertices, gl::STREAM_DRAW);
    let got = c.map_buffer_range(gl::ARRAY_BUFFER, 0, vertices.len(), gl::MAP_READ_BIT).unwrap().to_vec();
    assert_eq!(got, vertices);
    c.unmap_buffer(gl::ARRAY_BUFFER);
    no_error(&mut c);
}

#[test]
fn destroying_resources_waits_for_the_next_submission() {
    let (mut c, host) = fake_context(4, 4);
    triangle(&mut c);
    let textures: Vec<u32> = (0..4)
        .map(|_| {
            let t = c.gen_texture();
            c.bind_texture(gl::TEXTURE_2D, t);
            c.tex_image_2d(gl::TEXTURE_2D, 0, gl::RGBA8, 4, 4, 0, gl::RGBA, gl::UNSIGNED_BYTE, None);
            t
        })
        .collect();
    c.draw_arrays(gl::TRIANGLES, 0, 3);
    c.flush();
    let h = |host: &fake::Shared| {
        let h = host.borrow();
        (h.destroys, h.submits, h.sent(crate::virgl::protocol::CMD_SET_VERTEX_BUFFERS))
    };
    let (destroys, submits, vertex_buffers) = h(&host);
    // Deleted, the textures go with the next submission, together; what is
    // bound stays bound, so the next draw sends nothing of it again.
    c.delete_textures(&textures);
    assert_eq!(h(&host), (destroys, submits, vertex_buffers));
    c.draw_arrays(gl::TRIANGLES, 0, 3);
    c.flush();
    assert_eq!(h(&host), (destroys + 4, submits + 1, vertex_buffers));
    no_error(&mut c);
}

#[test]
fn state_objects_are_kept_to_a_bounded_number() {
    use crate::virgl::protocol::OBJ_RASTERIZER;
    let (mut c, host) = fake_context(4, 4);
    triangle(&mut c);
    // A line width or polygon offset animated over many values makes as
    // many rasterizer states.
    for k in 0..500 {
        c.line_width(1.0 + k as f32 / 100.0);
        c.draw_arrays(gl::LINES, 0, 2);
        c.enable(gl::POLYGON_OFFSET_FILL);
        c.polygon_offset(k as f32, 1.0);
        c.draw_arrays(gl::TRIANGLES, 0, 3);
    }
    c.flush();
    let live = host.borrow().count(OBJ_RASTERIZER);
    assert!(live > 0 && live <= 64 + 2, "{live} rasterizer states");
    assert_eq!(host.borrow().draws, 1000);
    no_error(&mut c);
}

#[test]
fn feedback_the_host_cannot_record_is_shaded_in_guest_memory() {
    // The fake host draws nothing, so the first capture's check fails, as
    // on hosts that record only zeros: vertices are shaded in guest memory.
    let (mut c, _host) = fake_context(1, 1);
    let v = c.create_shader(gl::VERTEX_SHADER);
    c.shader_source(
        v,
        &["#version 300 es
        in float x; out float doubled; flat out int id;
        void main() { gl_Position = vec4(0); doubled = 2.0 * x; id = gl_VertexID + gl_InstanceID * 100; }"],
    );
    c.compile_shader(v);
    let f = c.create_shader(gl::FRAGMENT_SHADER);
    c.shader_source(f, &["#version 300 es\nprecision mediump float; out vec4 o; void main() { o = vec4(1); }"]);
    c.compile_shader(f);
    let p = c.create_program();
    c.attach_shader(p, v);
    c.attach_shader(p, f);
    c.transform_feedback_varyings(p, &["doubled", "id"], gl::INTERLEAVED_ATTRIBS);
    c.link_program(p);
    c.use_program(p);
    let x = c.get_attrib_location(p, "x") as u32;
    buffer_f32(&mut c, gl::ARRAY_BUFFER, &[1.0, 2.0, 3.0, 4.0]);
    c.vertex_attrib_pointer(x, 1, gl::FLOAT, false, 0, 0);
    c.enable_vertex_attrib_array(x);
    let out = c.gen_buffer();
    c.bind_buffer_base(gl::TRANSFORM_FEEDBACK_BUFFER, 0, out);
    c.buffer_data_size(gl::TRANSFORM_FEEDBACK_BUFFER, 8 * 6, gl::STREAM_READ);
    c.begin_transform_feedback(gl::POINTS);
    c.draw_arrays_instanced(gl::POINTS, 1, 3, 2);
    c.end_transform_feedback();
    no_error(&mut c);
    let bytes = c.map_buffer_range(gl::TRANSFORM_FEEDBACK_BUFFER, 0, 8 * 6, gl::MAP_READ_BIT).unwrap().to_vec();
    let w = |i: usize| u32::from_le_bytes([bytes[4 * i], bytes[4 * i + 1], bytes[4 * i + 2], bytes[4 * i + 3]]);
    // Each vertex: doubled, id; three vertices of each of two instances.
    let got: Vec<(f32, u32)> = (0..6).map(|v| (f32::from_bits(w(2 * v)), w(2 * v + 1))).collect();
    assert_eq!(got, [(4.0, 1), (6.0, 2), (8.0, 3), (4.0, 101), (6.0, 102), (8.0, 103)]);
}

#[test]
fn what_the_host_would_refuse_does_not_link() {
    // Loops deeper inside one another than its shaders may have: the host
    // would end the whole context as it is given the shader, and a page have
    // lost its GPU for one that OpenGL ES said it could draw with.
    use crate::virgl::protocol::OBJ_SHADER;
    let (mut c, host) = fake_context(1, 1);
    let drawn = triangle(&mut c);
    let nest = |n: usize, body: &str| {
        let open: std::string::String =
            (0..n).map(|k| std::format!("for (int i{k} = 0; i{k} < n; i{k}++) {{\n")).collect();
        std::format!("{open} {body} {}", "}".repeat(n))
    };
    c.flush();
    let made = host.borrow().count(OBJ_SHADER);
    for (n, links) in [(16, 1), (17, 0)] {
        let shaders = [
            (gl::VERTEX_SHADER, "#version 300 es\nin vec4 pos; void main() { gl_Position = pos; }".into()),
            (
                gl::FRAGMENT_SHADER,
                std::format!(
                    "#version 300 es\nprecision mediump float; uniform int n; out vec4 o;\n\
                     void inner() {{ {} }}\nvoid main() {{ o = vec4(0.0); {} }}",
                    nest(16, "o += vec4(0.5);"),
                    nest(n, "inner();")
                ),
            ),
        ];
        let p = c.create_program();
        for (stage, source) in shaders {
            let s = c.create_shader(stage);
            c.shader_source(s, &[&source]);
            c.compile_shader(s);
            assert_eq!(c.get_shaderiv(s, gl::COMPILE_STATUS), 1, "{}", c.get_shader_info_log(s));
            c.attach_shader(p, s);
        }
        c.link_program(p);
        let log = c.get_program_info_log(p);
        assert_eq!(c.get_programiv(p, gl::LINK_STATUS), links, "{log}");
        assert_eq!(log.contains("the fragment shader has too many loops inside one another: 33"), links == 0, "{log}");
    }
    c.flush();
    assert_eq!(host.borrow().count(OBJ_SHADER), made + 2, "the refused program's shaders were not made");
    // The context goes on as if nothing had been.
    c.use_program(drawn);
    c.draw_arrays(gl::TRIANGLES, 0, 3);
    no_error(&mut c);
}

#[test]
fn multisampling_is_offered_in_the_formats_the_host_multisamples() {
    use crate::virgl::VirglBackend;
    use crate::virgl::protocol::format;
    // The fake host as it is, or changed: a format's bit of
    // `supported_multisample_formats` (at 768) cleared, the capability set
    // ending before the mask, or fewer samples than `gl` gives.
    let context = |change: &dyn Fn(&mut Vec<u8>)| {
        let (mut t, _) = fake::Fake::new();
        change(&mut t.caps);
        let b = VirglBackend::new(std::boxed::Box::new(t)).expect("the fake host suits the renderer");
        Context::new(std::boxed::Box::new(b), Config::default())
    };
    let without = |f: u32| move |caps: &mut Vec<u8>| caps[768 + f as usize / 8] &= !(1 << (f % 8));
    // How many sample counts renderbuffers of a format may have.
    let counts = |c: &mut Context, internalformat: u32| {
        let mut n = [0];
        c.get_internalformativ(gl::RENDERBUFFER, internalformat, gl::NUM_SAMPLE_COUNTS, &mut n);
        n[0]
    };
    let mut c = context(&|_| {});
    assert_eq!(c.get_integer(gl::MAX_SAMPLES), 4);
    for f in [gl::RGBA8, gl::RGB565, gl::DEPTH24_STENCIL8, gl::DEPTH32F_STENCIL8, gl::STENCIL_INDEX8, gl::RGBA32F] {
        assert_eq!(counts(&mut c, f), 1, "{f:#x}");
    }
    // OpenGL ES 3.0 asks GL_MAX_SAMPLES of 24-bit depth with stencil (which
    // stencil alone is kept as) and of 32-bit depth with stencil: a host
    // that cannot multisample one of them multisamples nothing here.
    for f in [format::S8_UINT_Z24_UNORM, format::Z32_FLOAT_S8X24_UINT] {
        let mut c = context(&without(f));
        assert_eq!(c.get_integer(gl::MAX_SAMPLES), 0, "{f}");
        assert_eq!(counts(&mut c, gl::RGBA8), 0, "{f}");
        let rb = c.gen_renderbuffer();
        c.bind_renderbuffer(gl::RENDERBUFFER, rb);
        c.renderbuffer_storage_multisample(gl::RENDERBUFFER, 4, gl::RGBA8, 4, 4);
        assert_eq!(c.get_error(), gl::INVALID_OPERATION, "{f}");
    }
    // Nor does one that does not say, or has fewer samples.
    let mut c = context(&|caps| caps.truncate(764));
    assert_eq!(c.get_integer(gl::MAX_SAMPLES), 0);
    let mut c = context(&|caps| caps[284..288].copy_from_slice(&2u32.to_le_bytes()));
    assert_eq!(c.get_integer(gl::MAX_SAMPLES), 0);
    // A format it does not ask of goes without alone.
    let mut c = context(&without(format::R32G32B32A32_FLOAT));
    assert_eq!(c.get_integer(gl::MAX_SAMPLES), 4);
    assert_eq!((counts(&mut c, gl::RGBA32F), counts(&mut c, gl::RGBA8)), (0, 1));
    no_error(&mut c);
}

#[test]
fn hosts_short_of_what_applications_are_offered_are_refused() {
    use crate::virgl::{Unsupported, VirglBackend};
    // Offsets in `struct virgl_caps_v2`, and values below the front end's.
    for (offset, value) in [(280, 2u32), (296, 8), (356, 8), (384, 512), (384, 0)] {
        let (mut t, _) = fake::Fake::new();
        t.caps[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
        assert_eq!(VirglBackend::new(std::boxed::Box::new(t)).err(), Some(Unsupported::Limits), "{offset}: {value}");
    }
    let (t, _) = fake::Fake::new();
    assert!(VirglBackend::new(std::boxed::Box::new(t)).is_ok());
}

/// Bytes the fake host's resources take when it is done with all the work
/// it was given.
fn used(c: &mut Context, host: &fake::Shared) -> usize {
    c.finish();
    host.borrow().used()
}

#[test]
fn contexts_there_is_no_memory_for_are_refused() {
    use crate::virgl::{Unsupported, VirglBackend};
    let start = |most: usize| {
        let (t, host) = fake::Fake::new();
        host.borrow_mut().most = most;
        (VirglBackend::new(std::boxed::Box::new(t)), host)
    };
    let least = start(usize::MAX).1.borrow().used();
    // However little is missing: not lost later, at a draw that needs it.
    for most in (0..least).step_by(4093).chain([least - 1]) {
        assert_eq!(start(most).0.err(), Some(Unsupported::Memory), "{most} of {least} bytes");
    }
    // With just enough, what every context needs is there: the values of
    // attributes without an array, and what clears within a scissor draw.
    let (b, host) = start(least);
    let Ok(b) = b else { panic!("refused {least} bytes") };
    let mut c = Context::new(std::boxed::Box::new(b), Config { surfaceless: true, ..Config::default() });
    host.borrow_mut().most = usize::MAX;
    let (t, f) = (c.gen_texture(), c.gen_framebuffer());
    c.bind_texture(gl::TEXTURE_2D, t);
    c.tex_storage_2d(gl::TEXTURE_2D, 1, gl::RGBA8, 4, 4);
    c.bind_framebuffer(gl::FRAMEBUFFER, f);
    c.framebuffer_texture_2d(gl::FRAMEBUFFER, gl::COLOR_ATTACHMENT0, gl::TEXTURE_2D, t, 0);
    triangle(&mut c);
    c.disable_vertex_attrib_array(0);
    host.borrow_mut().most = 0;
    c.draw_arrays(gl::TRIANGLES, 0, 3);
    c.enable(gl::SCISSOR_TEST);
    c.scissor(1, 1, 2, 2);
    c.clear(gl::COLOR_BUFFER_BIT);
    c.finish();
    no_error(&mut c);
    assert_eq!((host.borrow().draws, host.borrow().refused), (2, 0));
}

/// What a context lets go of makes room for what it makes next, though the
/// host counts it until the GPU is done with it.
#[test]
fn images_find_room_in_what_was_let_go() {
    let (mut c, host) = fake_context(64, 64);
    host.borrow_mut().signals = fake::Signals::WhenWaitedFor;
    let window = 2 * 64 * 64 * 4;
    let room = used(&mut c, &host) + window / 2;
    host.borrow_mut().most = room;
    // A window at one size after another, drawn into at each.
    for i in 0..20 {
        c.clear(gl::COLOR_BUFFER_BIT | gl::DEPTH_BUFFER_BIT);
        c.flush();
        c.resize(60 + i % 4, 64);
        assert!(c.default_color_buffer().is_some(), "size {i}");
        assert_eq!(c.get_integer(gl::DEPTH_BITS), 24, "size {i}");
    }
    // A texture in place of another.
    let room = used(&mut c, &host) + 90_000;
    host.borrow_mut().most = room;
    for i in 0..20 {
        let t = c.gen_texture();
        c.bind_texture(gl::TEXTURE_2D, t);
        c.tex_storage_2d(gl::TEXTURE_2D, 1, gl::RGBA8, 128 + i % 4, 128);
        no_error(&mut c);
        c.tex_sub_image_2d(gl::TEXTURE_2D, 0, 0, 0, 1, 1, gl::RGBA, gl::UNSIGNED_BYTE, &[1u8; 4][..]);
        c.delete_textures(&[t]);
    }
    // And in place of buffers, which the context keeps for new ones.
    host.borrow_mut().most = usize::MAX;
    let buffers: Vec<u32> = (0..8)
        .map(|_| {
            let b = c.gen_buffer();
            c.bind_buffer(gl::ARRAY_BUFFER, b);
            c.buffer_data(gl::ARRAY_BUFFER, &[7; 100_000], gl::STATIC_DRAW);
            b
        })
        .collect();
    let before = used(&mut c, &host);
    c.delete_buffers(&buffers);
    assert_eq!(used(&mut c, &host), before, "they are kept");
    host.borrow_mut().most = before;
    let t = c.gen_texture();
    c.bind_texture(gl::TEXTURE_2D, t);
    c.tex_storage_2d(gl::TEXTURE_2D, 1, gl::RGBA8, 400, 400);
    no_error(&mut c);
}

/// Where nothing is let go, a refusal is final, and costs no wait for the
/// GPU: a program that asks again and again would stand still otherwise.
#[test]
fn refusals_wait_for_the_gpu_only_if_that_may_help() {
    let (mut c, host) = fake_context(4, 4);
    host.borrow_mut().signals = fake::Signals::WhenWaitedFor;
    c.clear(gl::COLOR_BUFFER_BIT);
    c.flush();
    let room = host.borrow().used() + 1000;
    host.borrow_mut().most = room;
    let (waits, refused) = (host.borrow().waits, host.borrow().refused);
    for _ in 0..10 {
        let t = c.gen_texture();
        c.bind_texture(gl::TEXTURE_2D, t);
        c.tex_storage_2d(gl::TEXTURE_2D, 1, gl::RGBA8, 64, 64);
        assert_eq!(c.get_error(), gl::OUT_OF_MEMORY);
    }
    // The first waits for the clear, and asks twice.
    let h = host.borrow();
    assert_eq!((h.waits - waits, h.refused - refused), (1, 11));
}

/// A window whose buffers there was no memory for gets them when there is:
/// at its next frame, or when its size is set again.
#[test]
fn windows_get_the_buffers_they_were_refused() {
    let (mut c, host) = fake_context(16, 16);
    let bits = |c: &mut Context| (c.default_color_buffer().is_some(), c.get_integer(gl::DEPTH_BITS));
    let small = used(&mut c, &host);
    // Room for the image at the next size, and none for its depth.
    host.borrow_mut().most = small - 2 * 16 * 16 * 4 + 40 * 40 * 4;
    c.resize(40, 40);
    assert_eq!(bits(&mut c), (true, 0));
    c.resize(40, 40);
    assert_eq!(bits(&mut c), (true, 0));
    host.borrow_mut().most = usize::MAX;
    c.resize(40, 40);
    assert_eq!(bits(&mut c), (true, 24));
    let made = host.borrow().creates;
    c.resize(40, 40);
    assert_eq!(host.borrow().creates, made, "complete, it is left alone");
    // Room for neither: a frame drawn into nothing leaves the window as it
    // is, and the next has its buffers.
    host.borrow_mut().most = 0;
    c.resize(64, 64);
    assert_eq!(bits(&mut c), (false, 0));
    let mut window = vec![7u32; 64 * 64];
    let mut frame = |c: &mut Context| {
        c.clear_color(1.0, 0.0, 0.0, 1.0);
        c.clear(gl::COLOR_BUFFER_BIT);
        let drawn = c.default_color_buffer().is_some() && read_rgba(c, 64, 64)[..4] == [255, 0, 0, 255];
        c.present_to(&mut Present::new(&mut window, 64, 64, 64, true).unwrap());
        no_error(c);
        (drawn, window.iter().all(|&p| p == 7))
    };
    assert_eq!(frame(&mut c), (false, true));
    host.borrow_mut().most = usize::MAX;
    assert!(!frame(&mut c).0, "drawn before it has its buffers");
    assert_eq!(bits(&mut c), (true, 24));
    assert_eq!(frame(&mut c), (true, false));
}

/// Whether the host records transform feedback is not taken as answered
/// where there was no memory to find out.
#[test]
fn the_check_of_the_host_s_feedback_is_made_when_there_is_memory() {
    use crate::virgl::protocol::CMD_SET_STREAMOUT_TARGETS;
    let (mut c, host) = fake_context(1, 1);
    let v = c.create_shader(gl::VERTEX_SHADER);
    c.shader_source(
        v,
        &["#version 300 es\nout float id; void main() { gl_Position = vec4(0); id = float(gl_VertexID); }"],
    );
    c.compile_shader(v);
    let f = c.create_shader(gl::FRAGMENT_SHADER);
    c.shader_source(f, &["#version 300 es\nprecision mediump float; out vec4 o; void main() { o = vec4(1); }"]);
    c.compile_shader(f);
    let p = c.create_program();
    c.attach_shader(p, v);
    c.attach_shader(p, f);
    c.transform_feedback_varyings(p, &["id"], gl::INTERLEAVED_ATTRIBS);
    c.link_program(p);
    c.use_program(p);
    let out = c.gen_buffer();
    c.bind_buffer_base(gl::TRANSFORM_FEEDBACK_BUFFER, 0, out);
    c.buffer_data_size(gl::TRANSFORM_FEEDBACK_BUFFER, 16, gl::STREAM_READ);
    let mut capture = |most: usize| {
        host.borrow_mut().most = most;
        c.begin_transform_feedback(gl::POINTS);
        c.draw_arrays(gl::POINTS, 0, 4);
        c.end_transform_feedback();
        no_error(&mut c);
        let got = c.map_buffer_range(gl::TRANSFORM_FEEDBACK_BUFFER, 0, 16, gl::MAP_READ_BIT).unwrap().to_vec();
        c.unmap_buffer(gl::TRANSFORM_FEEDBACK_BUFFER);
        // Right either way: the fake host records nothing.
        let got = got.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b));
        assert!(got.eq([0.0, 1.0, 2.0, 3.0]));
        host.borrow().sent(CMD_SET_STREAMOUT_TARGETS)
    };
    assert_eq!(capture(0), 0, "nothing to find out with");
    let checked = capture(usize::MAX);
    assert_ne!(checked, 0);
    assert_eq!(capture(usize::MAX), checked, "once found out, it is known");
}

/// Reading needs memory where the host cannot read an image back as it is.
/// Without it, the program is told, and gets no pixels of anything else.
#[test]
fn reads_there_is_no_memory_for_fail() {
    use crate::virgl::VirglBackend;
    use crate::virgl::protocol::format;
    let (mut t, host) = fake::Fake::new();
    // A host that cannot read back 16-bit floats (`supported_readback_formats`
    // is at 560).
    let f = format::R16G16B16A16_FLOAT;
    t.caps[560 + f as usize / 8] &= !(1 << (f % 8));
    let b = VirglBackend::new(std::boxed::Box::new(t)).expect("the fake host suits the renderer");
    let mut c = Context::new(std::boxed::Box::new(b), Config::default());
    let (t, f) = (c.gen_texture(), c.gen_framebuffer());
    c.bind_texture(gl::TEXTURE_2D, t);
    c.tex_storage_2d(gl::TEXTURE_2D, 1, gl::RGBA16F, 4, 4);
    c.bind_framebuffer(gl::FRAMEBUFFER, f);
    c.framebuffer_texture_2d(gl::FRAMEBUFFER, gl::COLOR_ATTACHMENT0, gl::TEXTURE_2D, t, 0);
    let mut read = |most: usize| {
        host.borrow_mut().most = most;
        let mut out = [7u8; 4 * 4 * 8];
        c.read_pixels(0, 0, 4, 4, gl::RGBA, gl::HALF_FLOAT, &mut out[..]);
        (c.get_error(), out == [7; 4 * 4 * 8])
    };
    assert_eq!(read(0), (gl::OUT_OF_MEMORY, true));
    assert_eq!(read(usize::MAX), (gl::NO_ERROR, false));
}

/// A host has few constant buffers for each stage: a program with as many
/// uniform blocks as both may have together must not name others (the fake
/// host panics at them, where Veda's renderer would end the context).
#[test]
fn uniform_blocks_go_to_constant_buffers_there_are() {
    use crate::virgl::protocol::{CMD_DRAW_VBO, CMD_SET_UNIFORM_BUFFER};
    let (mut c, host) = fake_context(1, 1);
    pipeline::draw_with_all_uniform_blocks(&mut c);
    c.flush();
    let most = c.get_integer(gl::MAX_COMBINED_UNIFORM_BLOCKS) as usize;
    assert_eq!((host.borrow().sent(CMD_SET_UNIFORM_BUFFER), host.borrow().sent(CMD_DRAW_VBO)), (most, 1));
}

/// Boxes that reach outside their images are the client's to clip: the
/// host would end the context.
#[test]
fn blits_name_only_what_lies_in_their_images() {
    let (mut c, host) = fake_context(33, 14);
    let (r, f) = (c.gen_renderbuffer(), c.gen_framebuffer());
    c.bind_renderbuffer(gl::RENDERBUFFER, r);
    c.renderbuffer_storage(gl::RENDERBUFFER, gl::RGBA8, 8, 51);
    c.bind_framebuffer(gl::READ_FRAMEBUFFER, f);
    c.framebuffer_renderbuffer(gl::READ_FRAMEBUFFER, gl::COLOR_ATTACHMENT0, gl::RENDERBUFFER, r);
    let sent = || host.borrow().sent(crate::virgl::protocol::CMD_BLIT);
    let mut blit = |s: [i32; 4], d: [i32; 4]| {
        let before = sent();
        let bits = gl::COLOR_BUFFER_BIT;
        c.blit_framebuffer(s[0], s[1], s[2], s[3], d[0], d[1], d[2], d[3], bits, gl::NEAREST);
        c.flush();
        no_error(&mut c);
        sent() - before
    };
    assert_eq!(blit([0, 0, 9, 14], [0, 0, 9, 14]), 1);
    assert_eq!(blit([8, 0, 2, 51], [i32::MAX, 0, i32::MIN, 14]), 1);
    assert_eq!(blit([8, 0, 9, 14], [0, 0, 1, 14]), 0);
    let ends = [i32::MIN, -(1 << 24), -40, -1, 0, 1, 7, 8, 9, 14, 33, 50, 51, 52, 1 << 24, (1 << 24) + 1, i32::MAX];
    let mut state = 1u64;
    let mut any = || {
        state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        ends[(state >> 33) as usize % ends.len()]
    };
    let drawn: usize = (0..20_000).map(|_| blit([(); 4].map(|_| any()), [(); 4].map(|_| any()))).sum();
    assert!((500..19_500).contains(&drawn), "{drawn}");
}
