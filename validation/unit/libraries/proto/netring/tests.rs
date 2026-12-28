// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `proto::netring`.

use super::*;
extern crate std;
use std::vec;
use std::vec::Vec;

/// A ring pair over plain host memory: (producer, consumer).
fn host_ring(slots: u32, slot_size: u32) -> (Vec<u64>, Ring, Ring) {
    let len = ring_bytes(slots, slot_size);
    let mut mem = vec![0u64; len / 8];
    let base = mem.as_mut_ptr() as *mut u8;
    // SAFETY: `mem` outlives both rings within each test.
    let p = unsafe { Ring::init_raw(base, len, slots, slot_size, Role::Producer) };
    let c = unsafe { Ring::attach_raw(base, len, Role::Consumer).unwrap() };
    (mem, p, c)
}

#[test]
fn frames_round_trip_in_order() {
    let (_mem, p, c) = host_ring(8, 256);
    let mut buf = [0u8; 2048];
    for i in 0..20u8 {
        let frame = vec![i; 10 + i as usize];
        assert!(p.push(SlotMeta { kind: kind::ETHERNET, flags: i as u16, meta: i as u64 * 3 }, &frame));
        let (meta, len) = c.pop(&mut buf).unwrap();
        assert_eq!(len, frame.len());
        assert_eq!(&buf[..len], &frame[..]);
        assert_eq!(meta, SlotMeta { kind: kind::ETHERNET, flags: i as u16, meta: i as u64 * 3 });
    }
    assert!(c.pop(&mut buf).is_none());
}

#[test]
fn full_ring_drops_and_counts() {
    let (_mem, p, c) = host_ring(8, 256);
    for _ in 0..8 {
        assert!(p.push(SlotMeta::ethernet(), &[1, 2, 3]));
    }
    assert_eq!(p.free(), 0);
    assert!(!p.push(SlotMeta::ethernet(), &[4]));
    assert_eq!(p.dropped(), 1);
    let mut buf = [0u8; 64];
    assert!(c.pop(&mut buf).is_some());
    assert!(p.push(SlotMeta::ethernet(), &[5]));
    // Oversized payloads never enter the ring.
    assert!(!p.push(SlotMeta::ethernet(), &[0u8; 241]));
    assert_eq!(p.dropped(), 2);
}

#[test]
fn hostile_positions_and_lengths_are_contained() {
    let (mem, p, c) = host_ring(8, 256);
    let base = mem.as_ptr() as *mut u8;
    assert!(p.push(SlotMeta::ethernet(), &[7; 5]));
    // A peer claims to have written a billion frames: at most `slots`
    // are visible.
    // SAFETY: writing the shared header in host memory.
    unsafe { (base.add(layout::OFF_WRITE) as *mut u64).write(1_000_000_000) };
    assert_eq!(c.queued(), 8);
    // And it puts a huge length into a slot: the frame is skipped.
    unsafe { (base.add(layout::DATA_OFFSET + 256) as *mut u32).write(0xFFFF_FFFF) };
    // The consumer keeps seeing a full ring (as if the device sent
    // frames without end), so callers bound their work per poll; every
    // call returns promptly and stays inside the ring.
    let mut buf = [0u8; 300];
    let mut got = 0;
    for _ in 0..32 {
        if c.pop(&mut buf).is_some() {
            got += 1;
        }
        assert!(c.queued() <= 8);
    }
    assert!(got >= 28);
    assert!(c.bad_frames() >= 1);
    // A slot of nothing but bad lengths: one call skips at most a ring's
    // worth and returns.
    for i in 0..8 {
        unsafe { (base.add(layout::DATA_OFFSET + i * 256) as *mut u32).write(0xFFFF_FFFF) };
    }
    let before = c.bad_frames();
    assert!(c.pop(&mut buf).is_none());
    assert_eq!(c.bad_frames() - before, 8);
    // A consumer claiming to be far ahead makes the ring look full to
    // the producer, never more than full.
    unsafe { (base.add(layout::OFF_READ) as *mut u64).write(u64::MAX) };
    assert!(p.free() <= 8);
}

#[test]
fn attach_rejects_bad_headers() {
    let len = ring_bytes(8, 256);
    let mut mem = vec![0u64; len / 8];
    let base = mem.as_mut_ptr() as *mut u8;
    // SAFETY: host memory of `len` bytes.
    assert!(unsafe { Ring::attach_raw(base, len, Role::Consumer) }.is_err());
    let _ = unsafe { Ring::init_raw(base, len, 8, 256, Role::Producer) };
    unsafe { (base.add(layout::OFF_SLOTS) as *mut u32).write(1 << 20) };
    assert!(unsafe { Ring::attach_raw(base, len, Role::Consumer) }.is_err());
    unsafe { (base.add(layout::OFF_SLOTS) as *mut u32).write(8) };
    assert!(unsafe { Ring::attach_raw(base, len - 1, Role::Consumer) }.is_err());
    assert!(unsafe { Ring::attach_raw(base, len, Role::Consumer) }.is_ok());
}

#[test]
fn wake_flags() {
    let (_mem, p, c) = host_ring(8, 256);
    c.set_flag(layout::flags::WAITING_DATA);
    assert!(p.take_flag(layout::flags::WAITING_DATA));
    assert!(!p.take_flag(layout::flags::WAITING_DATA));
    c.set_flag(layout::flags::WAITING_SPACE);
    c.clear_flag(layout::flags::WAITING_SPACE);
    assert!(!p.take_flag(layout::flags::WAITING_SPACE));
}

#[test]
fn metadata_packing() {
    let rx = RxInfo { channel: 11, band: 1, signal_dbm: -67, noise_dbm: -95, rate: 108 };
    assert_eq!(RxInfo::unpack(rx.pack()), rx);
    let tx = TxInfo { rate: 2, retries: 7, no_ack: true };
    assert_eq!(TxInfo::unpack(tx.pack()), tx);
    assert_eq!(tx.pack() & 0xFFFF_FFFF, 0, "reserved bytes");
}

#[test]
fn positions_near_the_end_of_their_range() {
    // A peer that published positions just before 2^64 at attach: the
    // counts wrap around, frames still flow in order and the ring never
    // looks more than full.
    let (mem, p, _) = host_ring(8, 256);
    let base = mem.as_ptr() as *mut u8;
    let start = u64::MAX - 3;
    // SAFETY: writing the shared header in host memory.
    unsafe {
        (base.add(layout::OFF_WRITE) as *mut u64).write(start);
        (base.add(layout::OFF_READ) as *mut u64).write(start);
    }
    let len = ring_bytes(8, 256);
    // SAFETY: `mem` outlives both rings.
    let p2 = unsafe { Ring::attach_raw(base, len, Role::Producer).unwrap() };
    let c2 = unsafe { Ring::attach_raw(base, len, Role::Consumer).unwrap() };
    drop(p);
    let mut buf = [0u8; 64];
    for i in 0..20u8 {
        assert!(p2.push(SlotMeta::ethernet(), &[i; 9]));
        assert_eq!(c2.queued(), 1);
        let (_, n) = c2.pop(&mut buf).unwrap();
        assert_eq!(&buf[..n], &[i; 9]);
        assert_eq!(p2.free(), 8);
    }
    for i in 0..8u8 {
        assert!(p2.push(SlotMeta::ethernet(), &[i]));
    }
    assert!(!p2.push(SlotMeta::ethernet(), &[9]));
    assert_eq!((c2.queued(), p2.free()), (8, 0));
    // A consumer position from nowhere: full, never more.
    // SAFETY: as above.
    unsafe { (base.add(layout::OFF_READ) as *mut u64).write(start.wrapping_add(1_000)) };
    assert!(p2.free() <= 8);
    unsafe { (base.add(layout::OFF_WRITE) as *mut u64).write(3) };
    assert!(c2.queued() <= 8);
}

#[test]
fn frames_of_every_length_survive_the_shared_copies() {
    let (_mem, p, c) = host_ring(8, 256);
    let mut buf = [0u8; 240];
    for len in 0..=240 {
        let frame: Vec<u8> = (0..len).map(|i| (i * 13 + len) as u8).collect();
        assert!(p.push(SlotMeta::ethernet(), &frame));
        let (_, n) = c.pop(&mut buf).unwrap();
        assert_eq!(&buf[..n], &frame[..]);
    }
}
