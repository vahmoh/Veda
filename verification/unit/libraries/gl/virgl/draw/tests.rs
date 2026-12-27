// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `gl::virgl::draw`.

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
