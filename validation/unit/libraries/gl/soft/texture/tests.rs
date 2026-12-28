// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `gl::soft::texture`.

use super::*;
use glsl::types::{Sampler, Scalar};

fn rgba8(w: u32, h: u32, levels: u32) -> (Vec<u8>, Vec<TexLevel>) {
    let mut data = Vec::new();
    let mut offsets = Vec::new();
    for l in 0..levels {
        let (lw, lh) = ((w >> l).max(1), (h >> l).max(1));
        offsets.push((data.len(), lw, lh));
        data.extend((0..lw * lh * 4).map(|i| (i * 7 % 251) as u8));
    }
    let levels = offsets
        .iter()
        .map(|&(o, lw, lh)| TexLevel {
            ptr: data.as_ptr().wrapping_add(o),
            width: lw,
            height: lh,
            depth: 1,
            row: lw as usize * 4,
            image: (lw * lh * 4) as usize,
        })
        .collect();
    (data, levels)
}

#[test]
#[ignore]
fn bench_sampling() {
    let (data, levels) = rgba8(256, 256, 9);
    let st = SamplerState {
        min: Filter::Linear,
        mag: Filter::Linear,
        mip: Some(Filter::Linear),
        wrap: [Wrap::Repeat; 3],
        min_lod: -1000.0,
        max_lod: 1000.0,
        compare: None,
        max_anisotropy: 1.0,
    };
    let s = Sampled {
        levels,
        dim: Dim::D2,
        format: Format::Rgba8Unorm,
        texel: 4,
        kind: Kind::Float,
        swizzle: [0, 1, 2, 3],
        state: st,
    };
    let bound = [Some(s)];
    let tex = DrawTextures { bound: &bound };
    let op = TexOp {
        sampler: Sampler::new(Dim::D2, false, Scalar::Float),
        index: 0,
        dynamic: false,
        count: 1,
        lod: TexLod::Implicit,
        bias: false,
        offset: [0; 3],
        coords: 2,
    };
    let mut out = [Lanes::ZERO; 4];
    let mut best = f64::MAX;
    for _ in 0..5 {
        let t0 = std::time::Instant::now();
        for k in 0..20_000u32 {
            // Quads 0.3 texels apart: level of detail about 0.6.
            let base = (k % 977) as f32 / 977.0;
            let mut u = [0.0f32; LANES];
            let mut v = [0.0f32; LANES];
            for lane in 0..LANES {
                let (x, y) = ((lane & 1) + 2 * ((lane >> 2) & 1), ((lane >> 1) & 1) + 2 * (lane >> 3));
                u[lane] = base + x as f32 * 0.3 / 256.0;
                v[lane] = base * 0.5 + y as f32 * 0.3 / 256.0;
            }
            let args = [Lanes::from_f32(u), Lanes::from_f32(v)];
            tex.sample(&op, &[0; LANES], &args, glsl::interp::ALL, &mut out);
        }
        best = best.min(t0.elapsed().as_secs_f64());
    }
    std::println!("trilinear RGBA8: {:.1} ns per lookup", best * 1e9 / (20_000.0 * LANES as f64));
    drop(data);
}
