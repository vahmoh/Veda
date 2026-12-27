// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! What a source holds, as the protocol says it ([`MediaInfo`]): built
//! from the shim's descriptions, kept to the protocol's limits, with times
//! from the start of the source.

use alloc::vec::Vec;

use proto::media::{
    self, AudioStream, Chapter, Colour, MAX_AUDIO_STREAMS, MAX_CHAPTERS, MAX_DURATION_US, MAX_LANGUAGE, MAX_NAME,
    MAX_SIDE, MAX_TEXT, MAX_VIDEO_STREAMS, MediaInfo, Rational, VideoStream, bounded,
};

use crate::ffi::{self, KIND_AUDIO, KIND_SUBTITLE, KIND_VIDEO, NO_TIME};

/// H.273's PQ and HLG transfers: high dynamic range.
const TRANSFER_PQ: u32 = 16;
const TRANSFER_HLG: u32 = 18;

/// A stream the source holds, as described.
pub fn video_stream(s: &ffi::Stream) -> VideoStream {
    VideoStream {
        index: s.index,
        codec: bounded(&ffi::text(&s.codec), MAX_NAME),
        width: s.width.min(MAX_SIDE),
        height: s.height.min(MAX_SIDE),
        sample_aspect: Rational::new(s.sar_num, s.sar_den),
        rotation: if matches!(s.rotation, 90 | 180 | 270) { s.rotation } else { 0 },
        mirrored: s.mirrored != 0,
        frame_rate: Rational::new(s.fps_num, s.fps_den),
        bit_depth: s.bit_depth.min(16) as u8,
        colour: Colour {
            primaries: s.primaries.min(255) as u8,
            transfer: s.transfer.min(255) as u8,
            matrix: s.matrix.min(255) as u8,
            full_range: s.full_range != 0,
        },
        hdr: s.transfer == TRANSFER_PQ || s.transfer == TRANSFER_HLG,
        decodable: s.decodable != 0,
        default: s.is_default != 0,
        language: bounded(&ffi::text(&s.language), MAX_LANGUAGE),
        title: bounded(&ffi::text(&s.title), MAX_TEXT),
    }
}

pub fn audio_stream(s: &ffi::Stream) -> AudioStream {
    AudioStream {
        index: s.index,
        codec: bounded(&ffi::text(&s.codec), MAX_NAME),
        rate: s.rate,
        channels: s.channels,
        decodable: s.decodable != 0,
        default: s.is_default != 0,
        language: bounded(&ffi::text(&s.language), MAX_LANGUAGE),
        title: bounded(&ffi::text(&s.title), MAX_TEXT),
    }
}

/// The whole description: the source's `info`, its `streams` and its
/// `chapters` (start in the source's own times, title), with the streams
/// chosen to show.
pub fn media_info(
    info: &ffi::Info,
    streams: &[ffi::Stream],
    chapters: &[(i64, Vec<u8>)],
    video: Option<u32>,
    audio: Option<u32>,
) -> MediaInfo {
    let start = if info.start_us == NO_TIME { 0 } else { info.start_us };
    let video_streams: Vec<VideoStream> = streams
        .iter()
        .filter(|s| s.kind == KIND_VIDEO && s.cover == 0)
        .take(MAX_VIDEO_STREAMS)
        .map(video_stream)
        .collect();
    let audio_streams: Vec<AudioStream> =
        streams.iter().filter(|s| s.kind == KIND_AUDIO).take(MAX_AUDIO_STREAMS).map(audio_stream).collect();
    let chapters = chapters
        .iter()
        .take(MAX_CHAPTERS)
        .map(|(at, title)| Chapter {
            start_us: at.saturating_sub(start).clamp(0, MAX_DURATION_US),
            title: bounded(&ffi::text(title), MAX_TEXT),
        })
        .collect();
    // Only streams that are listed can be the ones shown.
    let video = video.filter(|i| video_streams.iter().any(|v| v.index == *i));
    let audio = audio.filter(|i| audio_streams.iter().any(|a| a.index == *i));
    MediaInfo {
        container: bounded(&ffi::text(&info.container), MAX_NAME),
        // A length beyond the protocol's (a damaged file) is not known.
        duration_us: (0..=MAX_DURATION_US).contains(&info.duration_us).then_some(info.duration_us),
        seekable: info.seekable != 0,
        bit_rate: info.bit_rate,
        title: bounded(&ffi::text(&info.title), MAX_TEXT),
        artist: bounded(&ffi::text(&info.artist), MAX_TEXT),
        video: video_streams,
        audio: audio_streams,
        subtitles: streams.iter().filter(|s| s.kind == KIND_SUBTITLE).count() as u32,
        chapters,
        selected_video: video,
        selected_audio: audio,
    }
}

/// A stream index from the shim (`< 0`: none).
pub fn index(i: i32) -> Option<u32> {
    (i >= 0).then_some(i as u32)
}

/// Whether `info` is something a player can show: some decodable stream.
pub fn playable(info: &MediaInfo) -> Result<(), media::MediaError> {
    if info.selected_video.is_none() && info.selected_audio.is_none() {
        let listed = !info.video.is_empty() || !info.audio.is_empty();
        return Err(if listed { media::MediaError::Unsupported } else { media::MediaError::Corrupt });
    }
    Ok(())
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/media-decoder/info/tests.rs"]
mod tests;
