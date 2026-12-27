// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `videogen`.

use super::*;
use crate::mkv::{id, read};

/// A tiny film through the whole pipeline: groups of pictures encoded on
/// the pool and joined, its sound, and the file read back.
#[test]
fn a_tiny_film_parses_back() {
    let films = [Film {
        file: "Tiny.mkv",
        title: "Tiny",
        settings: av1::Settings { width: 64, height: 48, fps: 30, key_interval: 10, quantizer: 120, speed: SPEED },
        frames: 25,
        picture: Box::new(|f| {
            (0..64 * 48u32).map(|i| 0xFF00_0000 | ((i % 64 * 4 + f * 3) & 0xFF) << 16 | (i / 64 * 5) << 8).collect()
        }),
        sound: Some(|| (0..2 * 40_000).map(|i| ((i as f32 * 0.013).sin() * 4000.0) as i16).collect()),
    }];
    let jobs = [
        Job::Pictures { film: 0, first: 0, count: 10 },
        Job::Pictures { film: 0, first: 10, count: 10 },
        Job::Pictures { film: 0, first: 20, count: 5 },
        Job::Sound { film: 0 },
    ];
    let mut groups = Vec::new();
    let mut pcm = Vec::new();
    for out in run_all(&films, &jobs, None).unwrap() {
        match out {
            Output::Pictures(v, _) => groups.push(v),
            Output::Sound(s) => pcm = s,
        }
    }
    let video = join(groups).unwrap();
    assert_eq!(video.md5.len(), 25);
    let sound = flac::encode(&pcm, 2, RATE);
    let file = mux(&films[0], &video, Some(&sound)).unwrap();

    let top = read::children(&file).unwrap();
    assert_eq!(top.iter().map(|e| e.id).collect::<Vec<_>>(), [id::EBML, id::SEGMENT]);
    let segment = top[1].children();
    let info = segment.iter().find(|e| e.id == id::INFO).unwrap();
    assert!((info.child(id::DURATION).float() - 2500.0 / 3.0).abs() < 1e-6);
    assert_eq!(info.child(id::TITLE).string(), "Tiny");
    let tracks = segment.iter().find(|e| e.id == id::TRACKS).unwrap().children();
    assert_eq!(tracks[0].child(id::CODEC_PRIVATE).data, video.config);
    assert_eq!(tracks[0].child(id::DEFAULT_DURATION).uint(), 33_333_333);
    assert_eq!(tracks[1].child(id::CODEC_PRIVATE).data, sound.header());

    let clusters: Vec<_> = segment.iter().filter(|e| e.id == id::CLUSTER).collect();
    let starts: Vec<u64> = clusters.iter().map(|c| c.child(id::TIMESTAMP).uint()).collect();
    assert_eq!(starts, [0, 333, 667]);
    let (mut pictures, mut flac_file) = (Vec::new(), sound.header());
    let mut audio_times = Vec::new();
    for c in &clusters {
        let start = c.child(id::TIMESTAMP).uint() as i64;
        for b in c.children().iter().filter(|e| e.id == id::SIMPLE_BLOCK) {
            let (track, rel, flags, data) = read::simple_block(b.data);
            let t = start + rel as i64;
            if track == 1 {
                let n = pictures.len() as i64;
                assert_eq!(t, (n * 1000 + 15) / 30, "picture {n}'s time");
                assert_eq!(flags & 0x80 != 0, n % 10 == 0, "picture {n}'s key flag");
                pictures.push(data);
            } else {
                assert_eq!(flags, 0x80);
                audio_times.push(t);
                flac_file.extend_from_slice(data);
            }
        }
    }
    let packets: Vec<&[u8]> = video.packets.iter().map(|p| p.data.as_slice()).collect();
    assert_eq!(pictures, packets);
    // 40000 samples: ten blocks, 85.3 ms apart.
    assert_eq!(audio_times, (0..10).map(|j| (j * 4096 * 1000 + 24_000) / 48_000).collect::<Vec<i64>>());
    assert_eq!(flac::decode::decode(&flac_file).unwrap().pcm, pcm);
    let cues = segment.iter().find(|e| e.id == id::CUES).unwrap().children();
    assert_eq!(cues.len(), 3);
}
