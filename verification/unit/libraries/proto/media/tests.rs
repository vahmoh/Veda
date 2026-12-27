// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `proto::media`.

use super::*;
use alloc::vec;
use alloc::vec::Vec;

fn pool(slots: u32, w: u32, h: u32) -> (Vec<u64>, Vec<u64>, FramePool, FramePool) {
    let mut state = vec![0u64; pool::STATE_BYTES / 8];
    let mut pixels = vec![0u64; FramePool::pixel_bytes(slots, w, h) / 8];
    let (s, p) = (state.as_mut_ptr() as *mut u8, pixels.as_mut_ptr() as *mut u8);
    // SAFETY: the vectors outlive both sides in each test.
    let player = unsafe { FramePool::init_raw(s, p, slots, w, h) };
    let decoder = unsafe { FramePool::attach_raw(s, pool::STATE_BYTES, p, pixels.len() * 8, Side::Decoder) }.unwrap();
    (state, pixels, player, decoder)
}

fn meta(generation: u32, pts_us: i64, w: u32, h: u32) -> SlotMeta {
    SlotMeta { generation, seq: 0, pts_us, duration_us: 40_000, width: w, height: h, flags: 0 }
}

#[test]
fn pictures_go_round_the_pool() {
    let (_s, _p, player, dec) = pool(3, 100, 50);
    assert_eq!(player.stride(), 112);
    let a = dec.claim().unwrap();
    let b = dec.claim().unwrap();
    let c = dec.claim().unwrap();
    assert_eq!(dec.claim(), None, "every slot is taken");
    // Pixels are where both sides think they are.
    // SAFETY: inside the slot.
    unsafe { dec.slot_pixels(b).add(112 * 49 + 99).write(0xFF12_3456) };
    // SAFETY: as above.
    assert_eq!(unsafe { player.slot_pixels(b).add(112 * 49 + 99).read() }, 0xFF12_3456);
    assert_eq!(player.snapshot(a), None, "not published yet");
    dec.publish(a, &meta(1, 0, 100, 50));
    dec.publish(b, &meta(1, 40_000, 100, 50));
    dec.abandon(c);
    let ma = player.snapshot(a).unwrap();
    let mb = player.snapshot(b).unwrap();
    assert!(ma.seq < mb.seq && mb.pts_us == 40_000 && dec.produced() == 2);
    assert!(player.hold(a) && !player.hold(a));
    assert_eq!(player.snapshot(a), Some(ma), "a held picture is still readable");
    assert!(player.release(a) && player.release(b));
    assert_eq!(dec.claim(), Some(a));
}

#[test]
fn seeks_and_ends_by_generation() {
    let (_s, _p, player, dec) = pool(4, 64, 64);
    for pts in 0..3 {
        let s = dec.claim().unwrap();
        dec.publish(s, &meta(1, pts * 40_000, 64, 64));
    }
    dec.set_generation(2);
    assert_eq!(dec.withdraw_other_generations(2), 3);
    let s = dec.claim().unwrap();
    dec.publish(s, &meta(2, 5_000_000, 64, 64));
    dec.set_end(2);
    assert_eq!(player.end(), Some(2));
    dec.set_generation(3);
    assert_eq!(player.end(), None, "a new generation has not ended");
    assert_eq!(dec.player_clock(), None, "the player has not said yet");
    player.set_clock(1234, 99);
    assert_eq!(dec.player_clock(), Some((1234, 99)));
    player.set_clock(-5, 100);
    assert_eq!(dec.player_clock(), Some((-5, 100)));
}

#[test]
fn the_clock_is_never_read_half_written() {
    let (_s, _p, player, dec) = pool(2, 64, 64);
    player.set_clock(1_000_000, 5_000);
    // The player stopped half way through writing a new pair: the
    // sequence is odd, and the decoder takes neither half.
    let seq = player.u64_at(pool::OFF_CLOCK_SEQ);
    let at = seq.load(Ordering::Relaxed);
    seq.store(at + 1, Ordering::Relaxed);
    player.i64_at(pool::OFF_CLOCK_US).store(9_000_000, Ordering::Relaxed);
    assert_eq!(dec.player_clock(), None);
    // Finished: the new pair, whole.
    player.u64_at(pool::OFF_CLOCK_NS).store(6_000, Ordering::Relaxed);
    seq.store(at + 2, Ordering::Release);
    assert_eq!(dec.player_clock(), Some((9_000_000, 6_000)));
    // A player attaching to the pool goes on from an even sequence.
    seq.store(at + 3, Ordering::Relaxed);
    let (s, p) = (player.state, player.pixels);
    // SAFETY: the vectors behind the pool outlive the test.
    let again = unsafe { FramePool::attach_raw(s, pool::STATE_BYTES, p, 64 * 64 * 4 * 2, Side::Player) }.unwrap();
    again.set_clock(7, 8);
    assert_eq!(dec.player_clock(), Some((7, 8)));
}

#[test]
fn heartbeats_count() {
    let mut page = vec![0u64; Heartbeat::BYTES / 8];
    // SAFETY: `page` outlives both sides.
    let (app, dec) = unsafe {
        (Heartbeat::from_raw(page.as_mut_ptr() as *mut u8), Heartbeat::from_raw(page.as_mut_ptr() as *mut u8))
    };
    assert_eq!(app.count(), 0);
    dec.beat();
    dec.beat();
    assert_eq!(app.count(), 2);
}

#[test]
fn a_hostile_decoder_cannot_mislead_the_player() {
    let (_s, _p, player, dec) = pool(2, 64, 32);
    let s = dec.claim().unwrap();
    // Larger than the pool: refused.
    dec.publish(s, &meta(1, 0, 65, 32));
    assert_eq!(player.snapshot(s), None);
    let s2 = dec.claim().unwrap();
    dec.publish(s2, &SlotMeta { duration_us: -5, ..meta(1, 0, 64, 32) });
    assert_eq!(player.snapshot(s2).unwrap().duration_us, 0);
    // States out of range read as free; slots out of range do nothing.
    assert!(!player.hold(7) && !player.release(7) && player.snapshot(7).is_none());
    player.reset(None);
    assert_eq!(player.state(0), pool::state::FREE);
    assert_eq!(player.state(1), pool::state::FREE);
}

#[test]
fn bad_pool_layouts_are_refused() {
    let mut state = vec![0u64; pool::STATE_BYTES / 8];
    let mut pixels = vec![0u64; FramePool::pixel_bytes(2, 64, 64) / 8];
    let (s, p) = (state.as_mut_ptr() as *mut u8, pixels.as_mut_ptr() as *mut u8);
    let attach = |len: usize| unsafe { FramePool::attach_raw(s, pool::STATE_BYTES, p, len, Side::Decoder) };
    assert!(attach(pixels.len() * 8).is_err(), "no magic");
    // SAFETY: the vectors are large enough.
    unsafe { FramePool::init_raw(s, p, 2, 64, 64) };
    assert!(attach(pixels.len() * 8).is_ok());
    assert!(attach(1000).is_err(), "pixels too short");
    // SAFETY: inside the state page.
    unsafe { (s.add(pool::OFF_STRIDE) as *mut u32).write(48) };
    assert!(attach(pixels.len() * 8).is_err(), "stride narrower than a row");
    unsafe { FramePool::init_raw(s, p, 2, 64, 64) };
    unsafe { (s.add(pool::OFF_SLOTS) as *mut u32).write(17) };
    assert!(attach(pixels.len() * 8).is_err(), "too many slots");
    drop(state);
}

fn ring(capacity: u32) -> (Vec<u64>, PcmRing, PcmRing) {
    let mut mem = vec![0u64; PcmRing::bytes(capacity) / 8];
    let base = mem.as_mut_ptr() as *mut u8;
    // SAFETY: `mem` outlives both sides in each test.
    let player = unsafe { PcmRing::init_raw(base, capacity, 48_000) };
    let dec = unsafe { PcmRing::attach_raw(base, mem.len() * 8, Side::Decoder) }.unwrap();
    (mem, player, dec)
}

#[test]
fn sound_records_wrap_in_order() {
    let (_m, player, dec) = ring(pcm::MIN_CAPACITY);
    let mut next = 0i16;
    let mut expect = 0i16;
    let mut pts = 0i64;
    let mut out = vec![0i16; 2 * 512];
    for round in 0..400u32 {
        let frames = 100 + (round * 37) % 900;
        let samples: Vec<i16> = (0..frames * 2)
            .map(|_| {
                next = next.wrapping_add(1);
                next
            })
            .collect();
        while !dec.write(7, pts, 0, &samples) {
            // Read some until it fits.
            let r = player.peek().unwrap().unwrap();
            assert_eq!(r.kind, pcm::kind::DATA);
            let n = player.copy(&r, &mut out);
            for s in &out[..n * 2] {
                expect = expect.wrapping_add(1);
                assert_eq!(*s, expect);
            }
            player.take(&r, n as u32);
        }
        pts += frames as i64 * 1_000_000 / 48_000;
    }
    dec.write_end(7);
    while let Some(r) = player.peek().unwrap() {
        if r.kind == pcm::kind::END {
            assert_eq!(r.generation, 7);
            player.take(&r, 0);
            break;
        }
        let n = player.copy(&r, &mut out);
        for s in &out[..n * 2] {
            expect = expect.wrapping_add(1);
            assert_eq!(*s, expect);
        }
        player.take(&r, n as u32);
    }
    assert_eq!(expect, next, "every sample arrived once");
    assert_eq!(player.peek(), Ok(None));
}

#[test]
fn records_say_when_they_are_heard() {
    let (_m, player, dec) = ring(pcm::MIN_CAPACITY);
    assert!(dec.write(3, 1_000_000, pcm::record_flags::DISCONTINUITY, &[1; 960 * 2]));
    let r = player.peek().unwrap().unwrap();
    assert_eq!((r.generation, r.frames, r.taken, r.flags), (3, 960, 0, pcm::record_flags::DISCONTINUITY));
    player.take(&r, 480);
    let r = player.peek().unwrap().unwrap();
    assert_eq!(r.taken, 480);
    assert_eq!(r.next_pts(48_000), 1_010_000);
    player.take(&r, r.frames);
    assert_eq!(player.peek(), Ok(None));
    assert!(dec.fits(pcm::MAX_FRAMES));
}

#[test]
fn a_record_changed_by_hand_reads_only_its_own_samples() {
    let (_m, player, dec) = ring(pcm::MIN_CAPACITY);
    assert!(dec.write(1, 0, 0, &[7; 2 * 8]));
    assert!(dec.write(1, 0, 0, &[9; 2 * 8]));
    let mut r = player.peek().unwrap().unwrap();
    let mut out = vec![0i16; 2 * 4096];
    // More frames than the record holds, or more taken than it has:
    // only its own samples are read.
    r.frames = u32::MAX;
    assert_eq!(player.copy(&r, &mut out), 8);
    assert!(out[..16].iter().all(|&s| s == 7));
    r.taken = u32::MAX - 1;
    assert_eq!(player.copy(&r, &mut out), 0);
    r.frames = 8;
    r.taken = 6;
    assert_eq!(player.copy(&r, &mut out), 2);
    // Taking more than there is takes the record.
    player.take(&r, u32::MAX);
    assert_eq!(player.peek().unwrap().map(|r| r.frames), Some(8));
    // A record of a larger ring is not read in a smaller one.
    let (_m2, big, big_dec) = ring(pcm::MIN_CAPACITY * 4);
    let fill = vec![1i16; 2 * pcm::MAX_FRAMES as usize];
    for _ in 0..6 {
        big_dec.write(1, 0, 0, &fill);
        let r = big.peek().unwrap().unwrap();
        big.take(&r, r.frames);
    }
    big_dec.write(1, 0, 0, &fill);
    let far = big.peek().unwrap().unwrap();
    assert!(far.offset + far.length > pcm::MIN_CAPACITY as usize);
    assert_eq!(player.copy(&far, &mut out), 0);
}

#[test]
fn a_hostile_decoder_cannot_break_the_ring() {
    let (mem, player, dec) = ring(pcm::MIN_CAPACITY);
    dec.write(1, 0, 0, &[5; 64]);
    let base = mem.as_ptr() as *mut u8;
    // A record longer than what was written.
    // SAFETY: inside `mem`.
    unsafe { (base.add(pcm::DATA_OFFSET + pcm::REC_LENGTH) as *mut u32).write(4096) };
    assert_eq!(player.peek(), Err(SharedError::BadLayout));
    // A length that is not a whole number of records.
    unsafe { (base.add(pcm::DATA_OFFSET + pcm::REC_LENGTH) as *mut u32).write(40) };
    assert_eq!(player.peek(), Err(SharedError::BadLayout));
    // More frames than the record holds.
    unsafe { (base.add(pcm::DATA_OFFSET + pcm::REC_LENGTH) as *mut u32).write(160) };
    unsafe { (base.add(pcm::DATA_OFFSET + pcm::REC_FRAMES) as *mut u32).write(100) };
    assert_eq!(player.peek(), Err(SharedError::BadLayout));
    // An unknown kind.
    unsafe { (base.add(pcm::DATA_OFFSET + pcm::REC_KIND) as *mut u32).write(9) };
    assert_eq!(player.peek(), Err(SharedError::BadLayout));
    // A write position far ahead is clamped to the ring.
    let (_m2, player2, dec2) = ring(pcm::MIN_CAPACITY);
    dec2.u64_at(pcm::OFF_WRITE_POS).store(1 << 50, Ordering::Release);
    assert!(player2.filled() <= pcm::MIN_CAPACITY as usize);
    // And a hostile player cannot make the decoder overwrite records.
    let (_m3, player3, dec3) = ring(pcm::MIN_CAPACITY);
    dec3.write(1, 0, 0, &[1; 2000]);
    player3.u64_at(pcm::OFF_READ_POS).store(u64::MAX / 3, Ordering::Release);
    assert!(dec3.filled() <= pcm::MIN_CAPACITY as usize);
    assert!(!dec3.fits(pcm::MAX_FRAMES) || dec3.filled() + record_len(pcm::MAX_FRAMES) <= pcm::MIN_CAPACITY as usize);
}

#[test]
fn the_largest_media_info_fits_in_a_message() {
    let text = |n: usize| "é".repeat(n / 2);
    let video = VideoStream {
        index: u32::MAX,
        codec: text(MAX_NAME),
        width: MAX_SIDE,
        height: MAX_SIDE,
        sample_aspect: Rational::new(u32::MAX, u32::MAX),
        rotation: 270,
        mirrored: true,
        frame_rate: Rational::new(u32::MAX, 1),
        bit_depth: 16,
        colour: Colour { primaries: 9, transfer: 16, matrix: 9, full_range: true },
        hdr: true,
        decodable: true,
        default: true,
        language: text(MAX_LANGUAGE),
        title: text(MAX_TEXT),
    };
    let audio = AudioStream {
        index: u32::MAX,
        codec: text(MAX_NAME),
        rate: 192_000,
        channels: 8,
        decodable: true,
        default: true,
        language: text(MAX_LANGUAGE),
        title: text(MAX_TEXT),
    };
    let info = MediaInfo {
        container: text(MAX_NAME),
        duration_us: Some(MAX_DURATION_US),
        seekable: true,
        bit_rate: u64::MAX,
        title: text(MAX_TEXT),
        artist: text(MAX_TEXT),
        video: vec![video; MAX_VIDEO_STREAMS],
        audio: vec![audio; MAX_AUDIO_STREAMS],
        subtitles: u32::MAX,
        chapters: vec![Chapter { start_us: MAX_DURATION_US, title: text(MAX_TEXT) }; MAX_CHAPTERS],
        selected_video: Some(u32::MAX),
        selected_audio: Some(u32::MAX),
    };
    assert!(info.is_valid());
    let mut e = ipc::Encoder::with_header(2, 1, ipc::FLAG_RESPONSE);
    ipc::Encode::encode(Ok::<MediaInfo, MediaError>(info), &mut e);
    assert!(e.bytes.len() < abi::CHANNEL_MAX_BYTES, "{} bytes", e.bytes.len());
    // And the most checksums.
    let mut e = ipc::Encoder::with_header(12, 1, ipc::FLAG_RESPONSE);
    let sums = vec![PictureChecksum { pts_us: i64::MAX, md5: [0xFF; 16] }; MAX_CHECKSUMS as usize];
    ipc::Encode::encode(Ok::<Vec<PictureChecksum>, MediaError>(sums), &mut e);
    assert!(e.bytes.len() < abi::CHANNEL_MAX_BYTES, "{} bytes", e.bytes.len());
}

#[test]
fn pictures_are_shown_upright_and_square() {
    let square = Rational::new(1, 1);
    assert_eq!(display_size(1920, 1080, square, 0), (1920, 1080));
    assert_eq!(display_size(1920, 1080, Rational::default(), 90), (1080, 1920));
    // Anamorphic DVD: 720x480 shown 16:9 (wider) and 4:3 (taller).
    assert_eq!(display_size(720, 480, Rational::new(32, 27), 0), (854, 480));
    assert_eq!(display_size(720, 480, Rational::new(8, 9), 0), (720, 540));
    assert_eq!(display_size(720, 480, Rational::new(32, 27), 270), (480, 854));
    // Hostile values stay within bounds.
    let (w, h) = display_size(8192, 1, Rational::new(u32::MAX, 1), 0);
    assert!(w <= MAX_SIDE * 4 && h == 1);
}

#[test]
fn sizes_fit_in_boxes() {
    assert_eq!(fit(1920, 1080, 1280, 800), (1280, 720));
    assert_eq!(fit(1080, 1920, 1280, 800), (450, 800));
    assert_eq!(fit(640, 360, 240, 135), (240, 135));
    assert_eq!(fit(4000, 1, 100, 100), (100, 1));
    assert_eq!(fit(0, 0, 0, 0), (1, 1));
}

#[test]
fn media_info_is_checked() {
    let mut info = MediaInfo {
        container: "matroska".into(),
        duration_us: Some(1),
        seekable: true,
        bit_rate: 0,
        title: String::new(),
        artist: String::new(),
        video: Vec::new(),
        audio: Vec::new(),
        subtitles: 0,
        chapters: Vec::new(),
        selected_video: None,
        selected_audio: None,
    };
    assert!(info.is_valid());
    info.selected_audio = Some(1);
    assert!(!info.is_valid(), "a selected stream that is not listed");
    info.selected_audio = None;
    info.container = "x".repeat(MAX_NAME + 1);
    assert!(!info.is_valid());
    info.container = "matroska".into();
    // Times the player could not do arithmetic on.
    for bad in [-1, MAX_DURATION_US + 1, i64::MIN, i64::MAX] {
        info.duration_us = Some(bad);
        assert!(!info.is_valid(), "a duration of {bad}");
    }
    info.duration_us = None;
    info.chapters = vec![Chapter { start_us: i64::MIN, title: String::new() }];
    assert!(!info.is_valid(), "a chapter before the start");
    info.chapters[0].start_us = MAX_DURATION_US;
    assert!(info.is_valid());
    assert_eq!(bounded("aé", 2), "a");
    assert_eq!(bounded("abc", 8), "abc");
}
