// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `proto::audio`.

use super::*;
use alloc::vec;
use alloc::vec::Vec;

struct Mem(Vec<u64>);

fn pair(capacity: u32, channels: u32) -> (Mem, Ring, Ring) {
    let len = ring_bytes(capacity, channels);
    let mut mem = Mem(vec![0u64; len / 8]);
    let base = mem.0.as_mut_ptr() as *mut u8;
    // SAFETY: `mem` outlives both rings in each test.
    let producer = unsafe { Ring::init_raw(base, len, capacity, channels, 48_000, Role::Producer) };
    let consumer = unsafe { Ring::attach_raw(base, len, Role::Consumer) }.unwrap();
    (mem, producer, consumer)
}

#[test]
fn spsc_wraps_and_preserves_order() {
    let (_mem, p, c) = pair(256, 2);
    assert_eq!(p.free(), 256);
    let mut next = 0i16;
    let mut expect = 0i16;
    for round in 0..50usize {
        let n = 37 + round * 3;
        let data: Vec<i16> = (1..=(n * 2) as i16).map(|k| next.wrapping_add(k)).collect();
        let written = p.write(&data);
        assert!(written <= n);
        next = next.wrapping_add((written * 2) as i16);
        let mut out = vec![0i16; 300 * 2];
        let got = c.read(&mut out[..(round % 7 + 1) * 64]);
        for s in &out[..got * 2] {
            expect = expect.wrapping_add(1);
            assert_eq!(*s, expect);
        }
        assert_eq!(p.filled(), c.filled());
    }
}

#[test]
fn consumer_never_trusts_the_producer() {
    let (_mem, p, c) = pair(256, 1);
    p.write(&[1; 100]);
    // A hostile producer publishes a write position far ahead.
    p.u64_at(ring::OFF_WRITE_POS).store(1 << 40, Ordering::Release);
    assert_eq!(c.filled(), 256);
    let mut out = vec![0i16; 1000];
    assert_eq!(c.read(&mut out), 256);
    // Read position stays consistent with what was consumed.
    assert_eq!(c.read_pos(), 256);
    // And a hostile consumer cannot make the producer overwrite unread data.
    let (_mem2, p2, c2) = pair(256, 1);
    p2.write(&[5; 200]);
    c2.u64_at(ring::OFF_READ_POS).store(u64::MAX / 2, Ordering::Release);
    assert!(p2.free() <= 256);
    assert_eq!(p2.filled() + p2.free(), 256);
}

#[test]
fn discard_and_positions() {
    let (_mem, p, c) = pair(1024, 2);
    p.write(&[3; 600]);
    assert_eq!(c.filled(), 300);
    assert_eq!(c.discard_all(), 300);
    assert_eq!(p.free(), 1024);
    c.set_played(250, 77);
    assert_eq!(p.played(), (250, 77));
    assert!(unsafe { Ring::attach_raw(_mem.0.as_ptr() as *mut u8, 10, Role::Consumer) }.is_err());
}

#[test]
fn pairs_are_read_whole() {
    let (_mem, p, c) = pair(1024, 1);
    c.set_played(100, 1_000);
    p.set_capture_clock(7, 2_000);
    assert_eq!((p.played(), c.capture_clock()), ((100, 1_000), (7, 2_000)));
    // A writer interrupted half way (the count odd, one value new):
    // the reader keeps the last pair it read whole, never the torn one.
    c.u32_at(ring::OFF_PLAYED_SEQ).fetch_add(1, Ordering::Relaxed);
    c.u64_at(ring::OFF_PLAYED_POS).store(200, Ordering::Relaxed);
    assert_eq!(p.played(), (100, 1_000));
    // A writer that finished in the meantime is read whole.
    c.u64_at(ring::OFF_PLAYED_NS).store(2_000, Ordering::Relaxed);
    c.u32_at(ring::OFF_PLAYED_SEQ).fetch_add(1, Ordering::Release);
    assert_eq!(p.played(), (200, 2_000));
    // The writer's own count is not the peer's to set: one that the peer
    // left odd does not make the writer publish odd.
    p.u32_at(ring::OFF_CAPTURE_SEQ).store(5, Ordering::Relaxed);
    p.set_capture_clock(8, 3_000);
    assert_eq!(c.capture_clock(), (8, 3_000));
    // Another side attaching later resumes the counts even.
    // SAFETY: `_mem` (the ring's memory) outlives `again`.
    let again = unsafe { Ring::attach_raw(_mem.0.as_ptr() as *mut u8, ring_bytes(1024, 1), Role::Consumer) }.unwrap();
    again.set_played(300, 4_000);
    assert_eq!(p.played(), (300, 4_000));
}

#[test]
fn a_reader_never_sees_a_torn_pair() {
    // A writer thread publishes pairs (n, 2n) as fast as it can while
    // this one reads them.
    let (mem, p, c) = pair(1024, 1);
    let base = mem.0.as_ptr() as usize;
    let len = ring_bytes(1024, 1);
    std::thread::scope(|scope| {
        scope.spawn(move || {
            // SAFETY: `mem` outlives the scope; this thread is the only
            // writer of the consumer's fields.
            let w = unsafe { Ring::attach_raw(base as *mut u8, len, Role::Consumer) }.unwrap();
            for n in 1..200_000u64 {
                w.set_played(n, 2 * n);
            }
        });
        for _ in 0..200_000 {
            let (pos, ns) = p.played();
            assert_eq!(ns, 2 * pos, "a torn pair");
        }
    });
    let _ = c;
}
