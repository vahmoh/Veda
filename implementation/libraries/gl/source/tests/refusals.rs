// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What Veda's renderer refuses: the library's own commands with one
//! changed on the way, shaders the library never writes, and more memory
//! than a context may have. The renderer serves every program from one
//! process of the driver VM, and Mesa's drivers take what they are given at
//! its word, so whatever a program may send that is wrong has to stop at the
//! renderer's decoder (`implementation/guests/linux/renderer/decoder`).
//!
//! With `GL_TEST_BACKEND=gallium`; the other renderers are not Veda's, and
//! skip these.

use core::ops::Range;
use std::println;
use std::string::String;
use std::sync::{Arc, Mutex};

use super::*;
use crate::backend::OutOfMemory;
use crate::format::SIZED;
use crate::virgl::formats::candidates;
use crate::virgl::gallium::GalliumTransport;
use crate::virgl::protocol::*;
use crate::virgl::{Lost, ResourceArgs, Transport, VirglBackend};

/// Veda's renderer, if the tests run on it; `None` (the test skipped)
/// otherwise.
fn renderer() -> Option<GalliumTransport> {
    if !std::env::var("GL_TEST_BACKEND").is_ok_and(|v| v == "gallium") {
        println!("skipped: only Veda's renderer has its decoder");
        return None;
    }
    Some(GalliumTransport::new().expect("Veda's renderer"))
}

// ---- Commands -------------------------------------------------------------

/// Changes a command: its words, the header first. How many they are then is
/// put into the header, and none are no command.
type Change = Box<dyn FnMut(&mut Vec<u32>) + Send>;

/// Veda's renderer, given the library's commands as `change` leaves them.
struct Changed {
    renderer: GalliumTransport,
    change: Change,
    /// Why it refused them, if it did: it is given no more from then on.
    refused: Arc<Mutex<Option<String>>>,
}

impl Changed {
    /// Whether it still takes commands.
    fn takes(&self) -> Result<(), Lost> {
        if self.refused.lock().unwrap().is_some() { Err(Lost) } else { Ok(()) }
    }
}

impl Transport for Changed {
    fn caps(&self) -> &[u8] {
        self.renderer.caps()
    }

    fn shared(&self) -> (*mut u8, usize) {
        self.renderer.shared()
    }

    fn create_resource(&mut self, args: &ResourceArgs, backing: Option<Range<usize>>) -> Result<u32, OutOfMemory> {
        self.renderer.create_resource(args, backing)
    }

    fn destroy_resource(&mut self, handle: u32) {
        self.renderer.destroy_resource(handle);
    }

    fn zeroes_new_resources(&self) -> bool {
        self.renderer.zeroes_new_resources()
    }

    fn max_submit_words(&self) -> usize {
        self.renderer.max_submit_words()
    }

    fn submit(&mut self, commands: &[u32]) -> Result<(), Lost> {
        self.takes()?;
        let mut words = Vec::new();
        let mut rest = commands;
        while let Some(head) = rest.first() {
            let (command, others) = rest.split_at(1 + (head >> 16) as usize);
            rest = others;
            let mut command = command.to_vec();
            (self.change)(&mut command);
            if let Some(more) = command.len().checked_sub(1) {
                command[0] = command[0] & 0xffff | (more as u32) << 16;
                words.append(&mut command);
            }
        }
        self.renderer.try_submit(&words).map_err(|why| {
            *self.refused.lock().unwrap() = Some(why);
            Lost
        })
    }

    fn fence(&mut self) -> Result<u64, Lost> {
        self.takes()?;
        self.renderer.fence()
    }

    fn signaled(&mut self, fence: u64) -> bool {
        self.renderer.signaled(fence)
    }

    fn wait(&mut self, fence: u64, timeout_ns: u64) -> Result<bool, Lost> {
        self.takes()?;
        self.renderer.wait(fence, timeout_ns)
    }
}

/// Draws with most of what a program gives its GPU: two vertex attributes,
/// plain uniforms, a uniform block and a cube map, counted by a query. The
/// image, of two by two.
fn draw(c: &mut Context) -> Vec<u8> {
    let p = program(
        c,
        "#version 300 es\n\
         in vec2 pos; in float shade; out float v;\n\
         void main() { v = shade; gl_Position = vec4(pos, 0.0, 1.0); }",
        "#version 300 es\n\
         precision highp float;\n\
         in float v; uniform vec4 tint[2]; uniform Block { vec4 a, b; }; uniform samplerCube cube; out vec4 o;\n\
         void main() { o = (tint[0] + tint[1]) * v + a * b + texture(cube, vec3(1.0, v, v)); }",
    );
    c.use_program(p);
    let tint = c.get_uniform_location(p, "tint");
    c.uniformfv(tint, 4, &[0.25; 8]);
    let block = c.get_uniform_block_index(p, "Block");
    c.uniform_block_binding(p, block, 0);
    let values = buffer_f32(c, gl::UNIFORM_BUFFER, &[0.5; 8]);
    c.bind_buffer_base(gl::UNIFORM_BUFFER, 0, values);
    let t = c.gen_texture();
    c.bind_texture(gl::TEXTURE_CUBE_MAP, t);
    c.tex_storage_2d(gl::TEXTURE_CUBE_MAP, 1, gl::RGBA8, 1, 1);
    buffer_f32(c, gl::ARRAY_BUFFER, &[-1.0, -1.0, 0.0, 3.0, -1.0, 0.5, -1.0, 3.0, 1.0]);
    for (name, size, offset) in [("pos", 2, 0), ("shade", 1, 8)] {
        let at = c.get_attrib_location(p, name) as u32;
        c.enable_vertex_attrib_array(at);
        c.vertex_attrib_pointer(at, size, gl::FLOAT, false, 12, offset);
    }
    let q = c.gen_query();
    c.begin_query(gl::ANY_SAMPLES_PASSED, q);
    c.draw_arrays(gl::TRIANGLES, 0, 3);
    c.end_query(gl::ANY_SAMPLES_PASSED);
    no_error(c);
    // Everything goes to the renderer.
    read_rgba(c, 2, 2)
}

/// What [`draw`] shows, its commands changed by `change`, or why the
/// renderer refuses it.
fn drawn(change: impl FnMut(&mut Vec<u32>) + Send + 'static) -> Result<Vec<u8>, String> {
    let refused = Arc::default();
    let renderer = GalliumTransport::new().expect("Veda's renderer");
    let changed = Changed { renderer, change: Box::new(change), refused: Arc::clone(&refused) };
    let backend = VirglBackend::new(Box::new(changed)).expect("a renderer that can be used");
    let image = draw(&mut Context::new(Box::new(backend), Config { width: 2, height: 2, ..Config::default() }));
    refused.lock().unwrap().take().map_or(Ok(image), Err)
}

/// Why the renderer refuses `what`, which is not allowed: [`draw`], its
/// commands changed by `change`.
fn refusal(what: &str, change: impl FnMut(&mut Vec<u32>) + Send + 'static) -> String {
    drawn(change).err().unwrap_or_else(|| panic!("the renderer took {what}"))
}

#[test]
fn commands_are_refused_that_would_lead_a_driver_astray() {
    if renderer().is_none() {
        return;
    }
    drawn(|_| ()).expect("as the library draws");
    let kind = |w: &[u32]| w[0] & 0xffff;
    const VIEW: u32 = cmd0(CMD_CREATE_OBJECT, OBJ_SAMPLER_VIEW, 0);
    let cases: [(&str, &str, Change); 8] = [
        (
            "constants shorter than the shader declares",
            "constant buffer 0",
            Box::new(move |w| {
                // Its stage and buffer, and one vector of the two.
                if kind(w) == CMD_SET_CONSTANT_BUFFER && w[1] == SHADER_FRAGMENT {
                    w.truncate(1 + 2 + 4);
                }
            }),
        ),
        (
            "a uniform block shorter than the shader declares",
            "constant buffer 1",
            Box::new(move |w| {
                if kind(w) == CMD_SET_UNIFORM_BUFFER {
                    w[4] = 16;
                }
            }),
        ),
        (
            "fewer vertex elements than the shader reads",
            "1 vertex elements",
            Box::new(move |w| {
                // Its handle, and one element of the two.
                if kind(w) == cmd0(CMD_CREATE_OBJECT, OBJ_VERTEX_ELEMENTS, 0) {
                    w.truncate(1 + 1 + 4);
                }
            }),
        ),
        (
            "vertices from past the end of their buffer",
            "past the end",
            Box::new(move |w| {
                if kind(w) == CMD_SET_VERTEX_BUFFERS {
                    w[2] = 1 << 20;
                }
            }),
        ),
        (
            "a vertex element further into the vertex than GPUs reach",
            "vertex element",
            Box::new(move |w| {
                if kind(w) == cmd0(CMD_CREATE_OBJECT, OBJ_VERTEX_ELEMENTS, 0) {
                    w[2] = 2048;
                }
            }),
        ),
        (
            "a cube map of five faces",
            "cube map",
            Box::new(move |w| {
                if kind(w) == VIEW {
                    w[4] = 4 << 16;
                }
            }),
        ),
        (
            "depth and stencil where the image has colors",
            "format",
            Box::new(move |w| {
                if kind(w) == VIEW {
                    w[3] = w[3] & 0xff00_0000 | format::S8_UINT_Z24_UNORM;
                }
            }),
        ),
        (
            "the result of a query that never began",
            "has not ended",
            Box::new(move |w| {
                if matches!(kind(w), CMD_BEGIN_QUERY | CMD_END_QUERY) {
                    w.clear();
                }
            }),
        ),
    ];
    for (what, why, change) in cases {
        let refused = refusal(what, change);
        assert!(refused.contains(why), "{what}: {refused}");
    }
}

#[test]
fn states_are_refused_that_opengl_es_does_not_have() {
    if renderer().is_none() {
        return;
    }
    const VIEWPORT: u32 = CMD_SET_VIEWPORT_STATE;
    const DRAW: u32 = CMD_DRAW_VBO;
    const BLEND: u32 = cmd0(CMD_CREATE_OBJECT, OBJ_BLEND, 0);
    const RASTERIZER: u32 = cmd0(CMD_CREATE_OBJECT, OBJ_RASTERIZER, 0);
    const DEPTH_STENCIL: u32 = cmd0(CMD_CREATE_OBJECT, OBJ_DSA, 0);
    const SAMPLER: u32 = cmd0(CMD_CREATE_OBJECT, OBJ_SAMPLER_STATE, 0);
    const ELEMENTS: u32 = cmd0(CMD_CREATE_OBJECT, OBJ_VERTEX_ELEMENTS, 0);
    // Each with a word of one command set in the bits given: the first is
    // the command's own, the second an object's handle.
    let cases = [
        ("a logic operation", "a blend state", BLEND, 2, 1 << 1, 1 << 1),
        ("which logic operation", "a blend state", BLEND, 3, !0, 5),
        ("a second color to blend with", "a blend state", BLEND, 4, 0x1f << 4, 0x09 << 4),
        ("flat colors", "a rasterizer state", RASTERIZER, 2, 1, 1),
        ("colors for the back", "a rasterizer state", RASTERIZER, 2, 1 << 5, 1 << 5),
        ("inputs of every sample", "a rasterizer state", RASTERIZER, 2, 1 << 31, 1 << 31),
        ("inputs that become points' coordinates", "a rasterizer state", RASTERIZER, 4, !0, 1),
        ("planes to clip at", "a rasterizer state", RASTERIZER, 5, !0, 1 << 24),
        ("a test of alpha", "a depth-stencil state", DEPTH_STENCIL, 2, 1 << 8, 1 << 8),
        ("textures that go on with a border", "a sampler state", SAMPLER, 2, 7, 3),
        ("textures mirrored once", "a sampler state", SAMPLER, 2, 7 << 6, 5 << 6),
        ("a view mirrored from side to side", "viewport 0", VIEWPORT, 2, 1 << 31, 1 << 31),
        ("a view further out than windows are", "viewport 0", VIEWPORT, 5, !0, 1e12f32.to_bits()),
        ("a view of no number", "viewport 0", VIEWPORT, 7, !0, f32::NAN.to_bits()),
        ("vertices of depth and stencil", "vertex element 0", ELEMENTS, 5, !0, format::S8_UINT_Z24_UNORM),
        ("quads", "primitive 7", DRAW, 3, !0, 7),
    ];
    for (what, why, kind, at, bits, value) in cases {
        let refused = refusal(what, move |w| {
            if w[0] & 0xffff == kind {
                w[at] = w[at] & !bits | value;
            }
        });
        assert!(refused.contains(why), "{what}: {refused}");
    }
}

/// A square image of colors that may be drawn into and sampled.
fn colors(size: u32) -> ResourceArgs {
    ResourceArgs {
        target: TARGET_2D,
        format: format::R8G8B8A8_UNORM,
        bind: BIND_RENDER_TARGET | BIND_SAMPLER_VIEW,
        width: size,
        height: size,
        depth: 1,
        array_size: 1,
        ..Default::default()
    }
}

#[test]
fn blits_are_refused_that_reach_outside_their_images() {
    let Some(mut t) = renderer() else { return };
    let [to, from] = [(); 2].map(|()| t.create_resource(&colors(8), None).expect("an image"));
    // Boxes: where they begin, and their sizes, which mirror if negative.
    let mut masked = |mask: u32, dst: [i32; 6], src: [i32; 6]| {
        let mut w = vec![cmd0(CMD_BLIT, 0, 21), mask, 0, 0];
        for (image, area) in [(to, dst), (from, src)] {
            w.extend([image, 0, format::R8G8B8A8_UNORM]);
            w.extend(area.map(|n| n as u32));
        }
        t.try_submit(&w)
    };
    let whole = [0, 0, 0, 8, 8, 1];
    // Some of the colors, as no blit of OpenGL's does.
    assert!(masked(MASK_RGBA & !1, whole, whole).is_err(), "the renderer took a blit without red");
    let mut blit = |dst, src| masked(MASK_RGBA, dst, src);
    assert_eq!(blit(whole, whole), Ok(()));
    assert_eq!(blit([8, 0, 0, -8, 8, 1], [0, 8, 0, 8, -8, 1]), Ok(()), "mirrored both ways");
    for (dst, src) in [
        ([0, 0, 0, 9, 8, 1], whole),
        (whole, [1, 0, 0, 8, 8, 1]),
        (whole, [7, 0, 0, -8, 8, 1]),
        // Sizes that have no opposite, or edges no number has.
        (whole, [5, 0, 0, i32::MIN, 8, 1]),
        ([5, 0, 0, -5, 8, 1], [5, 0, 0, i32::MIN, 8, 1]),
        ([0, 5, 0, 8, -5, 1], [0, 5, 0, 8, i32::MIN, 1]),
        ([5, 0, 0, i32::MIN, 8, 1], whole),
        ([8, 0, 0, -8, 8, 1], [i32::MAX, 0, 0, i32::MAX, 8, 1]),
        // Images mirrored behind each other, or more of them than go in.
        ([0, 0, 1, 8, 8, -1], [0, 0, 1, 8, 8, -1]),
        (whole, [0, 0, 1, 8, 8, -1]),
        ([0, 0, 0, 8, 8, 0], whole),
    ] {
        assert!(blit(dst, src).is_err(), "the renderer took {src:?} to {dst:?}");
    }
}

/// Drivers support many formats that no API would ask them for, and fail on
/// some: Intel's divides by the bytes of a texel, and `R1_UNORM` has eight
/// texels in one.
#[test]
fn images_are_refused_in_formats_that_opengl_es_does_not_have() {
    let Some(mut t) = renderer() else { return };
    // What displays show, and 24 bits of depth as either half of a texel.
    let mut used = vec![format::B8G8R8A8_UNORM, format::B8G8R8X8_UNORM, 19, 20, 21, 22];
    used.extend(SIZED.iter().flat_map(|i| candidates(i.format)).map(|c| c.0));
    for format in (0..1024).filter(|f| !used.contains(f)) {
        for bind in [BIND_SAMPLER_VIEW, BIND_RENDER_TARGET, BIND_DEPTH_STENCIL] {
            let image = ResourceArgs { format, bind, ..colors(16) };
            assert!(t.create_resource(&image, None).is_err(), "the renderer took format {format} to {bind:#x}");
        }
    }
}

#[test]
fn results_go_only_where_they_can_be_stored_at_once() {
    let Some(mut t) = renderer() else { return };
    let (shared, _) = t.shared();
    let staging = ResourceArgs {
        target: TARGET_BUFFER,
        format: format::R8_UNORM,
        bind: BIND_CUSTOM,
        width: 64,
        height: 1,
        depth: 1,
        array_size: 1,
        ..Default::default()
    };
    // In place, and at an address where Arm's processors would fault.
    for (query, at, is_written) in [(1, 0, true), (2, 65, false)] {
        let place = t.create_resource(&staging, Some(at..at + 64)).expect("memory for a result");
        let words = [
            cmd0(CMD_CREATE_OBJECT, OBJ_QUERY, 4),
            query,
            QUERY_OCCLUSION_PREDICATE,
            0,
            place,
            cmd0(CMD_BEGIN_QUERY, 0, 1),
            query,
            cmd0(CMD_END_QUERY, 0, 1),
            query,
            cmd0(CMD_GET_QUERY_RESULT, 0, 2),
            query,
            0,
        ];
        assert_eq!(t.try_submit(&words), Ok(()));
        settle(&mut t);
        // SAFETY: inside the memory shared with the renderer, which writes
        // to it only as it carries commands out.
        let state = unsafe { core::ptr::read_volatile(shared.add(at)) };
        assert_eq!(state != 0, is_written, "at {at}");
    }
}

/// One that wants a query's result waits for it itself: the renderer is one
/// for all programs, and would keep every other waiting too.
#[test]
fn the_renderer_is_not_asked_to_wait_for_results() {
    if renderer().is_none() {
        return;
    }
    let asked: Arc<Mutex<Vec<bool>>> = Arc::default();
    let seen = Arc::clone(&asked);
    let change = move |w: &mut Vec<u32>| {
        if w[0] & 0xff == CMD_GET_QUERY_RESULT {
            seen.lock().unwrap().push(w[2] != 0);
        }
    };
    let renderer = GalliumTransport::new().expect("Veda's renderer");
    let changed = Changed { renderer, change: Box::new(change), refused: Arc::default() };
    let backend = VirglBackend::new(Box::new(changed)).expect("a renderer that can be used");
    let mut c = Context::new(Box::new(backend), Config { width: 2, height: 2, ..Config::default() });
    draw(&mut c);
    // Everything is drawn over, and then nothing: both at once are too much
    // for a GPU to have done by the time they are asked for.
    let queries = [c.gen_query(), c.gen_query()];
    for (q, vertices) in queries.into_iter().zip([3, 0]) {
        c.begin_query(gl::ANY_SAMPLES_PASSED, q);
        for _ in 0..200 {
            c.draw_arrays(gl::TRIANGLES, 0, vertices);
        }
        c.end_query(gl::ANY_SAMPLES_PASSED);
    }
    let results = queries.map(|q| c.get_query_objectuiv(q, gl::QUERY_RESULT));
    no_error(&mut c);
    assert_eq!(results, [1, 0]);
    let asked = asked.lock().unwrap();
    assert!(!asked.is_empty() && !asked.contains(&true), "asked for with a wait: {asked:?}");
}

/// Mesa makes up for vertices a driver does not fetch, of its formats or
/// from as many buffers, in the renderer's process, and past the ends of the
/// buffers if a draw is: they are not to get that far.
#[test]
fn vertices_are_refused_that_the_driver_does_not_fetch() {
    let Some(mut t) = renderer() else { return };
    let mut element = |format: u32| {
        t.try_submit(&[cmd0(CMD_CREATE_OBJECT, OBJ_VERTEX_ELEMENTS, 5), 1, 0, 0, 0, format])?;
        t.try_submit(&[cmd0(CMD_DESTROY_OBJECT, OBJ_VERTEX_ELEMENTS, 1), 1])
    };
    for more in 0..4 {
        assert_eq!(element(format::R32_FLOAT + more), Ok(()));
        let fixed = element(format::R32_FIXED + more);
        if on_virgl() {
            assert!(fixed.is_err_and(|why| why.contains("vertex element")), "virgl fetches no fixed-point vertices");
        } else {
            assert_eq!(fixed, Ok(()));
        }
    }
    let mut buffers = |n: usize| {
        let mut w = vec![0; 1 + 3 * n];
        w[0] = cmd0(CMD_SET_VERTEX_BUFFERS, 0, 3 * n as u32);
        t.try_submit(&w)
    };
    assert_eq!(buffers(16), Ok(()));
    assert!(buffers(17).is_err_and(|why| why.contains("17 vertex buffers")));
}

/// Intel's GPUs are given a size less than there is, in whole numbers: that
/// of nothing would be one number, in whatever comes after the buffer.
#[test]
fn captures_go_into_whole_numbers_of_a_buffer() {
    let Some(mut t) = renderer() else { return };
    let buffer = ResourceArgs {
        target: TARGET_BUFFER,
        format: format::R8_UNORM,
        bind: BIND_VERTEX_BUFFER,
        width: 64,
        ..colors(1)
    };
    let buffer = t.create_resource(&buffer, None).expect("a buffer");
    let mut target = |at: u32, size: u32| {
        t.try_submit(&[cmd0(CMD_CREATE_OBJECT, OBJ_STREAMOUT_TARGET, 4), 1, buffer, at, size])?;
        t.try_submit(&[cmd0(CMD_DESTROY_OBJECT, OBJ_STREAMOUT_TARGET, 1), 1])
    };
    for (at, size) in [(0, 64), (60, 4)] {
        assert_eq!(target(at, size), Ok(()), "{size} bytes at {at}");
    }
    for (at, size) in [(0, 0), (64, 0), (0, 2), (0, 63), (2, 4), (60, 8), (0, 68), (u32::MAX - 3, 8)] {
        assert!(target(at, size).is_err(), "the renderer took {size} bytes at {at}");
    }
}

// ---- Memory ---------------------------------------------------------------

const MIB: u64 = 1 << 20;

/// Waits until the GPU is done with everything so far.
fn settle(t: &mut GalliumTransport) {
    let fence = t.fence().expect("a fence");
    assert!(matches!(t.wait(fence, u64::MAX), Ok(true)));
}

/// Makes one of the smallest objects there are, `handle`; and destroys it.
fn state(handle: u32) -> [u32; 6] {
    [cmd0(CMD_CREATE_OBJECT, OBJ_DSA, 5), handle, 0, 0, 0, 0]
}

fn no_state(handle: u32) -> [u32; 2] {
    [cmd0(CMD_DESTROY_OBJECT, OBJ_DSA, 1), handle]
}

#[test]
fn a_context_takes_no_more_memory_than_it_may() {
    let Some(mut t) = renderer() else { return };
    let image = colors(1024);
    let before = t.memory();
    let first = t.create_resource(&image, None).expect("an image");
    let cost = t.memory() - before;
    assert!((4 * MIB..=8 * MIB).contains(&cost), "4 MiB of colors count as {cost} bytes");

    // Room for two more.
    t.leave_memory(2 * cost + cost / 2);
    let mut images = vec![first];
    while let Ok(image) = t.create_resource(&image, None) {
        images.push(image);
        assert!(images.len() <= 3, "the renderer took more than it said it would");
    }
    assert_eq!(images.len(), 3);
    assert_eq!(t.memory(), before + 3 * cost);

    // One gone makes room for one, once the GPU is done with it.
    t.destroy_resource(images.pop().unwrap());
    settle(&mut t);
    let last = t.create_resource(&image, None).expect("room for one again");

    // One gone that a surface still holds does not, until the surface goes.
    let surface = [cmd0(CMD_CREATE_OBJECT, OBJ_SURFACE, 5), 1, last, image.format, 0, 0];
    assert_eq!(t.try_submit(&surface), Ok(()));
    t.destroy_resource(last);
    settle(&mut t);
    assert!(t.create_resource(&image, None).is_err(), "the image still takes its memory");
    assert_eq!(t.try_submit(&[cmd0(CMD_DESTROY_OBJECT, OBJ_SURFACE, 1), 1]), Ok(()));
    settle(&mut t);
    t.create_resource(&image, None).expect("room for one again");
}

/// The last texture a stage had in a place would else take its memory until
/// another is there.
#[test]
fn an_image_goes_with_its_last_view_even_a_bound_one() {
    let Some(mut t) = renderer() else { return };
    let args = colors(1024);
    let before = t.memory();
    let image = t.create_resource(&args, None).expect("an image");
    let rgba = 1 << 3 | 2 << 6 | 3 << 9;
    let format = args.format | TARGET_2D << 24;
    let view = [cmd0(CMD_CREATE_OBJECT, OBJ_SAMPLER_VIEW, 6), 1, image, format, 0, 0, rgba];
    assert_eq!(t.try_submit(&view), Ok(()));
    for stage in [SHADER_VERTEX, SHADER_FRAGMENT] {
        assert_eq!(t.try_submit(&[cmd0(CMD_SET_SAMPLER_VIEWS, 0, 4), stage, 3, 1, 1]), Ok(()));
    }
    t.destroy_resource(image);
    settle(&mut t);
    assert!(t.memory() >= before + 4 * MIB, "a texture is there as long as its view");
    assert_eq!(t.try_submit(&[cmd0(CMD_DESTROY_OBJECT, OBJ_SAMPLER_VIEW, 1), 1]), Ok(()));
    settle(&mut t);
    assert_eq!(t.memory(), before);
}

#[test]
fn every_part_of_an_image_counts() {
    let buffer = ResourceArgs {
        target: TARGET_BUFFER,
        format: format::R8_UNORM,
        bind: BIND_VERTEX_BUFFER,
        width: 8 << 20,
        ..colors(1)
    };
    for (what, args, bytes) in [
        ("levels", ResourceArgs { last_level: 10, ..colors(1024) }, 4 * MIB * 4 / 3),
        ("layers", ResourceArgs { target: TARGET_2D_ARRAY, array_size: 8, ..colors(512) }, 8 * MIB),
        ("faces", ResourceArgs { target: TARGET_CUBE, array_size: 6, ..colors(512) }, 6 * MIB),
        ("slices", ResourceArgs { target: TARGET_3D, depth: 128, bind: BIND_SAMPLER_VIEW, ..colors(128) }, 8 * MIB),
        ("bytes", buffer, 8 * MIB),
    ] {
        let Some(mut t) = renderer() else { return };
        let before = t.memory();
        t.create_resource(&args, None).unwrap_or_else(|_| panic!("an image with {what}"));
        settle(&mut t);
        // Twice at most (with virgl, a buffer's bytes are here and on the
        // host), and what a resource itself takes.
        let cost = t.memory() - before;
        assert!((bytes..=2 * bytes + 4096).contains(&cost), "{bytes} bytes of {what} count as {cost}");
        // And one more is refused where fewer bytes are left.
        t.leave_memory(bytes - 1);
        assert!(t.create_resource(&args, None).is_err(), "{what}");
    }
}

#[test]
fn objects_and_shaders_count_too() {
    let Some(mut t) = renderer() else { return };
    let start = t.memory();
    t.leave_memory(MIB);
    // Small ones, each with a handle of its own, in that and what is set
    // aside for them; then one handle's again and again, which holds one at
    // a time.
    let made = (1..).take_while(|&handle| t.try_submit(&state(handle)).is_ok()).count() as u32;
    assert!((1024..=3072).contains(&made), "{made} objects in 3 MiB");
    for handle in 1..=made {
        assert_eq!(t.try_submit(&no_state(handle)), Ok(()));
    }
    settle(&mut t);
    assert_eq!(t.memory(), start);
    for _ in 0..2 * made {
        assert_eq!(t.try_submit(&state(1)), Ok(()));
    }
    // A shader's text counts from its beginning, whether the rest comes or
    // not.
    let text = 4 * MIB as u32;
    let begun = [cmd0(CMD_CREATE_OBJECT, OBJ_SHADER, 6), 2, SHADER_VERTEX, text, 1, 0, 0];
    let refused = t.try_submit(&begun).expect_err("a shader beyond the memory left");
    assert!(refused.contains("memory"), "{refused}");
}

/// One that is refused an object or a copy has lost all it had: so there is
/// memory set aside for both, whatever others take.
#[test]
fn a_context_goes_on_where_no_memory_is_left() {
    let Some(mut t) = renderer() else { return };
    let size = 4 * MIB as u32;
    let staging =
        ResourceArgs { target: TARGET_BUFFER, format: format::R8_UNORM, bind: BIND_STAGING, width: size, ..colors(1) };
    let staging = t.create_resource(&staging, Some(0..size as usize)).expect("memory to copy through");
    let before = t.memory();
    let image = t.create_resource(&colors(1024), None).expect("an image");
    settle(&mut t);
    let cost = t.memory() - before;
    let copy = [cmd0(CMD_COPY_TRANSFER3D, 0, 14), image, 0, 0, 0, 0, 0, 0, 0, 1024, 1024, 1, staging, 0, 0];

    // What it copies through counts until the GPU is done with it.
    let start = t.memory();
    assert_eq!(t.try_submit(&copy), Ok(()));
    assert!(t.memory() >= start + 2 * MIB, "4 MiB copied count as {}", t.memory() - start);
    settle(&mut t);
    assert_eq!(t.memory(), start);

    // A shader is where images are, which with virgl is on the host.
    t.leave_memory(0);
    assert!(t.create_resource(&colors(1), None).is_err(), "an image without memory");
    let long = std::format!("{MOVE}{}", " ".repeat(64 << 10));
    assert_eq!(compile(&mut t, VERTEX, "", &long, &[0]), Ok(()));
    for handle in 2..=500 {
        assert_eq!(t.try_submit(&state(handle)), Ok(()));
    }
    for _ in 0..20 {
        assert_eq!(t.try_submit(&copy), Ok(()));
    }
    settle(&mut t);
    assert_eq!(t.memory(), start);

    // An image is made only where as much can be set aside again.
    t.leave_memory(cost);
    assert!(t.create_resource(&colors(1024), None).is_err(), "an image with none left for its objects");
    assert_eq!(t.try_submit(&[cmd0(CMD_DESTROY_OBJECT, OBJ_SHADER, 1), 1]), Ok(()));
    for handle in 2..=500 {
        assert_eq!(t.try_submit(&no_state(handle)), Ok(()));
    }
    settle(&mut t);
    t.create_resource(&colors(1024), None).expect("room for an image");
}

// ---- Shaders --------------------------------------------------------------

/// The declarations of the vertex shaders below, and of the fragment
/// shaders.
const VERTEX: &str = "VERT\nDCL IN[0]\nDCL OUT[0], POSITION\nDCL OUT[1], GENERIC[0]\nDCL CONST[0..3]\n\
    DCL TEMP[0..1]\nDCL ADDR[0]\n";
const FRAGMENT: &str = "FRAG\nDCL IN[0], GENERIC[0], PERSPECTIVE\nDCL OUT[0], COLOR[0]\nDCL SAMP[0]\n\
    DCL SVIEW[0], 2D, FLOAT\nDCL CONST[0..3]\nDCL TEMP[0..1]\nDCL ADDR[0]\n";

/// The least a shader does.
const MOVE: &str = "MOV OUT[0], IN[0]";
/// Of [`drawn_by`]'s vertices: they pass on white.
const WHITE: [&str; 2] = ["", "MOV OUT[0], IN[0]\nMOV OUT[1], IN[0].wwww"];

const CREATE_SHADER: u32 = cmd0(CMD_CREATE_OBJECT, OBJ_SHADER, 0);

/// The words that make a shader, `handle`, of `head`, the declarations `more`
/// and `code`, which captures as `captured` says (the words from
/// `SO_NUM_OUTPUTS` on).
fn shader(handle: u32, head: &str, more: &str, code: &str, captured: &[u32]) -> Vec<u32> {
    let text = std::format!("{head}{more}\nIMM[0] UINT32 {{0, 1, 2, 4294967295}}\n{code}\nEND\n\0");
    let stage = if head.starts_with("VERT") { SHADER_VERTEX } else { SHADER_FRAGMENT };
    let mut w = vec![0, handle, stage, text.len() as u32, 4096];
    w.extend(captured);
    let mut bytes = text.into_bytes();
    bytes.resize(bytes.len().next_multiple_of(4), 0);
    w.extend(bytes.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b)));
    w[0] = cmd0(CMD_CREATE_OBJECT, OBJ_SHADER, w.len() as u32 - 1);
    w
}

/// What a [`shader`] comes to.
fn compile(t: &mut GalliumTransport, head: &str, more: &str, code: &str, captured: &[u32]) -> Result<(), String> {
    t.try_submit(&shader(1, head, more, code, captured))
}

/// What [`draw`] shows with other shaders in place of its own: what each
/// declares beside a place and a color, and its code. The fragments have 32
/// constants, all of a quarter.
fn drawn_by(vertices: [&str; 2], fragments: [&str; 2]) -> Result<Vec<u8>, String> {
    const VERTEX: &str = "VERT\nDCL IN[0]\nDCL OUT[0], POSITION\nDCL OUT[1], GENERIC[0]\n";
    const FRAGMENT: &str = "FRAG\nDCL IN[0], GENERIC[0], PERSPECTIVE\nDCL OUT[0], COLOR[0]\nDCL CONST[0..31]\n\
        DCL TEMP[0..1]\nDCL ADDR[0]\n";
    let [vs, fs] =
        [(VERTEX, vertices), (FRAGMENT, fragments)].map(|(head, [more, code])| shader(0, head, more, code, &[0]));
    drawn(move |w| match w[0] & 0xffff {
        CREATE_SHADER => {
            let handle = w[1];
            w.clone_from(if w[2] == SHADER_VERTEX { &vs } else { &fs });
            w[1] = handle;
        }
        // Its stage and buffer, and the vectors.
        CMD_SET_CONSTANT_BUFFER if w[1] == SHADER_FRAGMENT => w.resize(1 + 2 + 4 * 32, 0.25f32.to_bits()),
        _ => {}
    })
}

#[test]
fn shaders_are_refused_that_the_library_never_writes() {
    let Some(mut t) = renderer() else { return };
    let mut good = |head: &str, more: &str, code: &str| {
        let refused = compile(&mut t, head, more, code, &[0]);
        assert_eq!(refused, Ok(()), "{more}\n{code}");
    };
    good(VERTEX, "DCL SV[0], VERTEXID", "UARL ADDR[0].x, SV[0].xxxx\nMOV OUT[0], CONST[ADDR[0].x+1]");
    good(VERTEX, "DCL CONST[1][0..1]", "MOV OUT[0], CONST[1][ADDR[0].x]");
    good(
        VERTEX,
        "",
        "UIF IMM[0].xxxx :4\nBGNLOOP\nBRK\nENDLOOP\nELSE :6\nMOV TEMP[0], IN[0]\nENDIF\nMOV OUT[0], TEMP[0]",
    );
    good(FRAGMENT, "", "TEX TEMP[0], IN[0], SAMP[0], 2D, IMM[0].xyz\nDDX OUT[0], TEMP[0]\nKILL");
    good(FRAGMENT, "", "TXF OUT[0], IMM[0].xxxx, SAMP[0], 2D, IMM[0].xyz");
    // Every component of the vertex's number, which has one.
    good(VERTEX, "DCL SV[0], VERTEXID\nDCL SV[1], INSTANCEID", "UADD OUT[0], SV[0].wzyx, SV[1].yyyy");

    let branches = |n: usize| {
        let begin: String = (0..n).map(|i| std::format!("UIF IMM[0].xxxx :{}\n", 2 * n - 1 - i)).collect();
        begin + &"ENDIF\n".repeat(n)
    };
    let loops = |n: usize| "BGNLOOP\n".repeat(n) + &"ENDLOOP\n".repeat(n);
    good(VERTEX, "", &branches(32));
    good(VERTEX, "", &loops(32));

    let (deep, long) = (branches(33), loops(33));
    let bad = [
        // Registers that were not declared.
        (VERTEX, "", "MOV OUT[0], TEMP[2]"),
        (VERTEX, "", "MOV OUT[0], IN[1]"),
        (VERTEX, "", "MOV OUT[0], CONST[4]"),
        (VERTEX, "", "MOV OUT[0], CONST[1][0]"),
        (VERTEX, "", "MOV OUT[0], CONST[40][0]"),
        (VERTEX, "", "MOV OUT[0], IMM[1]"),
        (VERTEX, "", "MOV OUT[0], SV[0]"),
        (VERTEX, "", "MOV OUT[0], TEMP[40000]"),
        (VERTEX, "", "MOV OUT[2], IN[0]"),
        (VERTEX, "", "MOV OUT[90], IN[0]"),
        (VERTEX, "", "MOV TEMP[2], IN[0]"),
        (VERTEX, "", "UARL ADDR[1].x, IN[0]"),
        // Registers where they have no business.
        (VERTEX, "", "MOV CONST[0], IN[0]"),
        (VERTEX, "", "MOV OUT[0], OUT[1]"),
        (VERTEX, "", "MOV OUT[0], ADDR[0]"),
        (FRAGMENT, "", "MOV OUT[0], SAMP[0]"),
        // Any but constants chosen as the shader runs, or before the first.
        (VERTEX, "", "MOV OUT[0], TEMP[ADDR[0].x]"),
        (VERTEX, "", "MOV OUT[ADDR[0].x], IN[0]"),
        (VERTEX, "", "MOV OUT[0], CONST[ADDR[0].x-1]"),
        (VERTEX, "", "MOV OUT[0], CONST[ADDR[0].x][0]"),
        // Declarations of what there is no room for, or twice.
        (VERTEX, "DCL IN[80]", MOVE),
        (VERTEX, "DCL OUT[80], GENERIC[1]", MOVE),
        (VERTEX, "DCL OUT[2], GENERIC[31]", MOVE),
        (VERTEX, "DCL OUT[2], GENERIC[0]", MOVE),
        (VERTEX, "DCL CONST[40][0..1]", MOVE),
        (VERTEX, "DCL CONST[1][0..4096]", MOVE),
        (VERTEX, "DCL TEMP[2..32767]", MOVE),
        (VERTEX, "DCL SAMP[32]", MOVE),
        (VERTEX, "DCL SVIEW[0..200], 2D, FLOAT", MOVE),
        // And of what the library has none of.
        (VERTEX, "DCL OUT[2], CLIPDIST[0]", MOVE),
        (VERTEX, "DCL SV[0], GRID_SIZE", MOVE),
        (VERTEX, "DCL BUFFER[0]", MOVE),
        (VERTEX, "PROPERTY NEXT_SHADER FRAG", MOVE),
        // Too late: the code has begun.
        (VERTEX, "", "MOV OUT[0], IN[0]\nDCL OUT[2], GENERIC[1]"),
        // Opcodes and textures of other APIs and stages.
        (VERTEX, "", "CAL :0"),
        (VERTEX, "", "RET"),
        (VERTEX, "", "KILL"),
        (FRAGMENT, "", "TG4 OUT[0], IN[0], IMM[0].xxxx, SAMP[0], 2D"),
        (FRAGMENT, "", "TEX OUT[0], IN[0], SAMP[0], 2D_MSAA"),
        (FRAGMENT, "", "TEX OUT[0], IN[0], SAMP[0], CUBE"),
        (FRAGMENT, "", "TEX OUT[0], IN[0], SAMP[1], 2D"),
        (FRAGMENT, "", "TEX OUT[0], IN[0], SAMP[0], 2D, TEMP[0].xyz"),
        (FRAGMENT, "DCL SAMP[1]\nDCL SVIEW[1], SHADOW2D, FLOAT", "TXF OUT[0], IMM[0].xxxx, SAMP[1], SHADOW2D"),
        (FRAGMENT, "DCL SAMP[1]\nDCL SVIEW[1], CUBE, FLOAT", "TXF OUT[0], IMM[0].xxxx, SAMP[1], CUBE"),
        // Blocks that end crosswise, astray or not at all.
        (VERTEX, "", "UIF IMM[0].xxxx :2\nBGNLOOP\nENDIF\nENDLOOP"),
        (VERTEX, "", "BGNLOOP\nUIF IMM[0].xxxx :3\nENDLOOP\nENDIF"),
        (VERTEX, "", "UIF IMM[0].xxxx :9\nENDIF"),
        (VERTEX, "", "UIF IMM[0].xxxx :1\nELSE :2\nELSE :3\nENDIF"),
        (VERTEX, "", "BGNLOOP"),
        (VERTEX, "", "ENDLOOP"),
        (VERTEX, "", "BRK"),
        (VERTEX, "", "BGNLOOP\nBRK\nMOV OUT[0], IN[0]\nENDLOOP"),
        (VERTEX, "", "END"),
        (VERTEX, "", &deep),
        (VERTEX, "", &long),
    ];
    for (head, more, code) in bad {
        assert!(compile(&mut t, head, more, code, &[0]).is_err(), "the renderer took\n{more}\n{code}");
    }
}

/// What no vertex passes on would be what an earlier draw, of any program,
/// left on the GPU.
#[test]
fn draws_are_refused_whose_fragments_read_what_no_vertex_passes() {
    if renderer().is_none() {
        return;
    }
    assert_eq!(drawn_by(WHITE, ["", MOVE]), Ok(vec![255; 16]));
    let refused = drawn_by(WHITE, ["DCL IN[1], GENERIC[7], PERSPECTIVE", MOVE]).err();
    assert!(refused.as_ref().is_some_and(|why| why.contains("0x80")), "{refused:?}");
}

#[test]
fn fragments_read_as_many_inputs_as_the_renderer_takes() {
    if renderer().is_none() {
        return;
    }
    let each = |numbers: Range<u32>, line: &dyn Fn(u32) -> String| numbers.map(line).collect::<String>();
    // The vertices pass on a number in each of them, and the fragments take
    // it off again.
    let numbers = each(1..32, &|i| std::format!("IMM[{i}] FLT32 {{{i}.0, {i}.0, {i}.0, {i}.0}}\n"));
    let passed = each(1..32, &|i| std::format!("MOV OUT[{i}], IMM[{i}]\n"));
    let taken =
        each(0..31, &|i| std::format!("ADD TEMP[1], IN[{i}], -IMM[{}]\nADD TEMP[0], TEMP[0], |TEMP[1]|\n", i + 1));
    let outputs = each(2..32, &|i| std::format!("DCL OUT[{i}], GENERIC[{}]\n", i - 1));
    let inputs = each(1..31, &|i| std::format!("DCL IN[{i}], GENERIC[{i}], PERSPECTIVE\n"));
    let vertices = std::format!("{numbers}{passed}MOV OUT[0], IN[0]");
    // White less what is left of them; whether it is a front (which QEMU's
    // host cannot move, only reckon with), and how far away; and where in a
    // point, which a triangle has nowhere.
    let fragments = std::format!(
        "{numbers}MOV TEMP[0], IMM[0].xxxx\n{taken}ADD OUT[0].x, IMM[1], -TEMP[0]\n\
         ADD OUT[0].y, IMM[0].xxxx, IN[32].xxxx\nMOV OUT[0].z, IN[33].wwww\nMOV OUT[0].w, IN[31].xxxx"
    );
    let builtin = "DCL IN[31], PCOORD, LINEAR\nDCL IN[32], FACE, CONSTANT\nDCL IN[33], POSITION, LINEAR";
    let image = drawn_by([&outputs, &vertices], [&(inputs + builtin), &fragments]).expect("31 of them");
    assert_eq!(image[..3], [255; 3]);
}

/// Intel's compiler took one before the first, where it could tell, for one
/// of those a shader has at hand, and read what is there.
#[test]
fn constants_that_are_not_there_are_nothing() {
    if renderer().is_none() {
        return;
    }
    if on_virgl() {
        println!("skipped: the host's own driver has to manage these");
        return;
    }
    // One before the first, and one far beyond the last that only the GPU
    // can tell.
    for number in ["IMM[0].wwww", "CONST[0].xxxx"] {
        let code = std::format!("UARL ADDR[0].x, {number}\nADD OUT[0], CONST[ADDR[0].x], CONST[31]");
        assert_eq!(drawn_by(WHITE, ["", &code]), Ok(vec![64; 16]), "{number}");
    }
}

#[test]
fn captures_are_refused_that_leave_gaps() {
    let Some(mut t) = renderer() else { return };
    // `count` components from `first` of register `register`, `at`
    // components into buffer `buffer`; and what is captured apart into
    // four buffers.
    let part = |register: u32, first: u32, count: u32, buffer: u32, at: u32| {
        [register | first << 8 | count << 10 | buffer << 13 | at << 16, 0]
    };
    let captured = |strides: [u32; 4], parts: &[[u32; 2]]| {
        let mut w = vec![parts.len() as u32];
        w.extend(strides);
        w.extend(parts.as_flattened());
        w
    };
    let (point, size) = ("DCL OUT[2], PSIZE", "MOV OUT[2].x, IN[0]");
    let whole = |i: u32| part(1, 0, 4, 0, 4 * i);
    for good in [
        captured([7, 1, 0, 0], &[part(1, 0, 4, 0, 0), part(0, 0, 3, 0, 4), part(1, 2, 1, 1, 0)]),
        captured([64, 0, 0, 0], &core::array::from_fn::<_, 16, _>(|i| whole(i as u32))),
        captured([1, 0, 0, 0], &[part(2, 0, 1, 0, 0)]),
    ] {
        assert_eq!(compile(&mut t, VERTEX, point, size, &good), Ok(()), "{good:x?}");
    }
    for (what, bad) in [
        ("a gap before the first", captured([5, 0, 0, 0], &[part(1, 0, 4, 0, 1)])),
        ("a gap between two", captured([64, 0, 0, 0], &[whole(0), whole(15)])),
        ("one over another", captured([6, 0, 0, 0], &[whole(0), part(0, 0, 4, 0, 2)])),
        ("vertices further apart", captured([8, 0, 0, 0], &[whole(0)])),
        ("vertices over one another", captured([3, 0, 0, 0], &[whole(0)])),
        (
            "more than there is room for",
            captured([68, 0, 0, 0], &core::array::from_fn::<_, 17, _>(|i| whole(i as u32))),
        ),
        ("a register that is no output", captured([4, 0, 0, 0], &[part(3, 0, 4, 0, 0)])),
        ("four of the point's size", captured([4, 0, 0, 0], &[part(2, 0, 4, 0, 0)])),
    ] {
        assert!(compile(&mut t, VERTEX, point, size, &bad).is_err(), "the renderer took {what}");
    }
    let of_fragments = captured([4, 0, 0, 0], &[part(0, 0, 4, 0, 0)]);
    assert!(compile(&mut t, FRAGMENT, "", MOVE, &of_fragments).is_err(), "the renderer took fragments' colors");
}
