// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Programs, state objects and draws.

use alloc::borrow::Cow;
use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;

use glsl::types::{Basic, Scalar};
use glsl::{Stage, tgsi};

use super::protocol::*;
use super::{VirglBackend, formats};
use crate::backend::*;

/// The vertex attribute data a shader input takes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum AttribKind {
    Float,
    Int,
    Uint,
}

/// A program: its two shaders and what drawing with it needs.
pub(super) struct Program {
    pub vs: u32,
    pub fs: u32,
    /// The attribute locations the vertex shader reads, by kind, in the
    /// order of its inputs (each draw's vertex elements).
    attribs: Vec<(u32, AttribKind)>,
    /// Default-block slots.
    slots: u32,
    writes_point_size: bool,
    /// Per stage: the samplers and uniform blocks used.
    samplers: [Vec<u32>; 2],
    blocks: [Vec<u32>; 2],
    /// The program's sampler types (by sampler index).
    sampler_types: Vec<glsl::types::Sampler>,
    /// The bytes each uniform block needs (by block index).
    block_sizes: Vec<u32>,
    /// Vertex shader variants capturing the second, third... separate
    /// transform feedback buffer (where the host captures one at a time).
    pub passes: Vec<u32>,
    /// The program as linked, for capturing in guest memory where the host
    /// cannot (see `feedback`).
    source: Arc<glsl::program::Program>,
}

/// State objects of one kind made on the host, by their words, with when
/// each was last used. A cache holds a bounded number: state that varies
/// continuously (line widths, polygon offsets, levels of detail) would
/// otherwise make objects without end. The least recently used goes first,
/// never one that is bound.
pub(super) struct Cache<K> {
    objects: BTreeMap<K, (u32, u64)>,
    clock: u64,
    limit: usize,
}

impl<K: Ord + Clone> Cache<K> {
    fn new(limit: usize) -> Cache<K> {
        Cache { objects: BTreeMap::new(), clock: 0, limit }
    }

    /// The object of `key`, if one was made (it counts as used now).
    fn get(&mut self, key: &K) -> Option<u32> {
        self.clock += 1;
        let e = self.objects.get_mut(key)?;
        e.1 = self.clock;
        Some(e.0)
    }

    /// Keeps `key`'s new object `h`. Returns the object no longer kept to
    /// make room, if any: the least recently used of those `bound` does
    /// not hold.
    fn insert(&mut self, key: K, h: u32, bound: impl Fn(u32) -> bool) -> Option<u32> {
        self.clock += 1;
        let mut evicted = None;
        if self.objects.len() >= self.limit {
            let unbound = self.objects.iter().filter(|e| !bound(e.1.0));
            if let Some((k, &(old, _))) = unbound.min_by_key(|e| e.1.1) {
                let k = k.clone();
                self.objects.remove(&k);
                evicted = Some(old);
            }
        }
        self.objects.insert(key, (h, self.clock));
        evicted
    }
}

/// How many state objects of a kind are kept: more than a draw uses at once
/// (up to two stages' samplers), and enough that what a program switches
/// between stays made.
const CACHED: usize = 64;
const CACHED_SAMPLERS: usize = 128;

/// State objects made so far, and what is bound.
pub(super) struct States {
    pub(super) blend: Cache<[u32; 10]>,
    pub(super) dsa: Cache<[u32; 4]>,
    pub(super) rasterizer: Cache<[u32; 8]>,
    pub(super) samplers: Cache<[u32; 8]>,
    pub(super) elements: Cache<Vec<u32>>,
    pub(super) bound: Bound,
    /// The current values of attributes without arrays, as uploaded.
    current: Vec<[u32; 4]>,
}

impl Default for States {
    fn default() -> States {
        States {
            blend: Cache::new(CACHED),
            dsa: Cache::new(CACHED),
            rasterizer: Cache::new(CACHED),
            samplers: Cache::new(CACHED_SAMPLERS),
            elements: Cache::new(CACHED),
            bound: Bound::default(),
            current: Vec::new(),
        }
    }
}

/// What the host has bound (empty or zero: unknown).
#[derive(Default)]
pub(super) struct Bound {
    blend: u32,
    dsa: u32,
    rasterizer: u32,
    elements: u32,
    vs: u32,
    fs: u32,
    framebuffer: Vec<u32>,
    viewport: Vec<u32>,
    scissor: Vec<u32>,
    stencil_ref: Option<u32>,
    blend_color: Vec<u32>,
    sample_mask: Option<u32>,
    vertex_buffers: Vec<u32>,
    index_buffer: Vec<u32>,
    views: [Vec<u32>; 2],
    sampler_states: [Vec<u32>; 2],
    constants: [Vec<u32>; 2],
    ubos: [Vec<u32>; 2],
}

impl Bound {
    /// Forgets what constants a stage has (they were set elsewhere).
    pub fn constants_invalidate(&mut self, stage: usize) {
        self.constants[stage].clear();
    }

    pub fn vertex_buffers_set(&mut self, w: Vec<u32>) {
        self.vertex_buffers = w;
    }

    /// A resource is gone: forgets the bindings that name it, as the host
    /// may give its handle to a new one.
    pub fn forget_resource(&mut self, id: u32) {
        if self.vertex_buffers.as_chunks::<3>().0.iter().any(|b| b[2] == id) {
            self.vertex_buffers.clear();
        }
        if self.index_buffer.first() == Some(&id) {
            self.index_buffer.clear();
        }
        for u in &mut self.ubos {
            if u.as_chunks::<5>().0.iter().any(|b| b[4] == id) {
                u.clear();
            }
        }
    }

    /// An object is gone: forgets the bindings that name it, as its handle
    /// may be given to a new one.
    pub fn forget_object(&mut self, h: u32) {
        for b in [&mut self.blend, &mut self.dsa, &mut self.rasterizer, &mut self.elements, &mut self.vs, &mut self.fs]
        {
            if *b == h {
                *b = 0;
            }
        }
        // Surfaces (after the count), views and sampler states (after the
        // stage and the first slot).
        if self.framebuffer.get(1..).is_some_and(|w| w.contains(&h)) {
            self.framebuffer.clear();
        }
        for list in self.views.iter_mut().chain(&mut self.sampler_states) {
            if list.get(2..).is_some_and(|w| w.contains(&h)) {
                list.clear();
            }
        }
    }
}

/// The stream output description of a vertex shader (the words after
/// `SO_NUM_OUTPUTS`, with it), for transform feedback: of every captured
/// varying, or (`only`) of one, into buffer 0.
fn stream_output(l: &glsl::link::Linked, vs: &tgsi::Shader, only: Option<usize>) -> Vec<u32> {
    if l.feedback.is_empty() {
        return vec![0];
    }
    /// Consecutive components of an output register, captured one after the
    /// other.
    struct Captured {
        register: u32,
        first: u8,
        components: u32,
        buffer: usize,
        offset: u32,
    }
    let mut strides = [0u32; 4];
    let mut outputs: Vec<Captured> = Vec::new();
    for (i, f) in l.feedback.iter().enumerate() {
        if only.is_some_and(|o| o != i) {
            continue;
        }
        let buffer = if l.feedback_separate && only.is_none() { i.min(3) } else { 0 };
        let mut add = |(register, component): (u32, u8)| {
            let offset = strides[buffer];
            strides[buffer] += 1;
            match outputs.last_mut() {
                Some(c)
                    if c.register == register
                        && c.buffer == buffer
                        && u32::from(c.first) + c.components == u32::from(component)
                        && c.offset + c.components == offset =>
                {
                    c.components += 1;
                }
                _ => outputs.push(Captured { register, first: component, components: 1, buffer, offset }),
            }
        };
        if f.position {
            (0..4).for_each(|c| add((vs.position.unwrap_or(0), c)));
        } else if f.point_size {
            add((vs.point_size.unwrap_or(0), 0));
        } else {
            f.places().for_each(|from| add(vs.varyings.get(&from).copied().unwrap_or((0, 0))));
        }
    }
    let mut w = vec![outputs.len() as u32];
    w.extend_from_slice(&strides);
    for c in outputs {
        let buffer = c.buffer as u32;
        w.push(c.register | (u32::from(c.first) << 8) | (c.components << 10) | (buffer << 13) | (c.offset << 16));
        w.push(0);
    }
    w
}

fn text_words(b: &[u8]) -> impl Iterator<Item = u32> + '_ {
    b.chunks(4).map(|c| {
        let mut w = [0u8; 4];
        w[..c.len()].copy_from_slice(c);
        u32::from_le_bytes(w)
    })
}

fn prim(m: Mode) -> u32 {
    match m {
        Mode::Points => PRIM_POINTS,
        Mode::Lines => PRIM_LINES,
        Mode::LineLoop => PRIM_LINE_LOOP,
        Mode::LineStrip => PRIM_LINE_STRIP,
        Mode::Triangles => PRIM_TRIANGLES,
        Mode::TriangleStrip => PRIM_TRIANGLE_STRIP,
        Mode::TriangleFan => PRIM_TRIANGLE_FAN,
    }
}

fn func(f: Func) -> u32 {
    match f {
        Func::Never => 0,
        Func::Less => 1,
        Func::Equal => 2,
        Func::LessEqual => 3,
        Func::Greater => 4,
        Func::NotEqual => 5,
        Func::GreaterEqual => 6,
        Func::Always => 7,
    }
}

fn stencil_op(o: StencilOp) -> u32 {
    match o {
        StencilOp::Keep => 0,
        StencilOp::Zero => 1,
        StencilOp::Replace => 2,
        StencilOp::Incr => 3,
        StencilOp::Decr => 4,
        StencilOp::IncrWrap => 5,
        StencilOp::DecrWrap => 6,
        StencilOp::Invert => 7,
    }
}

fn blend_eq(e: BlendEq) -> u32 {
    match e {
        BlendEq::Add => BLEND_ADD,
        BlendEq::Subtract => BLEND_SUBTRACT,
        BlendEq::ReverseSubtract => BLEND_REVERSE_SUBTRACT,
        BlendEq::Min => BLEND_MIN,
        BlendEq::Max => BLEND_MAX,
    }
}

fn factor(f: BlendFactor) -> u32 {
    use BlendFactor::*;
    match f {
        Zero => FACTOR_ZERO,
        One => FACTOR_ONE,
        SrcColor => FACTOR_SRC_COLOR,
        OneMinusSrcColor => FACTOR_INV_SRC_COLOR,
        DstColor => FACTOR_DST_COLOR,
        OneMinusDstColor => FACTOR_INV_DST_COLOR,
        SrcAlpha => FACTOR_SRC_ALPHA,
        OneMinusSrcAlpha => FACTOR_INV_SRC_ALPHA,
        DstAlpha => FACTOR_DST_ALPHA,
        OneMinusDstAlpha => FACTOR_INV_DST_ALPHA,
        ConstantColor => FACTOR_CONST_COLOR,
        OneMinusConstantColor => FACTOR_INV_CONST_COLOR,
        ConstantAlpha => FACTOR_CONST_ALPHA,
        OneMinusConstantAlpha => FACTOR_INV_CONST_ALPHA,
        SrcAlphaSaturate => FACTOR_SRC_ALPHA_SATURATE,
    }
}

fn wrap(w: Wrap) -> u32 {
    match w {
        Wrap::Repeat => WRAP_REPEAT,
        Wrap::ClampToEdge => WRAP_CLAMP_TO_EDGE,
        Wrap::MirroredRepeat => WRAP_MIRROR_REPEAT,
    }
}

fn filter(f: Filter) -> u32 {
    match f {
        Filter::Nearest => FILTER_NEAREST,
        Filter::Linear => FILTER_LINEAR,
    }
}

/// The words of a blend state object (after its handle).
pub(super) fn blend_words(b: &Blend, alpha_to_coverage: bool) -> [u32; 10] {
    let mask = b.write_mask.iter().enumerate().fold(0, |m, (i, &on)| m | (u32::from(on) << i));
    let rt = if b.enabled {
        1 | (blend_eq(b.eq_rgb) << 1)
            | (factor(b.src_rgb) << 4)
            | (factor(b.dst_rgb) << 9)
            | (blend_eq(b.eq_alpha) << 14)
            | (factor(b.src_alpha) << 17)
            | (factor(b.dst_alpha) << 22)
            | (mask << 27)
    } else {
        // Disabled blending still keeps the factors at ONE/ZERO.
        (FACTOR_ONE << 4) | (FACTOR_ZERO << 9) | (FACTOR_ONE << 17) | (FACTOR_ZERO << 22) | (mask << 27)
    };
    let s0 = (u32::from(b.dither) << 2) | (u32::from(alpha_to_coverage) << 3);
    [s0, 0, rt, rt, rt, rt, rt, rt, rt, rt]
}

/// The words of a depth-stencil-alpha state object.
pub(super) fn dsa_words(d: &DepthStencil) -> [u32; 4] {
    let s0 = if d.depth_test { 1 | (u32::from(d.depth_write) << 1) | (func(d.depth_func) << 2) } else { 0 };
    let face = |s: &Stencil| {
        if !d.stencil_test {
            return 0;
        }
        1 | (func(s.func) << 1)
            | (stencil_op(s.fail) << 4)
            | (stencil_op(s.pass) << 7)
            | (stencil_op(s.depth_fail) << 10)
            | ((s.value_mask & 0xFF) << 13)
            | ((s.write_mask & 0xFF) << 21)
    };
    [s0, face(&d.front), face(&d.back), 0]
}

/// The words of a sampler state object.
fn sampler_words(s: &SamplerState) -> [u32; 8] {
    let mip = match s.mip {
        None => MIPFILTER_NONE,
        Some(Filter::Nearest) => MIPFILTER_NEAREST,
        Some(Filter::Linear) => MIPFILTER_LINEAR,
    };
    let aniso = if s.max_anisotropy > 1.0 { (s.max_anisotropy as u32).min(16) } else { 0 };
    let s0 = wrap(s.wrap[0])
        | (wrap(s.wrap[1]) << 3)
        | (wrap(s.wrap[2]) << 6)
        | (filter(s.min) << 9)
        | (mip << 11)
        | (filter(s.mag) << 13)
        | (u32::from(s.compare.is_some()) << 15)
        | (s.compare.map_or(0, func) << 16)
        | (1 << 19)
        | (aniso << 20);
    [s0, 0, s.min_lod.to_bits(), s.max_lod.to_bits(), 0, 0, 0, 0]
}

impl VirglBackend {
    // ---- Programs -------------------------------------------------------------

    /// Makes a linked program's shaders; or says why the renderer would not
    /// take them. It would only be known as they are drawn with otherwise, and
    /// then ends the whole context.
    pub(super) fn program(&mut self, p: Arc<glsl::program::Program>) -> Result<ProgramId, String> {
        let translate = |stage, what| {
            tgsi::translate(&p, stage, &self.tgsi).map_err(|why| alloc::format!("the {what} shader has {why}"))
        };
        let vs = translate(Stage::Vertex, "vertex")?;
        let fs = translate(Stage::Fragment, "fragment")?;
        // virglrenderer captures several buffers only with
        // `gl_NextBuffer`, which OpenGL ES lacks: there, a separate buffer
        // per varying takes a vertex shader variant (and a pass) each.
        let l = &p.linked;
        let split = l.feedback_separate && l.feedback.len() > 1 && !self.host.has(CAP_TRANSFORM_FEEDBACK3);
        let vh = self.new_handle();
        let mut passes = Vec::new();
        if split {
            self.create_shader(vh, SHADER_VERTEX, &vs, &stream_output(l, &vs, Some(0)));
            for k in 1..l.feedback.len() {
                let h = self.new_handle();
                self.create_shader(h, SHADER_VERTEX, &vs, &stream_output(l, &vs, Some(k)));
                passes.push(h);
            }
        } else {
            self.create_shader(vh, SHADER_VERTEX, &vs, &stream_output(l, &vs, None));
        }
        let fh = self.new_handle();
        self.create_shader(fh, SHADER_FRAGMENT, &fs, &[0]);
        // The locations the vertex shader reads, in its inputs' order, each
        // with its attribute's kind.
        let kind_at = |location: u32| {
            let a = p.linked.attributes.iter().find(|a| {
                let n = match a.ty.as_basic() {
                    Some(Basic::Matrix(c, _)) => u32::from(c),
                    _ => 1,
                };
                (a.location..a.location + n).contains(&location)
            });
            match a.and_then(|a| a.ty.as_basic()) {
                Some(Basic::Matrix(..)) | None => AttribKind::Float,
                Some(b) => match b.scalar() {
                    Some(Scalar::Int) => AttribKind::Int,
                    Some(Scalar::Uint) => AttribKind::Uint,
                    _ => AttribKind::Float,
                },
            }
        };
        let attribs = vs.attributes.iter().map(|&location| (location, kind_at(location))).collect();
        let id = unused_id(&self.programs, &mut self.next_program);
        self.programs.insert(
            id,
            Program {
                vs: vh,
                fs: fh,
                attribs,
                slots: p.linked.slots,
                writes_point_size: p.linked.writes_point_size,
                samplers: [vs.samplers.clone(), fs.samplers.clone()],
                blocks: [vs.blocks.clone(), fs.blocks.clone()],
                sampler_types: p.linked.samplers.iter().map(|s| s.sampler).collect(),
                block_sizes: p.linked.blocks.iter().map(|b| b.size).collect(),
                passes,
                source: p,
            },
        );
        Ok(id)
    }

    /// Creates a shader object, in several commands if its text is longer
    /// than one command holds.
    pub(super) fn create_shader(&mut self, handle: u32, stage: u32, s: &tgsi::Shader, so: &[u32]) {
        let mut bytes = Vec::with_capacity(s.text.len() + 1);
        bytes.extend_from_slice(s.text.as_bytes());
        bytes.push(0);
        let total = bytes.len();
        let mut at = 0;
        while at < total {
            let first = at == 0;
            let header = 4 + if first { so.len() } else { 1 };
            let room = (MAX_COMMAND_WORDS - header) * 4;
            let n = (total - at).min(room);
            let offlen = if first { total as u32 } else { at as u32 | (1 << 31) };
            let mut w = Vec::with_capacity(header + n.div_ceil(4));
            w.extend_from_slice(&[handle, stage, offlen, s.tokens]);
            if first {
                w.extend_from_slice(so);
            } else {
                w.push(0);
            }
            w.extend(text_words(&bytes[at..at + n]));
            self.emit(CMD_CREATE_OBJECT, OBJ_SHADER, &w);
            at += n;
        }
    }

    // ---- State objects --------------------------------------------------------

    /// Makes a state object of kind `kind` from `words`; returns its
    /// handle.
    pub(super) fn create_object(&mut self, kind: u32, words: &[u32]) -> u32 {
        let h = self.new_handle();
        let mut c = Vec::with_capacity(1 + words.len());
        c.push(h);
        c.extend_from_slice(words);
        self.emit(CMD_CREATE_OBJECT, kind, &c);
        h
    }

    /// The state object of kind `kind` with words `key`, from the cache
    /// `cache` selects, made if it is not there (and the object that makes
    /// room for it destroyed).
    fn cached<K: Ord + Clone + AsRef<[u32]>>(
        &mut self,
        cache: fn(&mut States) -> &mut Cache<K>,
        kind: u32,
        key: K,
    ) -> u32 {
        if let Some(h) = cache(&mut self.state).get(&key) {
            return h;
        }
        let h = self.create_object(kind, key.as_ref());
        let States { bound, .. } = &self.state;
        let bound: Vec<u32> = [bound.blend, bound.dsa, bound.rasterizer, bound.elements]
            .into_iter()
            .chain(bound.sampler_states.iter().flat_map(|s| s.iter().skip(2).copied()))
            .collect();
        if let Some(old) = cache(&mut self.state).insert(key, h, |x| bound.contains(&x)) {
            self.destroy_object(old);
        }
        h
    }

    pub(super) fn bind_blend(&mut self, w: [u32; 10]) {
        let h = self.cached(|s| &mut s.blend, OBJ_BLEND, w);
        if self.state.bound.blend != h {
            self.emit(CMD_BIND_OBJECT, OBJ_BLEND, &[h]);
            self.state.bound.blend = h;
        }
    }

    pub(super) fn bind_dsa(&mut self, w: [u32; 4]) {
        let h = self.cached(|s| &mut s.dsa, OBJ_DSA, w);
        if self.state.bound.dsa != h {
            self.emit(CMD_BIND_OBJECT, OBJ_DSA, &[h]);
            self.state.bound.dsa = h;
        }
    }

    pub(super) fn bind_rasterizer(&mut self, w: [u32; 8]) {
        let h = self.cached(|s| &mut s.rasterizer, OBJ_RASTERIZER, w);
        if self.state.bound.rasterizer != h {
            self.emit(CMD_BIND_OBJECT, OBJ_RASTERIZER, &[h]);
            self.state.bound.rasterizer = h;
        }
    }

    /// A sampler state object for a draw's sampler (kept in the cache: a
    /// draw binds what it gets at once).
    pub(super) fn sampler_state(&mut self, s: &SamplerState) -> u32 {
        self.cached(|s| &mut s.samplers, OBJ_SAMPLER_STATE, sampler_words(s))
    }

    /// A sampler state object kept for good (not in the cache).
    pub(super) fn sampler_state_kept(&mut self, s: &SamplerState) -> u32 {
        self.create_object(OBJ_SAMPLER_STATE, &sampler_words(s))
    }

    pub(super) fn bind_elements(&mut self, w: Vec<u32>) {
        let h = self.cached(|s| &mut s.elements, OBJ_VERTEX_ELEMENTS, w);
        if self.state.bound.elements != h {
            self.emit(CMD_BIND_OBJECT, OBJ_VERTEX_ELEMENTS, &[h]);
            self.state.bound.elements = h;
        }
    }

    pub(super) fn bind_shaders(&mut self, vs: u32, fs: u32) {
        if self.state.bound.vs != vs {
            self.emit(CMD_BIND_SHADER, 0, &[vs, SHADER_VERTEX]);
            self.state.bound.vs = vs;
        }
        if self.state.bound.fs != fs {
            self.emit(CMD_BIND_SHADER, 0, &[fs, SHADER_FRAGMENT]);
            self.state.bound.fs = fs;
        }
    }

    // ---- Framebuffer and fixed state ------------------------------------------

    /// Binds color surfaces (by fragment output) and a depth-stencil one.
    pub(super) fn bind_surfaces(&mut self, colors: &[Option<Surface>], zs: Option<Surface>) {
        let mut w = vec![colors.len() as u32, zs.map_or(0, |s| self.surface(s))];
        for c in colors {
            let h = c.map_or(0, |s| self.surface(s));
            w.push(h);
        }
        if self.state.bound.framebuffer != w {
            self.emit(CMD_SET_FRAMEBUFFER_STATE, 0, &w);
            self.state.bound.framebuffer = w;
        }
    }

    /// Binds what a draw writes: whether that includes colors, or `None` if
    /// there is no image to draw into.
    fn bind_framebuffer(&mut self, fb: &Framebuffer) -> Option<bool> {
        let mut colors = fb.draw_buffers.map(|b| b.and_then(|a| fb.colors[a as usize]));
        let zs = fb.depth.or(fb.stencil);
        let writes = colors.iter().any(Option::is_some);
        if !writes && zs.is_none() {
            // The fragments count all the same (occlusion queries), but a
            // host loses the context at a draw into a framebuffer without
            // images: bind one that no output goes to, for the draw to
            // leave alone.
            colors[0] = Some(fb.colors.into_iter().flatten().next()?);
        }
        let n = colors.iter().rposition(Option::is_some).map_or(0, |i| i + 1);
        self.bind_surfaces(&colors[..n], zs);
        Some(writes)
    }

    pub(super) fn set_viewport(&mut self, v: &Viewport) {
        let (n, f) = (v.near.clamp(0.0, 1.0), v.far.clamp(0.0, 1.0));
        let w = [
            0,
            (v.w * 0.5).to_bits(),
            (v.h * 0.5).to_bits(),
            ((f - n) * 0.5).to_bits(),
            (v.x + v.w * 0.5).to_bits(),
            (v.y + v.h * 0.5).to_bits(),
            ((f + n) * 0.5).to_bits(),
        ];
        if self.state.bound.viewport != w {
            self.emit(CMD_SET_VIEWPORT_STATE, 0, &w);
            self.state.bound.viewport = w.to_vec();
        }
    }

    pub(super) fn set_scissor(&mut self, r: Rect) {
        let c = |v: i32| v.clamp(0, 0xFFFF) as u32;
        let w = [0, c(r.x) | (c(r.y) << 16), c(r.x.saturating_add(r.w)) | (c(r.y.saturating_add(r.h)) << 16)];
        if self.state.bound.scissor != w {
            self.emit(CMD_SET_SCISSOR_STATE, 0, &w);
            self.state.bound.scissor = w.to_vec();
        }
    }

    pub(super) fn set_stencil_ref(&mut self, front: i32, back: i32) {
        let v = (front.clamp(0, 255) as u32) | ((back.clamp(0, 255) as u32) << 8);
        if self.state.bound.stencil_ref != Some(v) {
            self.emit(CMD_SET_STENCIL_REF, 0, &[v]);
            self.state.bound.stencil_ref = Some(v);
        }
    }

    pub(super) fn set_blend_color(&mut self, c: [f32; 4]) {
        let w = c.map(f32::to_bits);
        if self.state.bound.blend_color != w {
            self.emit(CMD_SET_BLEND_COLOR, 0, &w);
            self.state.bound.blend_color = w.to_vec();
        }
    }

    pub(super) fn set_sample_mask(&mut self, m: u32) {
        if self.state.bound.sample_mask != Some(m) {
            self.emit(CMD_SET_SAMPLE_MASK, 0, &[m]);
            self.state.bound.sample_mask = Some(m);
        }
    }

    /// Rasterizer words for a draw.
    pub(super) fn rasterizer_words(&self, r: &Raster, scissor: bool, point_size: bool, multisample: bool) -> [u32; 8] {
        let cull = match r.cull {
            None => FACE_NONE,
            Some(Cull::Front) => FACE_FRONT,
            Some(Cull::Back) => FACE_BACK,
            Some(Cull::Both) => FACE_FRONT_AND_BACK,
        };
        // Gallium counts windings, and places point sprite coordinates,
        // with y down (row 0 at the top), the opposite of OpenGL's window
        // coordinates, in which these images are drawn: counter-clockwise is
        // clockwise to it, and OpenGL ES's upper left origin of
        // `gl_PointCoord` is its lower left (which hosts on OpenGL ES ignore,
        // placing the origin themselves).
        let s0 = (1 << 1) // depth clip
            | (u32::from(r.discard) << 3)
            | (1 << 6) // point sprite origin: lower left
            | (1 << 7) // point sprites
            | (cull << 8)
            | (u32::from(scissor) << 14)
            | (u32::from(!r.front_ccw) << 15)
            | (u32::from(r.polygon_offset.is_some()) << 20)
            | (u32::from(point_size) << 24)
            | (u32::from(multisample) << 25)
            | (1 << 29); // pixel centers at half-integers
        let (scale, units) = r.polygon_offset.unwrap_or((0.0, 0.0));
        [s0, 1.0f32.to_bits(), 0, 0, r.line_width.to_bits(), units.to_bits(), scale.to_bits(), 0]
    }

    // ---- Draws ----------------------------------------------------------------

    pub(super) fn draw_call(&mut self, s: &DrawState<'_>, info: &DrawInfo) {
        if info.count == 0 || info.instances == 0 || !self.programs.contains_key(&s.program) {
            return;
        }
        // Whether the host records transform feedback, found out before
        // this draw's state is bound (finding out draws too).
        let captures_here = s.feedback.is_some() && !self.feedback_works();
        // Into 2D copies of the 3D slices the host cannot bind, if any. (Only
        // then does the application's query stop: it is one of the host's
        // for all the draws it counts, and there are only so many.)
        let flat = if self.has_flat_3d(s.framebuffer) { self.unqueried(|b| b.flatten(s.framebuffer)) } else { None };
        let state = match &flat {
            Some((fb, _)) => DrawState { framebuffer: fb, ..*s },
            None => *s,
        };
        self.run_query();
        // The program, out of the table while the draw uses it.
        if let Some(p) = self.programs.remove(&s.program) {
            self.draw_with(&p, &state, info, captures_here);
            self.programs.insert(s.program, p);
        }
        if let Some((_, proxies)) = flat {
            self.unqueried(|b| b.unflatten(proxies));
        }
    }

    /// Draws with program `p`; what it captures is shaded in guest memory
    /// if `captures_here`.
    fn draw_with(&mut self, p: &Program, s: &DrawState<'_>, info: &DrawInfo, captures_here: bool) {
        let (vs, fs, slots, point_size) = (p.vs, p.fs, p.slots, p.writes_point_size);
        let (attribs, stage_samplers, stage_blocks) = (&p.attribs, &p.samplers, &p.blocks);
        let (sampler_types, passes) = (&p.sampler_types, &p.passes);
        // What reading past a buffer draws is undefined; the host would
        // refuse it and lose the context, so draw nothing.
        let Some(reads) = self.in_bounds(s, info, attribs, stage_blocks, &p.block_sizes) else { return };
        let Some(arrays) = self.fetchable(attribs, s.attribs, reads) else { return };
        let fb = s.framebuffer;
        let multisample = fb.samples > 0;

        let Some(colors) = self.bind_framebuffer(fb) else { return };
        self.set_viewport(&s.viewport);
        if let Some(r) = s.scissor {
            self.set_scissor(r);
        }
        let rs = self.rasterizer_words(&s.raster, s.scissor.is_some(), point_size, multisample);
        self.bind_rasterizer(rs);
        // A test without its buffer passes, and writes nothing (OpenGL ES
        // 3.0 sections 4.1.4 and 4.1.5); the host may still have that
        // buffer, part of a depth-stencil image bound for the other test.
        let mut ds = s.depth_stencil;
        ds.depth_test &= fb.depth.is_some();
        ds.stencil_test &= fb.stencil.is_some();
        self.bind_dsa(dsa_words(&ds));
        let blend = Blend { write_mask: if colors { s.blend.write_mask } else { [false; 4] }, ..s.blend };
        self.bind_blend(blend_words(&blend, s.raster.alpha_to_coverage && multisample));
        if ds.stencil_test {
            self.set_stencil_ref(ds.front.reference, ds.back.reference);
        }
        if s.blend.enabled {
            self.set_blend_color(s.blend.color);
        }
        let mask = match s.raster.sample_coverage {
            Some((value, invert)) if multisample => {
                let bits = (value.clamp(0.0, 1.0) * fb.samples as f32 + 0.5) as u32;
                let m = if bits >= 32 { !0 } else { (1u32 << bits) - 1 };
                if invert { !m } else { m }
            }
            _ => !0,
        };
        self.set_sample_mask(mask);
        self.bind_shaders(vs, fs);

        // Uniforms, blocks and textures, per stage.
        for (stage, shader) in [(0usize, SHADER_VERTEX), (1, SHADER_FRAGMENT)] {
            {
                // The program's uniforms, then the always-zero slot the
                // shaders build constants from (see `glsl::tgsi`).
                let n = slots as usize;
                let bound = &self.state.bound.constants[stage];
                let unchanged = bound.len() == 6 + n * 4
                    && bound[0] == shader
                    && bound[2..2 + n * 4].as_chunks::<4>().0.iter().zip(s.uniforms).all(|(a, b)| a == b)
                    && s.uniforms.len() >= n;
                if !unchanged {
                    let mut w = Vec::with_capacity(6 + n * 4);
                    w.extend_from_slice(&[shader, 0]);
                    for v in s.uniforms.iter().take(n) {
                        w.extend_from_slice(v);
                    }
                    w.resize(2 + n * 4, 0);
                    w.extend_from_slice(&[0; 4]);
                    self.emit(CMD_SET_CONSTANT_BUFFER, 0, &w);
                    self.state.bound.constants[stage] = w;
                }
            }
            let mut ubos = Vec::new();
            for (buffer, &b) in (1..).zip(&stage_blocks[stage]) {
                let r = s.blocks.get(b as usize).copied().flatten();
                let w = match r {
                    Some(r) => [shader, buffer, r.offset as u32, r.size as u32, r.buffer],
                    None => [shader, buffer, 0, 0, 0],
                };
                ubos.extend_from_slice(&w);
            }
            if !ubos.is_empty() && self.state.bound.ubos[stage] != ubos {
                for w in ubos.as_chunks::<5>().0 {
                    self.emit(CMD_SET_UNIFORM_BUFFER, 0, w);
                }
                self.state.bound.ubos[stage] = ubos;
            }
            if let Some(&last) = stage_samplers[stage].last() {
                let n = last as usize + 1;
                let mut views = vec![shader, 0];
                let mut states = vec![shader, 0];
                for i in 0..n as u32 {
                    if !stage_samplers[stage].contains(&i) {
                        views.push(0);
                        states.push(0);
                        continue;
                    }
                    let binding = s.textures.get(i as usize);
                    let ty = sampler_types.get(i as usize).copied();
                    let (v, st) = match (binding, ty) {
                        (Some(TextureBinding { view: Some(view), sampler }), _) => {
                            (self.view(view), self.sampler_state(sampler))
                        }
                        (_, Some(ty)) => self.missing_texture(ty),
                        _ => (0, 0),
                    };
                    views.push(v);
                    states.push(st);
                }
                if self.state.bound.views[stage] != views {
                    self.emit(CMD_SET_SAMPLER_VIEWS, 0, &views);
                    self.state.bound.views[stage] = views;
                }
                if self.state.bound.sampler_states[stage] != states {
                    self.emit(CMD_BIND_SAMPLER_STATES, 0, &states);
                    self.state.bound.sampler_states[stage] = states;
                }
            }
        }

        // Vertex inputs: one element and buffer per attribute location.
        self.vertex_inputs(attribs, &arrays);
        let mut first = info.first;
        if let Some((buffer, ty)) = s.index {
            // The indices' offset goes with the buffer; virglrenderer's
            // draws take a start index only for arrays.
            let w = vec![buffer, ty.bytes() as u32, first as u32];
            first = 0;
            if self.state.bound.index_buffer != w {
                self.emit(CMD_SET_INDEX_BUFFER, 0, &w);
                self.state.bound.index_buffer = w;
            }
        }

        let (start, restart) = match s.index {
            Some((_, ty)) => ((first / ty.bytes()) as u32, ty.restart()),
            None => (first as u32, 0),
        };
        let w = [
            start,
            info.count,
            prim(info.mode),
            u32::from(info.indexed),
            info.instances,
            0,
            0,
            u32::from(info.indexed && s.primitive_restart),
            restart,
            0,
            !0,
            0,
        ];
        let Some(ranges) = s.feedback else {
            self.emit(CMD_DRAW_VBO, 0, &w);
            return;
        };
        if captures_here {
            // The host draws what is seen; the captured vertices are
            // shaded in guest memory.
            if !s.raster.discard {
                self.emit(CMD_DRAW_VBO, 0, &w);
            }
            return self.feedback_in_guest(&p.source, &stage_samplers[0], s, info, ranges);
        }
        for r in ranges {
            if let Some(sh) = self.resources.get_mut(&r.buffer).and_then(|b| b.shadow.as_mut()) {
                sh.valid = false;
                sh.ranges.clear();
            }
        }
        if passes.is_empty() {
            self.capture(ranges, &w);
            return;
        }
        // A buffer per varying, on a host that captures into one buffer at
        // a time: a pass per buffer, the later ones not rasterized.
        self.capture(&ranges[..1], &w);
        let quiet = Raster { discard: true, ..s.raster };
        let rs = self.rasterizer_words(&quiet, s.scissor.is_some(), point_size, multisample);
        for (k, &variant) in passes.iter().enumerate() {
            let Some(r) = ranges.get(k + 1) else { break };
            self.bind_shaders(variant, fs);
            self.bind_rasterizer(rs);
            self.capture(core::slice::from_ref(r), &w);
        }
    }

    /// Draws (`DRAW_VBO` words `w`) capturing into buffer ranges.
    fn capture(&mut self, ranges: &[BufferRange], w: &[u32]) {
        let mut targets = vec![0];
        for r in ranges {
            let h = self.new_handle();
            self.emit(CMD_CREATE_OBJECT, OBJ_STREAMOUT_TARGET, &[h, r.buffer, r.offset as u32, r.size as u32]);
            targets.push(h);
        }
        self.emit(CMD_SET_STREAMOUT_TARGETS, 0, &targets);
        self.emit(CMD_DRAW_VBO, 0, w);
        self.emit(CMD_SET_STREAMOUT_TARGETS, 0, &[0]);
        for &h in &targets[1..] {
            self.destroy_object(h);
        }
    }

    /// `attribs`, with those a program reads (`used`) as the host fetches
    /// them. What it does not is read from a buffer of this renderer's:
    /// arrays of fixed-point numbers (`GL_FIXED`) as floats, unless the host
    /// takes them as they are (virglrenderer refuses them), and arrays whose
    /// elements are further apart than GPUs reach ([`MAX_STRIDE`]), one
    /// after the other. `None` if there is no memory for that.
    fn fetchable<'a>(
        &mut self,
        used: &[(u32, AttribKind)],
        attribs: &'a [Attrib],
        reads: Reads,
    ) -> Option<Cow<'a, [Attrib]>> {
        let host = &self.host;
        // Their locations, and whether they become floats.
        let others: Vec<(usize, bool)> = used
            .iter()
            .filter_map(|&(loc, _)| {
                let a = attribs.get(loc as usize).filter(|a| a.buffer.is_some())?;
                let floats = a.ty == AttribType::Fixed && !host.can_fetch_fixed(formats::vertex_format(a));
                (floats || a.stride > MAX_STRIDE).then_some((loc as usize, floats))
            })
            .collect();
        if others.is_empty() {
            return Some(Cow::Borrowed(attribs));
        }
        let mut attribs = attribs.to_vec();
        // Each array whole, up to the last element the draw reads, as a
        // vertex is read by its number; but written only from the first on.
        let mut size = 0usize;
        let mut written = Vec::new();
        for &(loc, floats) in &others {
            let a = &mut attribs[loc];
            let buffer = a.buffer?;
            self.current_shadow(buffer);
            let shadow = self.resources.get(&buffer)?.shadow.as_ref().filter(|s| s.valid)?;
            let (first, last) = reads.elements(a);
            let (first, last) = (usize::try_from(first).ok()?, usize::try_from(last).ok()?);
            let stride = a.bytes().next_multiple_of(4);
            let end = last.checked_add(1)?.checked_mul(stride)?;
            let mut data = Vec::new();
            data.try_reserve_exact(end - first * stride).ok()?;
            for i in first..=last {
                let element = shadow.data.get(a.offset + i * a.stride as usize..)?.get(..a.bytes())?;
                if floats {
                    for x in element.as_chunks::<4>().0 {
                        let x = i32::from_le_bytes(*x) as f32 / 65536.0;
                        data.extend_from_slice(&x.to_le_bytes());
                    }
                } else {
                    data.extend_from_slice(element);
                    data.resize(data.len().next_multiple_of(4), 0);
                }
            }
            written.push((size + first * stride, data));
            let ty = if floats { AttribType::Float } else { a.ty };
            *a = Attrib { ty, offset: size, stride: stride as u32, ..*a };
            size = size.checked_add(end)?;
        }
        let buffer = self.own_vertices(size).ok()?;
        for (at, data) in written {
            self.write_buffer(buffer, at, &data);
        }
        for (loc, _) in others {
            attribs[loc].buffer = Some(buffer);
        }
        Some(Cow::Owned(attribs))
    }

    /// Vertex elements and buffers for the attribute locations a program
    /// reads (`used`, in the order of its vertex shader's inputs): an
    /// element for each, in that order, and its buffer. Attributes without
    /// an array read their current value from a small buffer (at their
    /// location's place in it), as an instanced attribute that never
    /// advances.
    fn vertex_inputs(&mut self, used: &[(u32, AttribKind)], attribs: &[Attrib]) {
        let Some(n) = used.iter().map(|&(loc, _)| loc as usize + 1).max() else {
            self.bind_elements(Vec::new());
            return;
        };
        let current = self.internal.current;
        // Upload changed current values.
        let mut values = vec![[0u32; 4]; n];
        for &(loc, _) in used {
            if let Some(a) = attribs.get(loc as usize)
                && a.buffer.is_none()
            {
                values[loc as usize] = a.current;
            }
        }
        if self.state.current.len() < n || self.state.current[..n] != values[..] {
            let bytes: Vec<u8> = values.iter().flat_map(|v| v.iter().flat_map(|w| w.to_le_bytes())).collect();
            self.write_buffer(current, 0, &bytes);
            self.state.current = values;
        }
        let mut elements = Vec::with_capacity(used.len() * 4);
        let mut buffers = Vec::with_capacity(used.len() * 3);
        for (i, &(loc, kind)) in used.iter().enumerate() {
            match attribs.get(loc as usize) {
                Some(a) if a.buffer.is_some() => {
                    let fmt = formats::vertex_format(a);
                    elements.extend_from_slice(&[0, a.divisor, i as u32, fmt]);
                    buffers.extend_from_slice(&[a.stride, a.offset as u32, a.buffer.unwrap_or(0)]);
                }
                _ => {
                    let fmt = match kind {
                        AttribKind::Int => format::R32G32B32A32_SINT,
                        AttribKind::Uint => format::R32G32B32A32_UINT,
                        AttribKind::Float => format::R32G32B32A32_FLOAT,
                    };
                    elements.extend_from_slice(&[0, !0, i as u32, fmt]);
                    buffers.extend_from_slice(&[16, loc * 16, current]);
                }
            }
        }
        self.bind_elements(elements);
        if self.state.bound.vertex_buffers != buffers {
            self.emit(CMD_SET_VERTEX_BUFFERS, 0, &buffers);
            self.state.bound.vertex_buffers = buffers;
        }
    }
}

/// How many ranges of an index buffer are remembered as looked at: more than
/// the meshes drawn from one buffer, while draws of every length (a particle
/// system's) would otherwise keep one each.
const RANGES_KEPT: usize = 256;

/// The furthest apart that every GPU reads vertices: the least that OpenGL
/// ES 3.1 allows `GL_MAX_VERTEX_ATTRIB_STRIDE` to be (3.0 has no limit).
const MAX_STRIDE: u32 = 2048;

/// The indices of a draw, as far as it goes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Indices {
    /// The lowest and the highest.
    Between(u32, u32),
    /// Every one is the restart index: the draw reads no vertex.
    AllRestart,
}

/// What a draw reads attributes of: the vertices from the first to the last,
/// and the instances up to the last.
#[derive(Clone, Copy)]
struct Reads {
    first: u64,
    last: u64,
    instance: u64,
}

impl Reads {
    /// The first and the last element it reads of an attribute's array.
    fn elements(self, a: &Attrib) -> (u64, u64) {
        if a.divisor == 0 { (self.first, self.last) } else { (0, self.instance / u64::from(a.divisor)) }
    }
}

impl VirglBackend {
    /// How far a draw reads, if only inside its buffers: every vertex and
    /// instance it fetches, its indices, its uniform blocks and the ranges
    /// it captures into; and if every offset it sends the host fits the
    /// host's 32 bits. `None` otherwise, or if it cannot tell, or the draw
    /// has no vertex: there is nothing to draw.
    fn in_bounds(
        &mut self,
        s: &DrawState<'_>,
        info: &DrawInfo,
        used: &[(u32, AttribKind)],
        blocks: &[Vec<u32>; 2],
        block_sizes: &[u32],
    ) -> Option<Reads> {
        let size = |b: &Self, id: u32| b.resources.get(&id).map_or(0, |r| u64::from(r.desc.width));
        // Whether `bytes` from `offset` (sent to the host) lie in buffer `id`.
        let inside = |b: &Self, id: u32, offset: usize, bytes: u64| {
            u32::try_from(offset).is_ok() && bytes.checked_add(offset as u64).is_some_and(|end| end <= size(b, id))
        };
        let (first, last) = match s.index {
            Some((ib, ty)) => {
                // GPUs read indices only at multiples of their size (as
                // OpenGL ES asks of what a buffer holds).
                let bytes = u64::from(info.count) * ty.bytes() as u64;
                if !info.first.is_multiple_of(ty.bytes()) || !inside(self, ib, info.first, bytes) {
                    return None;
                }
                match self.indices(ib, info.first, info.count, ty, s.primitive_restart)? {
                    Indices::Between(lowest, highest) => (u64::from(lowest), u64::from(highest)),
                    Indices::AllRestart => return None,
                }
            }
            None => {
                let first = u64::from(u32::try_from(info.first).ok()?);
                (first, first + u64::from(info.count.max(1)) - 1)
            }
        };
        let reads = Reads { first, last, instance: u64::from(info.instances.max(1) - 1) };
        for &(loc, _) in used {
            let Some(a) = s.attribs.get(loc as usize) else { continue };
            let Some(b) = a.buffer else { continue };
            let (_, last) = reads.elements(a);
            let bytes = last.checked_mul(u64::from(a.stride)).and_then(|n| n.checked_add(a.bytes() as u64));
            if !bytes.is_some_and(|bytes| inside(self, b, a.offset, bytes)) {
                return None;
            }
        }
        for stage in blocks {
            for &b in stage {
                let need = block_sizes.get(b as usize).copied().unwrap_or(0) as usize;
                match s.blocks.get(b as usize).copied().flatten() {
                    Some(r)
                        if r.size >= need
                            && u32::try_from(r.size).is_ok()
                            && inside(self, r.buffer, r.offset, r.size as u64) => {}
                    _ => return None,
                }
            }
        }
        let captures = s.feedback.unwrap_or(&[]);
        let captured =
            |r: &BufferRange| u32::try_from(r.size).is_ok() && inside(self, r.buffer, r.offset, r.size as u64);
        captures.iter().all(captured).then_some(reads)
    }

    /// The lowest and the highest index a draw reads, from the buffer's
    /// contents (read back if the GPU wrote them); `None` if they cannot be
    /// told (the range is outside the buffer, or there is no memory to
    /// look).
    fn indices(&mut self, ib: u32, offset: usize, count: u32, ty: IndexType, restart: bool) -> Option<Indices> {
        let bytes = ty.bytes();
        let key = (offset, count, bytes as u8, restart);
        let valid = self.resources.get(&ib).and_then(|r| r.shadow.as_ref()).map(|s| s.valid)?;
        if !valid {
            let n = self.resources.get(&ib).map_or(0, |r| r.desc.width as usize);
            let mut data = crate::pixels::try_zeroed(n)?;
            self.read_buffer(ib, 0, &mut data);
            let s = self.resources.get_mut(&ib)?.shadow.as_mut()?;
            s.data = data;
            s.valid = true;
            s.ranges.clear();
        }
        let s = self.resources.get_mut(&ib)?.shadow.as_mut()?;
        if let Some(&m) = s.ranges.get(&key) {
            return Some(m);
        }
        let r = ty.restart();
        let data = s.data.get(offset..)?.get(..count as usize * bytes)?;
        let (lowest, highest) = data
            .chunks_exact(bytes)
            .map(|c| match bytes {
                1 => u32::from(c[0]),
                2 => u32::from(u16::from_le_bytes([c[0], c[1]])),
                _ => u32::from_le_bytes([c[0], c[1], c[2], c[3]]),
            })
            .filter(|&i| !(restart && i == r))
            .fold((u32::MAX, 0), |(lowest, highest), i| (lowest.min(i), highest.max(i)));
        let indices = if lowest <= highest { Indices::Between(lowest, highest) } else { Indices::AllRestart };
        if s.ranges.len() >= RANGES_KEPT {
            s.ranges.pop_first();
        }
        s.ranges.insert(key, indices);
        Some(indices)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::Format;
    use crate::virgl::fake::{Fake, STALE};

    /// A buffer of `bytes`.
    fn buffer(b: &mut VirglBackend, bytes: &[u8]) -> u32 {
        let desc = ResourceDesc {
            target: Target::Buffer,
            format: Format::R8Uint,
            width: bytes.len() as u32,
            height: 1,
            depth: 1,
            levels: 1,
            samples: 0,
        };
        let id = b.create_resource(&desc).unwrap();
        b.write(id, 0, Region::bytes(0, bytes.len()), bytes, bytes.len(), bytes.len());
        id
    }

    /// The bytes of the first `elements` of an array.
    fn array(b: &mut VirglBackend, a: &Attrib, elements: usize) -> Vec<u8> {
        let mut bytes = vec![0; elements * a.stride as usize];
        b.read_buffer(a.buffer.unwrap(), a.offset, &mut bytes);
        bytes
    }

    const FLOAT: AttribKind = AttribKind::Float;

    #[test]
    fn fixed_point_arrays_become_floats_where_the_host_fetches_none() {
        let (t, _host) = Fake::new();
        let mut b = VirglBackend::new(alloc::boxed::Box::new(t)).unwrap();
        // The numbers 0 to 9, halved.
        let numbers: Vec<u8> = (0..10i32).flat_map(|n| (n << 15).to_le_bytes()).collect();
        // Pairs of them, from every third on after the first.
        let pairs = Attrib {
            buffer: Some(buffer(&mut b, &numbers)),
            offset: 4,
            stride: 12,
            size: 2,
            ty: AttribType::Fixed,
            normalized: false,
            integer: false,
            divisor: 0,
            current: [0; 4],
        };
        let others = Attrib { ty: AttribType::Int, ..pairs };
        // One for two instances; the last of them there is.
        let slow = Attrib { offset: 32, stride: 4, size: 1, divisor: 2, ..pairs };
        let attribs = [pairs, others, slow];
        let used = [(0, FLOAT), (1, FLOAT), (2, FLOAT)];
        let mut check = |first: u64, want: [&[f32]; 2]| {
            let got = b.fetchable(&used, &attribs, Reads { first, last: 2, instance: 3 }).unwrap().into_owned();
            assert_eq!(got[1], others);
            for (a, want) in [&got[0], &got[2]].into_iter().zip(want) {
                assert_eq!((a.ty, a.stride), (AttribType::Float, 4 * u32::from(a.size)));
                let bytes = array(&mut b, a, want.len() / usize::from(a.size));
                let floats: Vec<f32> = bytes.as_chunks::<4>().0.iter().map(|x| f32::from_le_bytes(*x)).collect();
                assert_eq!(floats, want);
            }
        };
        // For a draw from the third on, nothing is written to the places of
        // those before.
        let stale = f32::from_le_bytes([STALE; 4]);
        check(2, [&[stale, stale, stale, stale, 3.5, 4.0], &[4.0, 4.5]]);
        check(0, [&[0.5, 1.0, 2.0, 2.5, 3.5, 4.0], &[4.0, 4.5]]);
        // Those of a draw that has none are left as they are.
        let reads = Reads { first: 0, last: 2, instance: 3 };
        assert!(matches!(b.fetchable(&used[1..2], &attribs, reads), Some(Cow::Borrowed(_))));
    }

    #[test]
    fn arrays_follow_one_another_where_no_gpu_reaches_from_one_element_to_the_next() {
        let (t, _host) = Fake::new();
        let mut b = VirglBackend::new(alloc::boxed::Box::new(t)).unwrap();
        // Three elements of three bytes, as far apart as given.
        let mut of = |stride: u32| {
            let mut bytes = vec![0xEE; 2 * stride as usize + 5];
            for i in 0..3 {
                bytes[2 + i * stride as usize..][..3].fill(i as u8 + 1);
            }
            Attrib {
                buffer: Some(buffer(&mut b, &bytes)),
                offset: 2,
                stride,
                size: 3,
                ty: AttribType::UnsignedByte,
                normalized: true,
                integer: false,
                divisor: 0,
                current: [0; 4],
            }
        };
        let (far, near) = (of(MAX_STRIDE + 1), of(MAX_STRIDE));
        let reads = Reads { first: 0, last: 2, instance: 0 };
        let got = b.fetchable(&[(0, FLOAT), (1, FLOAT)], &[far, near], reads).unwrap().into_owned();
        assert_eq!(got[1], near);
        assert_eq!(got[0], Attrib { buffer: got[0].buffer, offset: 0, stride: 4, ..far });
        assert_eq!(array(&mut b, &got[0], 3), [1, 1, 1, 0, 2, 2, 2, 0, 3, 3, 3, 0]);
    }

    #[test]
    fn index_ranges_looked_at_are_kept_to_a_bounded_number() {
        let (t, _host) = Fake::new();
        let mut b = VirglBackend::new(alloc::boxed::Box::new(t)).unwrap();
        let indices: Vec<u8> = (0..2048u16).flat_map(u16::to_le_bytes).collect();
        let ib = buffer(&mut b, &indices);
        // Draws of every length, as a particle system's are.
        for count in 1..=2048 {
            assert_eq!(b.indices(ib, 0, count, IndexType::U16, false), Some(Indices::Between(0, count - 1)));
        }
        let kept = b.resources[&ib].shadow.as_ref().unwrap().ranges.len();
        assert!(kept <= RANGES_KEPT, "{kept} ranges kept");
        assert_eq!(b.indices(ib, 20, 5, IndexType::U16, false), Some(Indices::Between(10, 14)));
        assert_eq!(b.indices(ib, 20, 5, IndexType::U16, true), Some(Indices::Between(10, 14)));
    }
}
