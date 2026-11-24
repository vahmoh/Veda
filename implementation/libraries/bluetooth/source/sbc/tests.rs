// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The codec's tests: frames' lengths and headers, the bit allocation, the
//! encoder's frames decoded again (how close to what went in, in every
//! configuration), and frames that BlueZ's libsbc encoded, decoded.
//!
//! libsbc 2.1 also decodes the encoder's frames of `testdata/sbc`'s
//! configurations (`make.py --check`): as close to the signal as its own,
//! to a tenth of a decibel, the frames all but byte for byte libsbc's (the
//! rest its fixed point's rounding).

use alloc::vec;
use alloc::vec::Vec;

use super::decoder::Decoder;
use super::*;

/// A tone of `hz` at `amplitude`, `frames` of `channels` (the right one a
/// little quieter, and later by a quarter turn), sampled at `rate`.
pub(crate) fn tone(hz: f64, amplitude: f64, rate: u32, channels: usize, frames: usize) -> Vec<i16> {
    let mut out = Vec::with_capacity(frames * channels);
    for n in 0..frames {
        let t = n as f64 / rate as f64;
        for ch in 0..channels {
            let (a, phase) = if ch == 0 { (amplitude, 0.0) } else { (amplitude * 0.8, core::f64::consts::FRAC_PI_2) };
            out.push((a * libm::sin(2.0 * core::f64::consts::PI * hz * t + phase)) as i16);
        }
    }
    out
}

/// Encodes `pcm` frame by frame with `config`.
fn encode(config: Config, pcm: &[i16]) -> Vec<u8> {
    let mut enc = Encoder::new(config).unwrap();
    let step = config.samples() * config.channels();
    let mut out = Vec::new();
    let mut frame = vec![0u8; config.frame_length()];
    for chunk in pcm.chunks_exact(step) {
        let n = enc.encode(chunk, &mut frame).unwrap();
        out.extend_from_slice(&frame[..n]);
    }
    out
}

/// Decodes a stream of frames, checking that each is of `config`.
fn decode(config: Config, mut data: &[u8]) -> Vec<i16> {
    let mut dec = Decoder::new();
    let mut out = Vec::new();
    while !data.is_empty() {
        let (c, len) = dec.decode(data, &mut out).unwrap();
        assert_eq!(c, config);
        data = &data[len..];
    }
    out
}

/// The signal to noise ratio (dB) of `decoded` against `original`, past
/// the codec's delay of `delay` frames and the filters' settling.
pub(crate) fn snr(original: &[i16], decoded: &[i16], channels: usize, delay: usize) -> f64 {
    let skip = 2048;
    let (mut signal, mut noise) = (0f64, 0f64);
    for n in skip..original.len() / channels - delay {
        for ch in 0..channels {
            let o = original[n * channels + ch] as f64;
            let d = decoded[(n + delay) * channels + ch] as f64;
            signal += o * o;
            noise += (o - d) * (o - d);
        }
    }
    10.0 * libm::log10(signal / noise.max(1e-9))
}

/// The codec's delay (frames): the analysis and synthesis filters' lengths
/// less one block.
fn delay(subbands: u8) -> usize {
    10 * subbands as usize - subbands as usize + 1
}

fn config(
    frequency: Frequency,
    mode: ChannelMode,
    blocks: u8,
    subbands: u8,
    allocation: Allocation,
    bitpool: u8,
) -> Config {
    Config { frequency, mode, blocks, subbands, allocation, bitpool }
}

/// A2DP's recommended settings (Table 4.7): high quality joint stereo.
fn high_quality(frequency: Frequency) -> Config {
    let bitpool = if frequency == Frequency::Hz44100 { 53 } else { 51 };
    config(frequency, ChannelMode::JointStereo, 16, 8, Allocation::Loudness, bitpool)
}

#[test]
fn frame_lengths_and_rates_are_the_specifications() {
    // A2DP's Table 4.7.
    let cases = [
        (Frequency::Hz44100, ChannelMode::Mono, 19, 46, 127),
        (Frequency::Hz48000, ChannelMode::Mono, 18, 44, 132),
        (Frequency::Hz44100, ChannelMode::JointStereo, 35, 83, 229),
        (Frequency::Hz48000, ChannelMode::JointStereo, 33, 79, 237),
        (Frequency::Hz44100, ChannelMode::Mono, 31, 70, 193),
        (Frequency::Hz48000, ChannelMode::Mono, 29, 66, 198),
        (Frequency::Hz44100, ChannelMode::JointStereo, 53, 119, 328),
        (Frequency::Hz48000, ChannelMode::JointStereo, 51, 115, 345),
    ];
    for (f, mode, bitpool, length, kbps) in cases {
        let c = config(f, mode, 16, 8, Allocation::Loudness, bitpool);
        assert_eq!(c.frame_length(), length, "{c:?}");
        // The table's rates are rounded to kb/s.
        assert_eq!((c.bitrate() + 500) / 1000, kbps, "{c:?}");
    }
}

#[test]
fn configurations_are_checked() {
    let good = high_quality(Frequency::Hz48000);
    assert_eq!(good.check(), Ok(()));
    assert_eq!(Config { blocks: 5, ..good }.check(), Err(SbcError::BadShape));
    assert_eq!(Config { subbands: 6, ..good }.check(), Err(SbcError::BadShape));
    assert_eq!(Config { bitpool: 1, ..good }.check(), Err(SbcError::BadBitpool));
    assert_eq!(Config { bitpool: 251, ..good }.check(), Err(SbcError::BadBitpool));
    let mono = config(Frequency::Hz48000, ChannelMode::Mono, 16, 4, Allocation::Snr, 64);
    assert_eq!(mono.check(), Ok(()));
    assert_eq!(Config { bitpool: 65, ..mono }.check(), Err(SbcError::BadBitpool));
}

#[test]
fn headers_say_their_configuration() {
    for f in [Frequency::Hz16000, Frequency::Hz32000, Frequency::Hz44100, Frequency::Hz48000] {
        for mode in [ChannelMode::Mono, ChannelMode::DualChannel, ChannelMode::Stereo, ChannelMode::JointStereo] {
            for blocks in [4, 8, 12, 16] {
                for subbands in [4, 8] {
                    for allocation in [Allocation::Loudness, Allocation::Snr] {
                        let c = config(f, mode, blocks, subbands, allocation, 20);
                        let h = c.header();
                        assert_eq!(Config::from_header(h[0], h[1]), c);
                    }
                }
            }
        }
    }
}

/// The CRC over whole bytes, as libsbc's table computes it, and over a
/// last part of a byte.
#[test]
fn the_check_is_sbcs_crc8() {
    assert_eq!(crc8(&[], 0), 0x0F);
    // From the bit-by-bit definition: one bit of 1 into 0x0F.
    assert_eq!(crc8(&[0x80], 1), 0x1E ^ 0x1D);
    // A frame's header (48 kHz, 16 blocks, joint stereo, loudness, 8
    // subbands; bitpool 51), then a join byte and the scale factors.
    let a = crc8(&[0xBD, 0x33], 16);
    let mut by_bits = 0x0Fu8;
    for byte in [0xBDu8, 0x33] {
        for i in (0..8).rev() {
            let top = by_bits >> 7;
            by_bits <<= 1;
            if top ^ ((byte >> i) & 1) != 0 {
                by_bits ^= 0x1D;
            }
        }
    }
    assert_eq!(a, by_bits);
}

#[test]
fn the_bit_allocation_spends_the_bitpool() {
    // Loudness at 48 kHz, joint stereo, eight subbands: every bit of the
    // bitpool goes to a subband, none gets more than 16, and louder
    // subbands get more.
    let c = high_quality(Frequency::Hz48000);
    let sf = [[9, 8, 7, 6, 5, 4, 3, 2], [8, 7, 6, 5, 4, 3, 2, 1]];
    let mut bits = [[0u8; 8]; 2];
    allocate(&c, &sf, &mut bits);
    let total: u32 = bits.iter().flat_map(|b| b.iter()).map(|&b| b as u32).sum();
    assert_eq!(total, c.bitpool as u32);
    assert!(bits.iter().flat_map(|b| b.iter()).all(|&b| b <= 16 && b != 1));
    assert!(bits[0][0] >= bits[0][7]);
    // Silence: nothing needs bits, and the bitpool still goes somewhere.
    allocate(&c, &[[0; 8]; 2], &mut bits);
    let total: u32 = bits.iter().flat_map(|b| b.iter()).map(|&b| b as u32).sum();
    assert_eq!(total, c.bitpool as u32);
    // Mono, SNR, the largest bitpool: 16 bits for every subband.
    let mono = config(Frequency::Hz44100, ChannelMode::Mono, 16, 8, Allocation::Snr, 128);
    allocate(&mono, &[[15; 8], [0; 8]], &mut bits);
    assert_eq!(bits[0], [16; 8]);
}

/// The encoder's frames, decoded, are close to what went in: at A2DP's
/// recommended high quality, a tone comes back clean.
#[test]
fn high_quality_frames_decode_to_what_went_in() {
    for f in [Frequency::Hz44100, Frequency::Hz48000] {
        let c = high_quality(f);
        let pcm = tone(1000.0, 12000.0, f.hz(), 2, 128 * 200);
        let frames = encode(c, &pcm);
        assert_eq!(frames.len(), 200 * c.frame_length());
        let decoded = decode(c, &frames);
        let ratio = snr(&pcm, &decoded, 2, delay(8));
        assert!(ratio > 40.0, "{f:?}: {ratio:.1} dB");
    }
}

/// Every configuration a sink may ask for codes and decodes: mono, dual
/// channel, stereo and joint stereo; every frequency, shape and allocation.
#[test]
fn every_configuration_round_trips() {
    for f in [Frequency::Hz16000, Frequency::Hz32000, Frequency::Hz44100, Frequency::Hz48000] {
        for mode in [ChannelMode::Mono, ChannelMode::DualChannel, ChannelMode::Stereo, ChannelMode::JointStereo] {
            for blocks in [4, 8, 12, 16] {
                for subbands in [4u8, 8] {
                    for allocation in [Allocation::Loudness, Allocation::Snr] {
                        let bitpool =
                            Config::max_bitpool(mode, subbands).min(if mode.channels() == 1 { 32 } else { 53 });
                        let c = config(f, mode, blocks, subbands, allocation, bitpool);
                        let frames_n = 6000 / c.samples() + 1;
                        // A tone at an eighth of the frequency, in a subband
                        // of its own.
                        let pcm = tone(f.hz() as f64 / 8.0 * 0.9, 9000.0, f.hz(), c.channels(), c.samples() * frames_n);
                        let decoded = decode(c, &encode(c, &pcm));
                        let ratio = snr(&pcm, &decoded, c.channels(), delay(subbands));
                        assert!(ratio > 18.0, "{c:?}: {ratio:.1} dB");
                    }
                }
            }
        }
    }
}

#[test]
fn silence_codes_to_silence_and_loud_audio_does_not_wrap() {
    let c = high_quality(Frequency::Hz48000);
    let decoded = decode(c, &encode(c, &vec![0i16; 128 * 2 * 20]));
    assert!(decoded.iter().all(|&s| s.abs() <= 2), "silence");
    // A square wave at full scale: the subbands' samples are as large as
    // they get.
    let square: Vec<i16> =
        (0..128 * 40).flat_map(|n| if (n / 24) % 2 == 0 { [32767i16, -32768] } else { [-32768, 32767] }).collect();
    let decoded = decode(c, &encode(c, &square));
    let ratio = snr(&square, &decoded, 2, delay(8));
    assert!(ratio > 15.0, "{ratio:.1} dB");
}

#[test]
fn a_lower_bitpool_takes_from_the_next_frame() {
    let mut c = high_quality(Frequency::Hz48000);
    let mut enc = Encoder::new(c).unwrap();
    let pcm = tone(440.0, 8000.0, 48_000, 2, 128);
    let mut frame = vec![0u8; c.frame_length()];
    assert_eq!(enc.encode(&pcm, &mut frame), Ok(c.frame_length()));
    enc.set_bitpool(33).unwrap();
    c.bitpool = 33;
    assert_eq!(enc.encode(&pcm, &mut frame), Ok(c.frame_length()));
    assert_eq!(Decoder::new().decode(&frame, &mut Vec::new()).unwrap().0, c);
    assert_eq!(enc.set_bitpool(1), Err(SbcError::BadBitpool));
    assert_eq!(enc.encode(&pcm[..10], &mut frame), Err(SbcError::ShortInput));
    assert_eq!(enc.encode(&pcm, &mut frame[..10]), Err(SbcError::ShortOutput));
}

#[test]
fn damaged_frames_are_refused() {
    let c = high_quality(Frequency::Hz48000);
    let frames = encode(c, &tone(440.0, 8000.0, 48_000, 2, 128));
    let mut dec = Decoder::new();
    let mut out = Vec::new();
    assert_eq!(dec.decode(&frames[..20], &mut out), Err(SbcError::Truncated));
    let mut bad = frames.clone();
    bad[0] = 0x9D;
    assert_eq!(dec.decode(&bad, &mut out), Err(SbcError::NotAFrame));
    // A scale factor changed: the CRC tells.
    let mut bad = frames.clone();
    bad[5] ^= 0x10;
    assert_eq!(dec.decode(&bad, &mut out), Err(SbcError::BadCrc));
    // A bitpool beyond what the mode allows.
    let mut bad = frames.clone();
    bad[2] = 0xFF;
    assert_eq!(dec.decode(&bad, &mut out), Err(SbcError::BadBitpool));
}

/// The signal of the frames libsbc encoded (`testdata/sbc/make.py`'s):
/// two tones and a little noise, 3840 samples of each channel.
fn reference_signal(rate: u32, channels: usize) -> Vec<i16> {
    let mut out = Vec::with_capacity(3840 * channels);
    let mut seed: u32 = 0x5EDA;
    for i in 0..3840 {
        for ch in 0..channels {
            seed = seed.wrapping_mul(1103515245).wrapping_add(12345) & 0x7FFF_FFFF;
            let noise = ((seed >> 16) & 0x1FF) as f64 - 256.0;
            let (low, high) = (440.0 * (1.0 + ch as f64 * 0.5), rate as f64 / 6.3);
            let t = i as f64 / rate as f64;
            let v = 9000.0 * libm::sin(2.0 * core::f64::consts::PI * low * t)
                + 4000.0 * libm::sin(2.0 * core::f64::consts::PI * high * t + ch as f64);
            out.push((v + noise) as i16);
        }
    }
    out
}

/// The frames of `testdata/sbc`, which BlueZ's libsbc 2.1 encoded from
/// [`reference_signal`]: by name, configuration, and the quality the
/// decoder gets out of them (dB, a little under what it measured).
const VECTORS: [(&str, Config, &[u8], f64); 10] = [
    (
        "48-joint-16x8-loudness-51",
        Config {
            frequency: Frequency::Hz48000,
            mode: ChannelMode::JointStereo,
            blocks: 16,
            subbands: 8,
            allocation: Allocation::Loudness,
            bitpool: 51,
        },
        include_bytes!("../../testdata/sbc/48-joint-16x8-loudness-51.sbc"),
        34.0,
    ),
    (
        "44-joint-16x8-loudness-53",
        Config {
            frequency: Frequency::Hz44100,
            mode: ChannelMode::JointStereo,
            blocks: 16,
            subbands: 8,
            allocation: Allocation::Loudness,
            bitpool: 53,
        },
        include_bytes!("../../testdata/sbc/44-joint-16x8-loudness-53.sbc"),
        34.0,
    ),
    (
        "48-stereo-16x8-snr-35",
        Config {
            frequency: Frequency::Hz48000,
            mode: ChannelMode::Stereo,
            blocks: 16,
            subbands: 8,
            allocation: Allocation::Snr,
            bitpool: 35,
        },
        include_bytes!("../../testdata/sbc/48-stereo-16x8-snr-35.sbc"),
        33.0,
    ),
    (
        "44-dual-16x8-loudness-32",
        Config {
            frequency: Frequency::Hz44100,
            mode: ChannelMode::DualChannel,
            blocks: 16,
            subbands: 8,
            allocation: Allocation::Loudness,
            bitpool: 32,
        },
        include_bytes!("../../testdata/sbc/44-dual-16x8-loudness-32.sbc"),
        39.0,
    ),
    (
        "32-mono-16x8-loudness-31",
        Config {
            frequency: Frequency::Hz32000,
            mode: ChannelMode::Mono,
            blocks: 16,
            subbands: 8,
            allocation: Allocation::Loudness,
            bitpool: 31,
        },
        include_bytes!("../../testdata/sbc/32-mono-16x8-loudness-31.sbc"),
        37.0,
    ),
    (
        "16-mono-8x4-snr-20",
        Config {
            frequency: Frequency::Hz16000,
            mode: ChannelMode::Mono,
            blocks: 8,
            subbands: 4,
            allocation: Allocation::Snr,
            bitpool: 20,
        },
        include_bytes!("../../testdata/sbc/16-mono-8x4-snr-20.sbc"),
        40.0,
    ),
    (
        "48-joint-12x4-loudness-30",
        Config {
            frequency: Frequency::Hz48000,
            mode: ChannelMode::JointStereo,
            blocks: 12,
            subbands: 4,
            allocation: Allocation::Loudness,
            bitpool: 30,
        },
        include_bytes!("../../testdata/sbc/48-joint-12x4-loudness-30.sbc"),
        32.0,
    ),
    (
        "44-stereo-4x4-snr-16",
        Config {
            frequency: Frequency::Hz44100,
            mode: ChannelMode::Stereo,
            blocks: 4,
            subbands: 4,
            allocation: Allocation::Snr,
            bitpool: 16,
        },
        include_bytes!("../../testdata/sbc/44-stereo-4x4-snr-16.sbc"),
        23.0,
    ),
    (
        "32-joint-8x8-snr-40",
        Config {
            frequency: Frequency::Hz32000,
            mode: ChannelMode::JointStereo,
            blocks: 8,
            subbands: 8,
            allocation: Allocation::Snr,
            bitpool: 40,
        },
        include_bytes!("../../testdata/sbc/32-joint-8x8-snr-40.sbc"),
        35.0,
    ),
    (
        "48-dual-4x8-loudness-20",
        Config {
            frequency: Frequency::Hz48000,
            mode: ChannelMode::DualChannel,
            blocks: 4,
            subbands: 8,
            allocation: Allocation::Loudness,
            bitpool: 20,
        },
        include_bytes!("../../testdata/sbc/48-dual-4x8-loudness-20.sbc"),
        32.0,
    ),
];

/// The decoder of these tests decodes what the reference library encodes,
/// so what it makes of this encoder's frames is what sinks make of them.
#[test]
fn frames_libsbc_encoded_decode_to_the_signal() {
    for (name, c, frames, at_least) in VECTORS {
        let original = reference_signal(c.frequency.hz(), c.channels());
        let decoded = decode(c, frames);
        assert_eq!(decoded.len(), original.len(), "{name}");
        let ratio = snr(&original, &decoded, c.channels(), delay(c.subbands));
        std::println!("{name}: {ratio:.1} dB");
        assert!(ratio >= at_least, "{name}: {ratio:.1} dB");
    }
}

/// This encoder's frames of the same signal, as libsbc decodes them, come
/// as close to it as libsbc's own (`make.py --check`).
#[test]
fn this_encoders_frames_are_as_good_as_libsbcs() {
    for (name, c, frames, _) in VECTORS {
        let original = reference_signal(c.frequency.hz(), c.channels());
        let ours = snr(&original, &decode(c, &encode(c, &original)), c.channels(), delay(c.subbands));
        let theirs = snr(&original, &decode(c, frames), c.channels(), delay(c.subbands));
        std::println!("{name}: ours {ours:.1} dB, libsbc's {theirs:.1} dB");
        assert!(ours >= theirs - 1.0, "{name}: ours {ours:.1} dB, libsbc's {theirs:.1} dB");
    }
}

/// Writes this encoder's frames of the reference signal into `$SBC_OUT`,
/// for `make.py --check`.
#[test]
#[ignore = "writes files for testdata/sbc/make.py --check"]
fn writes_frames_for_libsbc() {
    let dir = std::env::var("SBC_OUT").expect("SBC_OUT names the directory");
    for (name, c, _, _) in VECTORS {
        let frames = encode(c, &reference_signal(c.frequency.hz(), c.channels()));
        std::fs::write(std::format!("{dir}/{name}.sbc"), frames).unwrap();
    }
}
