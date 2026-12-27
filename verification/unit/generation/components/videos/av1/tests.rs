// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `videogen::av1`.

use super::*;

fn obu(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut v = vec![kind << 3 | 0x02];
    let mut n = payload.len();
    loop {
        let b = (n & 0x7F) as u8;
        n >>= 7;
        v.push(if n > 0 { b | 0x80 } else { b });
        if n == 0 {
            break;
        }
    }
    v.extend_from_slice(payload);
    v
}

#[test]
fn obus_split_and_lose_their_temporal_delimiter() {
    let mut tu = obu(OBU_TEMPORAL_DELIMITER, &[]);
    tu.extend(obu(OBU_SEQUENCE_HEADER, &[1, 2, 3]));
    tu.extend(obu(6, &[7; 300]));
    let obus = split_obus(&tu).unwrap();
    let kinds: Vec<u8> = obus.iter().map(|o| o.kind).collect();
    assert_eq!(kinds, [OBU_TEMPORAL_DELIMITER, OBU_SEQUENCE_HEADER, 6]);
    assert_eq!(obus[0].bytes, 0..2);
    assert_eq!(obus[1].bytes, 2..7);
    // 300 bytes need a two-byte size.
    assert_eq!(obus[2].bytes, 7..7 + 3 + 300);
    // An extension byte and a last OBU without a size.
    let tail = [6 << 3 | 0x04, 0x08, 9, 9, 9];
    let obus = split_obus(&tail).unwrap();
    assert_eq!(obus, [Obu { kind: 6, bytes: 0..5 }]);
}

#[test]
fn bad_temporal_units_are_errors() {
    assert!(split_obus(&[0x80]).is_err(), "forbidden bit");
    assert!(split_obus(&[6 << 3 | 0x02, 5, 1, 2]).is_err(), "too short");
    assert!(split_obus(&[6 << 3 | 0x02, 0x80]).is_err(), "size cut short");
    assert!(split_obus(&[6 << 3 | 0x04]).is_err(), "extension cut short");
    assert!(split_obus(&[]).unwrap().is_empty());
}

/// A small encode: every packet is one frame with the reconstruction,
/// key frames at the interval, no temporal delimiters, and the codec
/// configuration carries the sequence header.
#[test]
fn a_small_encode() {
    let settings = Settings { width: 64, height: 48, fps: 30, key_interval: 4, quantizer: 120, speed: 10 };
    let mut enc = Encoder::new(settings).unwrap();
    for i in 0..10u32 {
        let pixels: Vec<u32> = (0..64 * 48u32)
            .map(|p| {
                let (x, y) = (p % 64, p / 64);
                0xFF00_0000 | ((x * 4 + i * 8) & 0xFF) << 16 | ((y * 5) & 0xFF) << 8 | 0x60
            })
            .collect();
        enc.push(&crate::yuv::from_rgb(&pixels, 64, 48)).unwrap();
    }
    assert!(matches!(enc.push(&crate::yuv::from_rgb(&[0; 4], 2, 2)), Err(Error::Size { .. })));
    let video = enc.finish().unwrap();
    assert_eq!(video.packets.len(), 10);
    assert_eq!(video.md5.len(), 10);
    let keys: Vec<bool> = video.packets.iter().map(|p| p.key).collect();
    assert_eq!(keys, [true, false, false, false, true, false, false, false, true, false]);
    for p in &video.packets {
        let obus = split_obus(&p.data).unwrap();
        assert!(obus.iter().all(|o| o.kind != OBU_TEMPORAL_DELIMITER));
        assert_eq!(obus.iter().any(|o| o.kind == OBU_SEQUENCE_HEADER), p.key);
    }
    // marker 1, version 1; profile 0, level 31; 4:2:0 8-bit.
    assert_eq!(video.config[..3], [0x81, 0x1F, 0x0C]);
    let obus = split_obus(&video.config[4..]).unwrap();
    assert_eq!(obus.len(), 1);
    assert_eq!(obus[0].kind, OBU_SEQUENCE_HEADER);
    // The same every time.
    let again = {
        let mut enc = Encoder::new(settings).unwrap();
        let pixels = vec![0xFF20_4060; 64 * 48];
        for _ in 0..3 {
            enc.push(&crate::yuv::from_rgb(&pixels, 64, 48)).unwrap();
        }
        enc.finish().unwrap()
    };
    let twice = {
        let mut enc = Encoder::new(settings).unwrap();
        let pixels = vec![0xFF20_4060; 64 * 48];
        for _ in 0..3 {
            enc.push(&crate::yuv::from_rgb(&pixels, 64, 48)).unwrap();
        }
        enc.finish().unwrap()
    };
    assert_eq!(again.md5, twice.md5);
    assert_eq!(
        again.packets.iter().map(|p| &p.data).collect::<Vec<_>>(),
        twice.packets.iter().map(|p| &p.data).collect::<Vec<_>>()
    );
}

/// A flat picture decodes to its own value everywhere (the encoder's
/// reconstruction is checked against the MD5 of the planes it was given).
#[test]
fn a_flat_picture_reconstructs_exactly() {
    let settings = Settings { width: 32, height: 32, fps: 30, key_interval: 30, quantizer: 60, speed: 10 };
    let mut enc = Encoder::new(settings).unwrap();
    enc.keep(vec![0]);
    let picture = crate::yuv::from_rgb(&vec![0xFF80_8080; 32 * 32], 32, 32);
    enc.push(&picture).unwrap();
    let video = enc.finish().unwrap();
    assert_eq!(video.kept, [(0, picture.clone())]);
    let mut md5 = Md5::new();
    md5.update(&picture.y);
    md5.update(&picture.u);
    md5.update(&picture.v);
    assert_eq!(video.md5[0], <[u8; 16]>::from(md5.finalize()));
}
