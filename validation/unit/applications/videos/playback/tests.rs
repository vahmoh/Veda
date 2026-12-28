// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Tests of `videos::playback`.

use super::*;
use alloc::vec;
use proto::media::{AudioStream, Colour, Rational, VideoStream};

const MS: u64 = 1_000_000;

fn info(video: bool, sound: bool, seekable: bool) -> Arc<MediaInfo> {
    let v = VideoStream {
        index: 0,
        codec: "av1".into(),
        width: 640,
        height: 360,
        sample_aspect: Rational::new(1, 1),
        rotation: 0,
        mirrored: false,
        frame_rate: Rational::new(25, 1),
        bit_depth: 8,
        colour: Colour::default(),
        hdr: false,
        decodable: true,
        default: true,
        language: String::new(),
        title: String::new(),
    };
    let a = AudioStream {
        index: 1,
        codec: "flac".into(),
        rate: 48_000,
        channels: 2,
        decodable: true,
        default: true,
        language: String::new(),
        title: String::new(),
    };
    Arc::new(MediaInfo {
        container: "matroska".into(),
        duration_us: Some(20_000_000),
        seekable,
        bit_rate: 0,
        title: "Test".into(),
        artist: String::new(),
        video: vec![v],
        audio: vec![a],
        subtitles: 0,
        chapters: Vec::new(),
        selected_video: video.then_some(0),
        selected_audio: sound.then_some(1),
    })
}

fn picture(generation: u32, pts_us: i64) -> SlotMeta {
    SlotMeta { generation, seq: 1, pts_us, duration_us: 40_000, width: 64, height: 36, flags: 0 }
}

fn sound(generation: u32, queued_us: i64) -> SoundState {
    SoundState {
        available: true,
        rate: 48_000,
        attached: true,
        generation,
        clock: Clock::still(0, generation),
        heard: false,
        queued_us,
        ended: None,
        broken: false,
    }
}

/// A playback opened (generation 7) whose first picture is up.
fn opened(video: bool, sound_too: bool) -> (Playback, EngineState) {
    let mut p = Playback::new("clip", "clip.mkv", 0);
    let st = EngineState {
        phase: EnginePhase::Ready,
        info: Some(info(video, sound_too, true)),
        generation: 7,
        open_ms: 30,
        ..EngineState::default()
    };
    p.see_sound(sound(7, 0));
    p.sync(&st, MS);
    (p, st)
}

fn engine_asks(p: &mut Playback) -> Vec<Ask> {
    p.take_effects()
        .into_iter()
        .filter_map(|e| match e {
            Effect::Engine(a) => Some(a),
            _ => None,
        })
        .collect()
}

fn logs(effects: &[Effect]) -> Vec<String> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::Log(l) => Some(l.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn it_opens_and_plays_once_some_sound_is_queued() {
    let (mut p, _) = opened(true, true);
    assert_eq!(p.phase(), &Phase::Seeking);
    assert_eq!(p.generation(), 7);
    p.see_pictures(Pictures { shown: Some(picture(7, 0)), pool: true, ..Pictures::default() });
    p.advance(2 * MS);
    assert_eq!(p.phase(), &Phase::Seeking, "no sound queued yet");
    p.see_sound(sound(7, 150_000));
    p.advance(3 * MS);
    assert_eq!(p.phase(), &Phase::Playing);
    let effects = p.take_effects();
    assert!(logs(&effects)[0].starts_with("playing Test (640x360 AV1 25 fps, FLAC 48000 Hz, 0:20)"));
    assert!(logs(&effects).contains(&String::from("first frame in 2 ms (open 30 ms)")));
    assert!(effects.contains(&Effect::Engine(Ask::Play)) && effects.contains(&Effect::Sound(SoundAsk::Play)));
    // The picture waits for the sound to be heard, at most a moment.
    assert!(!p.clock(4 * MS).running);
    assert_eq!(p.wake_at(4 * MS), Some(3 * MS + SOUND_WAIT_NS));
    p.follow_sound(3 * MS + SOUND_WAIT_NS);
    assert!(p.clock(3 * MS + SOUND_WAIT_NS).running, "not heard in time: it goes by itself");
}

#[test]
fn the_preroll_counts_only_the_sound_of_the_new_position() {
    let (mut p, mut st) = opened(true, true);
    p.see_pictures(Pictures { shown: Some(picture(7, 0)), pool: true, ..Pictures::default() });
    p.see_sound(sound(7, 200_000));
    p.advance(2 * MS);
    assert_eq!(p.phase(), &Phase::Playing);
    // A seek: the engine carries it out as generation 8.
    p.seek_to(15_000_000, SeekMode::Exact, 10 * MS);
    let Some(Ask::Seek { id, .. }) = engine_asks(&mut p).into_iter().find(|a| matches!(a, Ask::Seek { .. })) else {
        panic!("no seek asked")
    };
    assert!(!p.takes_pictures(), "no pictures while the seek is under way");
    st.generation = 8;
    st.seeked = id;
    p.sync(&st, 11 * MS);
    assert!(p.takes_pictures() && p.generation() == 8);
    p.see_pictures(Pictures { shown: Some(picture(8, 15_000_000)), pool: true, ..Pictures::default() });
    // The audio thread still has the old position's sound queued (it
    // has not taken the new generation yet): that is not the new one's.
    p.see_sound(sound(7, 5_000_000));
    p.advance(12 * MS);
    assert_eq!(p.phase(), &Phase::Seeking);
    p.see_sound(sound(8, 30_000));
    p.advance(13 * MS);
    assert_eq!(p.phase(), &Phase::Seeking, "too little of it");
    p.see_sound(sound(8, 130_000));
    p.advance(14 * MS);
    assert_eq!(p.phase(), &Phase::Playing);
}

#[test]
fn play_or_pause_during_a_seek_is_said_at_once_and_done_after_it() {
    let (mut p, mut st) = opened(true, true);
    p.see_pictures(Pictures { shown: Some(picture(7, 3_000_000)), pool: true, ..Pictures::default() });
    p.see_sound(sound(7, 200_000));
    p.advance(2 * MS);
    p.pause(3 * MS);
    p.take_effects();
    // Paused, back to the start, and the space bar before the decoder is
    // there (a new frame pool can hold it up).
    p.seek_to(0, SeekMode::Exact, 10 * MS);
    p.toggle(11 * MS);
    assert!(p.playing(), "the button shows pause");
    let effects = p.take_effects();
    assert_eq!(logs(&effects), ["seek to 0:00", "resumed at 0:00"]);
    assert!(!effects.contains(&Effect::Engine(Ask::Play)), "nothing plays before the seek is done");
    p.play(12 * MS);
    assert_eq!(p.take_effects(), [], "already to play: nothing to say");
    // The seek done (generation 8), its picture up and some sound queued.
    st.generation = 8;
    st.seeked = p.seeks();
    p.sync(&st, 170 * MS);
    p.see_pictures(Pictures { shown: Some(picture(8, 0)), pool: true, ..Pictures::default() });
    p.see_sound(sound(8, 200_000));
    p.advance(173 * MS);
    assert_eq!(p.phase(), &Phase::Playing);
    let effects = p.take_effects();
    assert_eq!(logs(&effects), ["seek done in 163 ms"]);
    assert!(effects.contains(&Effect::Engine(Ask::Play)) && effects.contains(&Effect::Sound(SoundAsk::Play)));
    // Playing, five seconds on, and the space bar again before the decoder
    // is there: it stays paused there.
    p.seek_to(5_000_000, SeekMode::Exact, 200 * MS);
    p.toggle(201 * MS);
    assert!(!p.playing());
    assert_eq!(logs(&p.take_effects()), ["seek to 0:05", "paused at 0:05"]);
    p.pause(202 * MS);
    assert_eq!(p.take_effects(), [], "already to pause: nothing to say");
    st.generation = 9;
    st.seeked = p.seeks();
    p.sync(&st, 250 * MS);
    p.see_pictures(Pictures { shown: Some(picture(9, 5_000_000)), pool: true, ..Pictures::default() });
    p.advance(251 * MS);
    assert_eq!(p.phase(), &Phase::Paused);
    assert_eq!(p.position_us(251 * MS), 5_000_000);
    assert!(engine_asks(&mut p).contains(&Ask::Pause));
}

#[test]
fn a_seek_the_decoder_refuses_goes_on_from_where_it_was() {
    let (mut p, mut st) = opened(true, false);
    p.see_pictures(Pictures { shown: Some(picture(7, 2_000_000)), pool: true, ..Pictures::default() });
    p.advance(2 * MS);
    assert_eq!(p.phase(), &Phase::Playing);
    p.take_effects();
    p.seek_to(15_000_000, SeekMode::Exact, 10 * MS);
    assert_eq!(p.phase(), &Phase::Seeking);
    st.seeked = p.seeks();
    st.seek_failed = true;
    p.sync(&st, 11 * MS);
    assert_eq!(p.phase(), &Phase::Playing, "not left waiting");
    assert_eq!(p.generation(), 7);
    assert_eq!(p.position_us(11 * MS), 2_000_000);
    let effects = p.take_effects();
    assert!(logs(&effects).contains(&String::from("cannot go to 0:15")));
    assert!(effects.contains(&Effect::Engine(Ask::Play)));
    // Paused, it stays paused.
    p.pause(12 * MS);
    p.seek_to(5_000_000, SeekMode::Exact, 13 * MS);
    st.seeked = p.seeks();
    p.sync(&st, 14 * MS);
    assert_eq!(p.phase(), &Phase::Paused);
}

#[test]
fn a_seek_racing_a_restart_waits_for_its_own_generation() {
    let (mut p, mut st) = opened(true, false);
    p.see_pictures(Pictures { shown: Some(picture(7, 1_000_000)), pool: true, ..Pictures::default() });
    p.advance(2 * MS);
    p.seek_to(9_000_000, SeekMode::Exact, 10 * MS);
    // The decoder died meanwhile: the engine restarted it at the picture
    // shown (generation 8), then carried out the seek (generation 9).
    st.restarts = 1;
    st.generation = 8;
    p.sync(&st, 11 * MS);
    assert_eq!(p.phase(), &Phase::Seeking);
    assert_eq!(p.generation(), 7, "the restart's generation is not the seek's");
    assert!(!p.takes_pictures());
    assert_eq!(p.position_us(11 * MS), 9_000_000, "it still goes where it was asked");
    st.generation = 9;
    st.seeked = p.seeks();
    p.sync(&st, 12 * MS);
    assert_eq!(p.generation(), 9);
    p.see_pictures(Pictures { shown: Some(picture(9, 9_000_000)), pool: true, ..Pictures::default() });
    p.advance(13 * MS);
    assert_eq!(p.phase(), &Phase::Playing);
    assert_eq!(p.position_us(13 * MS), 9_000_000);
}

#[test]
fn a_restart_takes_the_new_generation() {
    let (mut p, mut st) = opened(true, false);
    p.see_pictures(Pictures { shown: Some(picture(7, 3_000_000)), pool: true, ..Pictures::default() });
    p.advance(2 * MS);
    st.phase = EnginePhase::Restarting;
    st.restarts = 1;
    p.sync(&st, 5 * MS);
    assert_eq!(p.phase(), &Phase::Restarting);
    assert_eq!(p.position_us(5 * MS), 3_000_000);
    st.phase = EnginePhase::Ready;
    st.generation = 8;
    p.sync(&st, 6 * MS);
    assert_eq!((p.phase(), p.generation()), (&Phase::Seeking, 8));
    // The same state again changes nothing.
    p.take_effects();
    p.sync(&st, 7 * MS);
    assert_eq!(p.take_effects(), []);
}

#[test]
fn no_picture_coming_is_not_waited_for() {
    // The decoder ended the generation without a picture.
    let (mut p, _) = opened(true, false);
    p.see_pictures(Pictures { shown: None, pool: true, ended: Some(7), resizing: false });
    p.advance(2 * MS);
    assert_eq!(p.phase(), &Phase::Ended, "playing, then at the end");
    // Or made none for long.
    let (mut p, _) = opened(true, false);
    p.see_pictures(Pictures { shown: None, pool: true, ..Pictures::default() });
    p.advance(PATIENCE_NS);
    assert_eq!(p.phase(), &Phase::Seeking);
    p.advance(2 * MS + PATIENCE_NS);
    assert_eq!(p.phase(), &Phase::Playing);
    assert!(logs(&p.take_effects()).contains(&String::from("no picture at 0:00: going on without it")));
}

#[test]
fn a_source_that_cannot_seek_is_not_sought() {
    let mut p = Playback::new("clip", "clip.mkv", 0);
    let st = EngineState {
        phase: EnginePhase::Ready,
        info: Some(info(true, false, false)),
        generation: 3,
        ..EngineState::default()
    };
    p.sync(&st, MS);
    p.see_pictures(Pictures { shown: Some(picture(3, 0)), pool: true, ..Pictures::default() });
    p.advance(2 * MS);
    p.take_effects();
    p.seek_to(5_000_000, SeekMode::Exact, 3 * MS);
    p.seek_by(-1_000_000, 3 * MS);
    p.scrub(9_000_000, 3 * MS);
    assert_eq!(p.take_effects(), []);
    assert_eq!(p.phase(), &Phase::Playing);
    // At its end, playing again opens it again.
    p.see_pictures(Pictures { shown: Some(picture(3, 0)), pool: true, ended: Some(3), resizing: false });
    p.advance(100 * MS);
    assert_eq!(p.phase(), &Phase::Ended);
    p.take_effects();
    p.play(101 * MS);
    assert_eq!(p.take_effects(), [Effect::Reopen]);
}

#[test]
fn sound_ends_the_video_unless_it_is_lost() {
    let (mut p, _) = opened(false, true);
    p.see_sound(sound(7, 200_000));
    p.advance(2 * MS);
    assert_eq!(p.phase(), &Phase::Playing);
    p.advance(3 * MS);
    assert_eq!(p.phase(), &Phase::Playing, "the sound has not ended");
    // The audio service went away: the video does not wait for its sound.
    p.see_sound(SoundState { available: false, ..sound(7, 0) });
    p.advance(4 * MS);
    assert_eq!(p.phase(), &Phase::Ended);
}

#[test]
fn hiding_skips_pictures_and_showing_seeks() {
    let (mut p, _) = opened(true, false);
    p.see_pictures(Pictures { shown: Some(picture(7, 0)), pool: true, ..Pictures::default() });
    p.advance(2 * MS);
    p.take_effects();
    p.set_hidden(true, 3 * MS);
    assert_eq!(engine_asks(&mut p), [Ask::Skip(SkipLevel::Hidden)]);
    assert_eq!(p.wake_at(3 * MS), Some(3 * MS + HIDDEN_NS));
    p.set_hidden(false, 4 * MS);
    let asks = engine_asks(&mut p);
    assert_eq!(asks[0], Ask::Skip(SkipLevel::Nothing));
    assert!(matches!(asks[1], Ask::Seek { mode: SeekMode::Exact, .. }));
}

#[test]
fn hostile_times_do_not_overflow() {
    let (mut p, _) = opened(true, false);
    p.see_pictures(Pictures {
        shown: Some(SlotMeta { pts_us: i64::MAX, duration_us: i64::MAX, ..picture(7, 0) }),
        pool: true,
        ended: Some(7),
        resizing: false,
    });
    p.advance(2 * MS);
    p.seek_by(i64::MAX, 3 * MS);
    p.seek_by(i64::MIN, 3 * MS);
    p.count_presented(i64::MIN, u64::MAX, 4 * MS);
    p.count_decoder_late(u64::MAX);
    p.count_decoder_late(0);
    assert!(p.position_us(u64::MAX) <= 20_000_000);
}

#[test]
fn generations_wrap() {
    assert!(is_newer(8, 7) && !is_newer(7, 8) && !is_newer(7, 7));
    assert!(is_newer(0, u32::MAX) && is_newer(5, u32::MAX - 5));
}
