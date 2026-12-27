// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `videogen::mkv`.

use super::read::{Element, children, simple_block};
use super::*;

fn size(n: u64) -> Vec<u8> {
    let mut v = Vec::new();
    put_size(&mut v, n);
    v
}

#[test]
fn sizes_are_short_and_never_unknown() {
    assert_eq!(size(0), [0x80]);
    assert_eq!(size(126), [0xFE]);
    // 0xFF would be "unknown".
    assert_eq!(size(127), [0x40, 0x7F]);
    assert_eq!(size(16_382), [0x7F, 0xFE]);
    assert_eq!(size(16_383), [0x20, 0x3F, 0xFF]);
    // Six bytes: the marker bit, then 2^40.
    assert_eq!(size(1 << 40), [0x05, 0, 0, 0, 0, 0]);
    let mut v = Vec::new();
    put_id(&mut v, id::SEGMENT);
    put_id(&mut v, id::SEEK);
    put_id(&mut v, id::CUE_TIME);
    put_id(&mut v, id::TIMESTAMP_SCALE);
    assert_eq!(v, [0x18, 0x53, 0x80, 0x67, 0x4D, 0xBB, 0xB3, 0x2A, 0xD7, 0xB1]);
    let mut v = Vec::new();
    uint(&mut v, id::TRACK_NUMBER, 0);
    uint(&mut v, id::TRACK_NUMBER, 300);
    assert_eq!(v, [0xD7, 0x81, 0, 0xD7, 0x82, 0x01, 0x2C]);
}

struct Parsed<'a> {
    segment: Element<'a>,
    top: Vec<Element<'a>>,
}

fn parse(file: &[u8]) -> Parsed<'_> {
    let top = children(file).unwrap();
    assert_eq!(top.len(), 2);
    assert_eq!(top[0].id, id::EBML);
    let ebml = top[0];
    assert_eq!(ebml.child(id::DOC_TYPE).string(), "matroska");
    assert_eq!(ebml.child(id::DOC_TYPE_VERSION).uint(), 4);
    assert_eq!(ebml.child(id::DOC_TYPE_READ_VERSION).uint(), 2);
    assert_eq!(ebml.child(id::EBML_MAX_SIZE_LENGTH).uint(), 8);
    let segment = top[1];
    assert_eq!(segment.id, id::SEGMENT);
    assert_eq!(segment.data_offset + segment.data.len(), file.len(), "the Segment's size is the rest");
    Parsed { segment, top: segment.children() }
}

/// A movie at 30 fps with a key frame every 5 frames and FLAC-sized
/// sound blocks.
fn movie<'a>(frames: &'a [Vec<u8>], sound: &'a [Vec<u8>]) -> Movie<'a> {
    Movie {
        title: "Test",
        duration_ms: 1000.0,
        video: Video {
            width: 64,
            height: 48,
            frame_ns: 33_333_333,
            codec_private: &[0x81, 0x1F, 0x0C, 0x00],
            frames: frames
                .iter()
                .enumerate()
                .map(|(i, d)| Frame { time_ms: (i as u64 * 1000 + 15) / 30, key: i % 5 == 0, data: d })
                .collect(),
        },
        audio: Some(Audio {
            rate: 48_000,
            channels: 2,
            bit_depth: 16,
            codec_private: b"fLaC\x80\0\0\x22",
            frames: sound
                .iter()
                .enumerate()
                .map(|(i, d)| Frame { time_ms: (i as u64 * 4096 * 1000 + 24_000) / 48_000, key: true, data: d })
                .collect(),
        }),
    }
}

#[test]
fn a_movie_parses_back() {
    let frames: Vec<Vec<u8>> = (0..30u8).map(|i| vec![i; 10 + i as usize]).collect();
    let sound: Vec<Vec<u8>> = (0..12u8).map(|i| vec![0xA0 | i; 50]).collect();
    let m = movie(&frames, &sound);
    let file = mux(&m).unwrap();
    let p = parse(&file);
    let ids: Vec<u32> = p.top.iter().map(|e| e.id).collect();
    let mut expected = vec![id::SEEK_HEAD, id::INFO, id::TRACKS];
    expected.extend([id::CLUSTER; 6]);
    expected.push(id::CUES);
    assert_eq!(ids, expected);

    // The SeekHead points at Info, Tracks and Cues.
    let base = p.segment.data_offset;
    for seek in p.top[0].children() {
        let target = seek.child(id::SEEK_ID).data.iter().fold(0u32, |v, &b| v << 8 | b as u32);
        let pos = seek.child(id::SEEK_POSITION).uint() as usize;
        let e = p.top.iter().find(|e| e.offset == base + pos).expect("an element at the position");
        assert_eq!(e.id, target);
    }

    let info = p.top[1];
    assert_eq!(info.child(id::TIMESTAMP_SCALE).uint(), 1_000_000);
    assert_eq!(info.child(id::DURATION).float(), 1000.0);
    assert_eq!(info.child(id::TITLE).string(), "Test");
    assert_eq!(info.child(id::MUXING_APP).string(), "Veda videogen");
    assert_eq!(info.child(id::WRITING_APP).string(), "Veda videogen");

    let entries = p.top[2].children();
    assert_eq!(entries.len(), 2);
    let v = entries[0];
    assert_eq!(v.child(id::TRACK_NUMBER).uint(), 1);
    assert_eq!(v.child(id::TRACK_TYPE).uint(), 1);
    assert_eq!(v.child(id::CODEC_ID).string(), "V_AV1");
    assert_eq!(v.child(id::CODEC_PRIVATE).data, [0x81, 0x1F, 0x0C, 0x00]);
    assert_eq!(v.child(id::DEFAULT_DURATION).uint(), 33_333_333);
    let video = v.child(id::VIDEO);
    assert_eq!((video.child(id::PIXEL_WIDTH).uint(), video.child(id::PIXEL_HEIGHT).uint()), (64, 48));
    let colour = video.child(id::COLOUR);
    for e in [id::MATRIX_COEFFICIENTS, id::RANGE, id::TRANSFER_CHARACTERISTICS, id::PRIMARIES] {
        assert_eq!(colour.child(e).uint(), 1);
    }
    let a = entries[1];
    assert_eq!(a.child(id::TRACK_NUMBER).uint(), 2);
    assert_eq!(a.child(id::TRACK_TYPE).uint(), 2);
    assert_eq!(a.child(id::CODEC_ID).string(), "A_FLAC");
    assert_eq!(a.child(id::CODEC_PRIVATE).data, b"fLaC\x80\0\0\x22");
    let audio = a.child(id::AUDIO);
    assert_eq!(audio.child(id::SAMPLING_FREQUENCY).float(), 48_000.0);
    assert_eq!(audio.child(id::CHANNELS).uint(), 2);
    assert_eq!(audio.child(id::BIT_DEPTH).uint(), 16);

    // Clusters: one per key frame, blocks in time order, every frame once.
    let mut video_frames = Vec::new();
    let mut sound_frames = Vec::new();
    let mut last = 0;
    let clusters: Vec<&Element<'_>> = p.top.iter().filter(|e| e.id == id::CLUSTER).collect();
    for (i, c) in clusters.iter().enumerate() {
        let kids = c.children();
        assert_eq!(kids[0].id, id::TIMESTAMP);
        let start = kids[0].uint();
        assert_eq!(start, m.video.frames[i * 5].time_ms);
        for b in &kids[1..] {
            assert_eq!(b.id, id::SIMPLE_BLOCK);
            let (track, rel, flags, data) = simple_block(b.data);
            let t = (start as i64 + rel as i64) as u64;
            assert!(t >= last, "blocks in time order");
            last = t;
            match track {
                1 => {
                    let n = video_frames.len();
                    assert_eq!(t, m.video.frames[n].time_ms);
                    assert_eq!(flags & 0x80 != 0, n % 5 == 0, "frame {n}'s key flag");
                    assert_eq!(rel == 0, n % 5 == 0, "clusters start with their key frame");
                    video_frames.push(data);
                }
                2 => {
                    assert_eq!(flags, 0x80);
                    sound_frames.push(data);
                }
                t => panic!("track {t}"),
            }
        }
    }
    assert_eq!(video_frames, frames.iter().map(|f| f.as_slice()).collect::<Vec<_>>());
    assert_eq!(sound_frames, sound.iter().map(|f| f.as_slice()).collect::<Vec<_>>());

    // Cues: every key frame, pointing at its cluster.
    let points = p.top.last().unwrap().children();
    assert_eq!(points.len(), clusters.len());
    for (point, cluster) in points.iter().zip(&clusters) {
        assert_eq!(point.id, id::CUE_POINT);
        let time = point.child(id::CUE_TIME).uint();
        let pos = point.child(id::CUE_TRACK_POSITIONS);
        assert_eq!(pos.child(id::CUE_TRACK).uint(), 1);
        assert_eq!(base + pos.child(id::CUE_CLUSTER_POSITION).uint() as usize, cluster.offset);
        assert_eq!(time, cluster.children()[0].uint());
    }
}

#[test]
fn a_silent_movie_has_one_track() {
    let frames: Vec<Vec<u8>> = (0..7u8).map(|i| vec![i; 3]).collect();
    let mut m = movie(&frames, &[]);
    m.audio = None;
    let file = mux(&m).unwrap();
    let p = parse(&file);
    let tracks = p.top.iter().find(|e| e.id == id::TRACKS).unwrap();
    assert_eq!(tracks.children().len(), 1);
    let blocks: usize = p.top.iter().filter(|e| e.id == id::CLUSTER).map(|c| c.children().len() - 1).sum();
    assert_eq!(blocks, 7);
}

#[test]
fn bad_movies_are_refused() {
    let frames: Vec<Vec<u8>> = (0..3u8).map(|i| vec![i; 3]).collect();
    let mut m = movie(&frames, &[]);
    m.video.frames[0].key = false;
    assert_eq!(mux(&m).err(), Some(Error::NoKeyFrame));
    m.video.frames.clear();
    assert_eq!(mux(&m).err(), Some(Error::NoKeyFrame));
    let mut m = movie(&frames, &[]);
    m.video.frames[2].time_ms = 40_000;
    assert_eq!(mux(&m).err(), Some(Error::TooFar(40_000)));
}
