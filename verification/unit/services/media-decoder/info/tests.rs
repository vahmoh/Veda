// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `media_decoder::info`.

extern crate std;

use super::*;
use alloc::vec;

fn put(dst: &mut [u8], s: &str) {
    dst[..s.len()].copy_from_slice(s.as_bytes());
}

fn stream(index: u32, kind: u32, codec: &str) -> ffi::Stream {
    let mut s = ffi::Stream::zeroed();
    s.index = index;
    s.kind = kind;
    put(&mut s.codec, codec);
    s.decodable = 1;
    s
}

#[test]
fn descriptions_become_media_info() {
    let mut info = ffi::Info::zeroed();
    info.duration_us = 16_000_000;
    info.start_us = 500_000;
    info.seekable = 1;
    put(&mut info.container, "matroska");
    put(&mut info.title, "Aurora Timelapse");
    let mut v = stream(0, KIND_VIDEO, "av1");
    (v.width, v.height, v.fps_num, v.fps_den, v.rotation, v.transfer) = (1280, 720, 24, 1, 90, 16);
    let cover = ffi::Stream { cover: 1, ..stream(1, KIND_VIDEO, "mjpeg") };
    let a = ffi::Stream { rate: 48_000, channels: 2, ..stream(2, KIND_AUDIO, "flac") };
    let sub = stream(3, KIND_SUBTITLE, "subrip");
    let chapters = vec![(500_000, b"Start\0".to_vec()), (8_500_000, b"Middle".to_vec())];
    let m = media_info(&info, &[v, cover, a, sub], &chapters, Some(0), Some(2));
    assert!(m.is_valid());
    assert_eq!(m.container, "matroska");
    assert_eq!(m.duration_us, Some(16_000_000));
    assert_eq!(m.video.len(), 1, "the cover picture is not a video");
    let vs = m.video_stream().unwrap();
    assert_eq!((vs.codec.as_str(), vs.rotation, vs.hdr), ("av1", 90, true));
    assert_eq!(vs.display_size(), (720, 1280));
    assert_eq!(m.audio_stream().unwrap().rate, 48_000);
    assert_eq!(m.subtitles, 1);
    assert_eq!(m.chapters[1], Chapter { start_us: 8_000_000, title: "Middle".into() });
    assert_eq!(playable(&m), Ok(()));
}

#[test]
fn unknown_and_hostile_values() {
    let mut info = ffi::Info::zeroed();
    info.duration_us = NO_TIME;
    info.start_us = NO_TIME;
    let mut v = stream(0, KIND_VIDEO, "h264");
    (v.width, v.rotation, v.bit_depth) = (u32::MAX, 45, 99);
    let m = media_info(&info, &[v], &[], Some(7), None);
    assert_eq!(m.duration_us, None);
    assert!(m.is_valid());
    assert_eq!(m.selected_video, None, "a stream that is not listed");
    assert_eq!((m.video[0].width, m.video[0].rotation, m.video[0].bit_depth), (MAX_SIDE, 0, 16));
    assert_eq!(playable(&m), Err(media::MediaError::Unsupported));
    assert_eq!(playable(&media_info(&info, &[], &[], None, None)), Err(media::MediaError::Corrupt));
    assert_eq!((index(-3), index(4)), (None, Some(4)));
    // Times beyond the protocol's: not known, or kept within it.
    info.duration_us = i64::MAX;
    let m = media_info(&info, &[], &[(i64::MAX, b"Far".to_vec())], None, None);
    assert_eq!(m.duration_us, None, "longer than any source");
    assert_eq!(m.chapters[0].start_us, MAX_DURATION_US);
    assert!(m.is_valid());
}
