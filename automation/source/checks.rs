// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What the automation scripts check, apart from the machine: screenshots
//! (alike, black), QEMU's recording of the sound output (its level, its
//! dropouts), and the agent's function results (JSON).

use std::path::Path;

use audio::wav::{SampleFormat, WavInfo};

use crate::script::Region;
use crate::util::{self, Result};

/// The screenshot at `path`, decoded.
fn picture(path: &Path) -> Result<image::Image> {
    let data = util::read(path)?;
    image::decode(&data).map_err(|e| format!("decoding {}: {e:?}", path.display()))
}

/// The pixels of `region` (fractions of the screen) in a picture of
/// `width` by `height`.
fn pixels(region: Region, width: u32, height: u32) -> impl Iterator<Item = (u32, u32)> {
    let (w, h) = (width as f64, height as f64);
    let x = (region[0] * w) as u32..((region[2] * w) as u32).min(width);
    let y = (region[1] * h) as u32..((region[3] * h) as u32).min(height);
    y.flat_map(move |y| x.clone().map(move |x| (x, y)))
}

/// Fails unless the screenshots `a` and `b` are alike, pixel for pixel, in
/// `region`.
pub fn same_pictures(a: &Path, b: &Path, region: Region) -> Result {
    let (first, second) = (picture(a)?, picture(b)?);
    if (first.width, first.height) != (second.width, second.height) {
        return Err(format!("{} and {} differ in size", a.display(), b.display()));
    }
    let mut differing = pixels(region, first.width, first.height)
        .filter(|&(x, y)| {
            let i = (y * first.width + x) as usize;
            first.pixels[i] != second.pixels[i]
        })
        .peekable();
    match differing.peek().copied() {
        None => Ok(()),
        Some((x, y)) => Err(format!(
            "{} and {} differ in {} pixels, the first at ({x}, {y})",
            a.display(),
            b.display(),
            differing.count()
        )),
    }
}

/// Fails unless screenshots `a` and `b` differ in `region` (as large as each
/// other).
pub fn different_pictures(a: &Path, b: &Path, region: Region) -> Result {
    let (first, second) = (picture(a)?, picture(b)?);
    if (first.width, first.height) != (second.width, second.height) {
        return Err(format!("{} and {} differ in size", a.display(), b.display()));
    }
    let differ = pixels(region, first.width, first.height).any(|(x, y)| {
        let i = (y * first.width + x) as usize;
        first.pixels[i] != second.pixels[i]
    });
    if differ { Ok(()) } else { Err(format!("{} and {} are alike", a.display(), b.display())) }
}

/// Fails unless the screenshot `p` is black in `region`.
pub fn black_picture(p: &Path, region: Region) -> Result {
    let picture = picture(p)?;
    let mut lit = pixels(region, picture.width, picture.height)
        .filter(|&(x, y)| picture.pixels[(y * picture.width + x) as usize] & 0xFF_FFFF != 0)
        .peekable();
    match lit.peek().copied() {
        None => Ok(()),
        Some((x, y)) => {
            Err(format!("{} is not black: {} pixels are lit, the first at ({x}, {y})", p.display(), lit.count()))
        }
    }
}

/// The samples of QEMU's recording of the sound output (`audio.wav`), 16-bit
/// PCM: the data, the channels and the rate. QEMU leaves the data chunk's
/// length at zero while it records; that means "to the end".
fn recorded_pcm(wav: &[u8]) -> Result<(&[u8], usize, u32)> {
    let info = WavInfo::parse(wav).map_err(|e| format!("audio.wav: {e}"))?;
    if info.format != SampleFormat::S16 {
        return Err("audio.wav is not 16-bit PCM".into());
    }
    if info.channels == 0 {
        return Err("audio.wav has no channels".into());
    }
    let data = wav.get(info.data_offset..info.data_offset + info.data_len).ok_or("audio.wav is cut short")?;
    Ok((data, info.channels as usize, info.rate))
}

/// The loudest sample of QEMU's recording of the sound output.
pub fn recorded_peak(wav: &[u8]) -> Result<u16> {
    let (pcm, ..) = recorded_pcm(wav)?;
    Ok(pcm.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b).unsigned_abs()).max().unwrap_or(0))
}

/// What QEMU's recording of the sound output holds from its frame `from`
/// on, as one channel (the mean of them all): the samples, the rate, and
/// how many frames the recording has by now.
pub fn recorded_from(wav: &[u8], from: usize) -> Result<(Vec<i16>, u32, usize)> {
    let (data, channels, rate) = recorded_pcm(wav)?;
    let frames = data.len() / (2 * channels);
    let sound = data
        .chunks_exact(2 * channels)
        .skip(from)
        .map(|frame| {
            let sum: i32 = frame.as_chunks::<2>().0.iter().map(|s| i16::from_le_bytes(*s) as i32).sum();
            (sum / channels as i32) as i16
        })
        .collect();
    Ok((sound, rate, frames))
}

/// `sound` at `rate` without the quiet before its first sound and after
/// its last, but for `margin_ms` of each; nothing if it holds no sound.
pub fn without_quiet_ends(sound: &[i16], rate: u32, margin_ms: u32) -> &[i16] {
    let loud = |s: &i16| s.unsigned_abs() > 64;
    let (Some(first), Some(last)) = (sound.iter().position(loud), sound.iter().rposition(loud)) else {
        return &[];
    };
    let margin = (rate as usize * margin_ms as usize) / 1000;
    &sound[first.saturating_sub(margin)..(last + 1 + margin).min(sound.len())]
}

/// The stretches of digital silence (every channel exactly zero) longer
/// than `limit_ms` in QEMU's recording of the sound output, between its
/// first and last sound: where (s) and how long (ms).
pub fn silent_gaps(wav: &[u8], limit_ms: f64) -> Result<Vec<(f64, f64)>> {
    let (data, channels, rate) = recorded_pcm(wav)?;
    let frames: Vec<&[u8]> = data.chunks_exact(2 * channels).collect();
    let silent = |f: &[u8]| f.iter().all(|&b| b == 0);
    let loud = |f: &[u8]| f.as_chunks::<2>().0.iter().any(|s| i16::from_le_bytes(*s).unsigned_abs() > 64);
    let (Some(first), Some(last)) = (frames.iter().position(|f| loud(f)), frames.iter().rposition(|f| loud(f))) else {
        return Ok(Vec::new());
    };
    let mut gaps = Vec::new();
    let mut run = 0usize;
    for (i, f) in frames.iter().enumerate().take(last + 1).skip(first) {
        if silent(f) {
            run += 1;
            continue;
        }
        let ms = run as f64 * 1000.0 / rate as f64;
        if ms > limit_ms {
            gaps.push(((i - run) as f64 / rate as f64, ms));
        }
        run = 0;
    }
    Ok(gaps)
}

/// Whether a function's result (JSON) has what a script expects of it: the
/// members it writes as JSON (`"page":"processes","shown":1`), all in one
/// object of the result and in any order (an object's members have none).
/// Values are compared as JSON's: numbers by value (`2` is `2.0`), objects
/// by the members given, arrays element by element; or else, the text
/// itself is looked for (a word, a key, the start of a value). The JSON
/// is the result's first line: the stand-in for a model's service adds
/// lines of its own after it (the pictures it was shown), which are
/// looked for as text.
pub fn result_has(result: &str, expected: &str) -> bool {
    use serde_json::{Map, Value};
    /// Whether `actual` is `expected`, as described above.
    fn matches(actual: &Value, expected: &Value) -> bool {
        match (actual, expected) {
            (Value::Object(a), Value::Object(e)) => has_all(a, e),
            (Value::Array(a), Value::Array(e)) => a.len() == e.len() && a.iter().zip(e).all(|(a, e)| matches(a, e)),
            (Value::Number(a), Value::Number(e)) => a.as_f64() == e.as_f64(),
            _ => actual == expected,
        }
    }
    fn has_all(object: &Map<String, Value>, members: &Map<String, Value>) -> bool {
        members.iter().all(|(k, v)| object.get(k).is_some_and(|x| matches(x, v)))
    }
    /// Whether `value`, or a value in it, is an object with `members`.
    fn holds(value: &Value, members: &Map<String, Value>) -> bool {
        match value {
            Value::Object(o) => has_all(o, members) || o.values().any(|v| holds(v, members)),
            Value::Array(a) => a.iter().any(|v| holds(v, members)),
            _ => false,
        }
    }
    let json = result.split_once('\n').map_or(result, |(first, _)| first);
    match (serde_json::from_str::<Map<String, Value>>(&format!("{{{expected}}}")), serde_json::from_str(json)) {
        (Ok(members), Ok(value)) => holds(&value, &members),
        _ => result.contains(expected),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(samples: &[i16], data_len: Option<u32>) -> Vec<u8> {
        let mut w = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        w.extend_from_slice(&16u32.to_le_bytes());
        // PCM, 2 channels, 1000 Hz, 4000 bytes/s, 4 bytes/frame, 16 bits.
        for v in [1u16, 2] {
            w.extend_from_slice(&v.to_le_bytes());
        }
        w.extend_from_slice(&1000u32.to_le_bytes());
        w.extend_from_slice(&4000u32.to_le_bytes());
        for v in [4u16, 16] {
            w.extend_from_slice(&v.to_le_bytes());
        }
        w.extend_from_slice(b"data");
        w.extend_from_slice(&data_len.unwrap_or(samples.len() as u32 * 2).to_le_bytes());
        for s in samples {
            w.extend_from_slice(&s.to_le_bytes());
        }
        w
    }

    #[test]
    fn results_are_compared_as_json() {
        let result =
            r#"{"ok":true,"result":{"items":8,"pictures":["a.jpg"],"showing":"~/Pictures","x":{"y":1,"z":2}}}"#;
        // Members in any order, in one object, at any depth.
        assert!(result_has(result, r#""showing":"~/Pictures","items":8"#));
        assert!(result_has(result, r#""items":8,"showing":"~/Pictures""#));
        assert!(result_has(result, r#""ok":true"#));
        assert!(result_has(result, r#""x":{"z":2}"#), "an object with the members given");
        assert!(result_has(result, r#""pictures":["a.jpg"]"#));
        assert!(!result_has(result, r#""showing":"~/Pictures","items":7"#));
        assert!(!result_has(result, r#""ok":true,"items":8"#), "members of different objects");
        assert!(!result_has(result, r#""pictures":[]"#));
        // Numbers by value; arrays element by element, of the same length.
        let numbers = r#"{"seconds":2.0,"size":20,"up_next":[{"artist":"A","title":"T"}]}"#;
        assert!(result_has(numbers, r#""seconds":2,"size":20.0"#));
        assert!(!result_has(numbers, r#""seconds":2.5"#));
        assert!(result_has(numbers, r#""up_next":[{"title":"T"}]"#));
        assert!(!result_has(numbers, r#""up_next":[{"title":"T"},{"title":"T"}]"#));
        // Anything else is looked for as text.
        assert!(result_has(result, r#""showing":"~/Pic"#));
        assert!(result_has(result, "Pictures"));
        assert!(result_has("written", "written"));
        // The JSON is the first line: what follows it is text.
        let shown = format!("{result}\n[shown: ~/a.jpg 6x4]");
        assert!(result_has(&shown, r#""items":8,"showing":"~/Pictures""#));
        assert!(result_has(&shown, "[shown: ~/a.jpg 6x4]"));
        assert!(!result_has(&shown, r#""items":7"#));
        assert!(!result_has(result, "nothing"));
    }

    #[test]
    fn silent_gaps_inside_the_sound() {
        // 1000 frames per second, stereo: silence, sound, a 30 ms
        // dropout, sound, a 10 ms one, sound, silence.
        let mut s = vec![0i16; 2 * 50];
        s.extend(std::iter::repeat_n(3000, 2 * 100));
        s.extend(std::iter::repeat_n(0, 2 * 30));
        s.extend(std::iter::repeat_n(-3000, 2 * 100));
        s.extend(std::iter::repeat_n(0, 2 * 10));
        s.extend(std::iter::repeat_n(2000, 2 * 100));
        s.extend(std::iter::repeat_n(0, 2 * 500));
        let gaps = silent_gaps(&wav(&s, None), 20.0).unwrap();
        assert_eq!(gaps, [(0.15, 30.0)]);
        // QEMU's header while recording: no data length.
        assert_eq!(silent_gaps(&wav(&s, Some(0)), 5.0).unwrap(), [(0.15, 30.0), (0.28, 10.0)]);
        assert!(silent_gaps(b"RIFF", 20.0).is_err());
        assert_eq!(recorded_peak(&wav(&s, None)), Ok(3000));
        assert_eq!(recorded_peak(&wav(&[0; 8], None)), Ok(0));
    }

    #[test]
    fn the_recording_is_read_from_a_frame_on_without_its_quiet_ends() {
        // 1000 frames per second, stereo: quiet, a sound, quiet, another,
        // quiet.
        let mut s = vec![0i16; 2 * 50];
        s.extend([1000, 3000].repeat(100));
        s.extend(std::iter::repeat_n(0, 2 * 200));
        s.extend([-500, -700].repeat(60));
        s.extend(std::iter::repeat_n(0, 2 * 40));
        // QEMU's header while recording: no data length.
        let (all, rate, frames) = recorded_from(&wav(&s, Some(0)), 0).unwrap();
        assert_eq!((all.len(), rate, frames), (450, 1000, 450));
        // The channels' mean.
        assert_eq!((all[49], all[50], all[149], all[150], all[350]), (0, 2000, 2000, 0, -600));
        // From a frame on: the second sound alone.
        let (later, _, frames) = recorded_from(&wav(&s, Some(0)), 150).unwrap();
        assert_eq!((later.len(), frames), (300, 450));
        assert_eq!(without_quiet_ends(&later, rate, 10), &later[190..270]);
        assert_eq!(without_quiet_ends(&later, rate, 10).iter().filter(|s| **s == -600).count(), 60);
        // No more of the margin than there is.
        assert_eq!(without_quiet_ends(&all, rate, 1000).len(), 450);
        assert_eq!(without_quiet_ends(&all[150..350], rate, 10), &[] as &[i16]);
        assert_eq!(recorded_from(&wav(&s, Some(0)), 9000).unwrap().0, Vec::<i16>::new());
        assert!(recorded_from(b"RIFF", 0).is_err());
    }

    #[test]
    fn pictures_are_compared_in_their_regions() {
        let dir = std::env::temp_dir().join(format!("automation-checks-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let save = |name: &str, pixels: Vec<u32>| {
            let image = image::Image::from_pixels(4, 2, pixels).unwrap();
            let path = dir.join(name);
            std::fs::write(&path, image::encode_png(&image).unwrap()).unwrap();
            path
        };
        let black = 0xFF00_0000;
        let a = save("a.png", vec![black; 8]);
        let mut lit = vec![black; 8];
        lit[3] = 0xFFFF_FFFF;
        let b = save("b.png", lit);
        assert_eq!(same_pictures(&a, &a, crate::script::SCREEN), Ok(()));
        assert!(
            same_pictures(&a, &b, crate::script::SCREEN).is_err_and(|e| e.contains("1 pixels, the first at (3, 0)"))
        );
        // The lit pixel is in the right half of the top row.
        assert_eq!(same_pictures(&a, &b, [0.0, 0.0, 0.5, 1.0]), Ok(()));
        assert_eq!(different_pictures(&a, &b, crate::script::SCREEN), Ok(()));
        assert!(different_pictures(&a, &b, [0.0, 0.0, 0.5, 1.0]).is_err_and(|e| e.contains("are alike")));
        assert!(different_pictures(&a, &a, crate::script::SCREEN).is_err());
        assert_eq!(black_picture(&a, crate::script::SCREEN), Ok(()));
        assert!(black_picture(&b, crate::script::SCREEN).is_err());
        assert_eq!(black_picture(&b, [0.0, 0.5, 1.0, 1.0]), Ok(()));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
