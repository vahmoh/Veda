// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! A2DP's tests: SBC's codec information, the configuration chosen and
//! checked, media packets, and the source's signalling against a sink that
//! the tests play, as the initiator and as the acceptor, with rejections,
//! races, silence and a stream's audio decoded at the sink.

use alloc::vec;
use alloc::vec::Vec;

use super::*;
use crate::avdtp::{Capability, Endpoint, Message, MessageType, Reassembler, category, codec, error, media, signal};
use crate::sbc::{Allocation, ChannelMode, Encoder, Frequency};

fn full() -> SbcCapabilities {
    SbcCapabilities {
        frequencies: 0xF,
        modes: 0xF,
        blocks: 0xF,
        subbands: 0x3,
        allocations: 0x3,
        min_bitpool: 2,
        max_bitpool: 250,
    }
}

#[test]
fn a_full_sink_gets_high_quality_at_48_khz() {
    let c = SbcConfiguration::choose(&full()).unwrap();
    assert_eq!(
        (c.frequency, c.mode, c.blocks, c.subbands, c.allocation),
        (Frequency::Hz48000, ChannelMode::JointStereo, 16, 8, Allocation::Loudness)
    );
    assert_eq!((c.min_bitpool, c.max_bitpool, c.bitpool()), (2, 53, 51));
    assert_eq!(c.config(c.bitpool()).bitrate(), 345_000);
    // Its encoding names one value of each field.
    assert_eq!(c.encode(), [0x11, 0x15, 2, 53]);
    assert_eq!(SbcConfiguration::from_info(&c.encode()), Ok(c));
}

#[test]
fn a_sink_is_given_what_it_takes() {
    // 44.1 kHz stereo only, eight blocks of four subbands, SNR, bitpools 10
    // to 35.
    let sink = SbcCapabilities {
        frequencies: 0b0010,
        modes: 0b0010,
        blocks: 0b0100,
        subbands: 0b10,
        allocations: 0b10,
        min_bitpool: 10,
        max_bitpool: 35,
    };
    let c = SbcConfiguration::choose(&sink).unwrap();
    assert_eq!(
        (c.frequency, c.mode, c.blocks, c.subbands, c.allocation, c.bitpool()),
        (Frequency::Hz44100, ChannelMode::Stereo, 8, 4, Allocation::Snr, 35)
    );
    // Nothing in common, or a range that is none.
    assert_eq!(SbcConfiguration::choose(&SbcCapabilities { frequencies: 0, ..full() }), None);
    assert_eq!(SbcConfiguration::choose(&SbcCapabilities { min_bitpool: 60, max_bitpool: 40, ..full() }), None);
    // A mono sink: its high quality bitpool.
    let mono = SbcCapabilities { modes: 0b1000, ..full() };
    assert_eq!(SbcConfiguration::choose(&mono).unwrap().bitpool(), 29);
}

#[test]
fn configurations_a_sink_asks_for_are_checked() {
    let good = SbcConfiguration::choose(&full()).unwrap().encode();
    let with = |i: usize, v: u8| {
        let mut b = good;
        b[i] = v;
        b
    };
    assert_eq!(SbcConfiguration::from_info(&with(0, 0x31)), Err(error_a2dp::INVALID_SAMPLING_FREQUENCY));
    assert_eq!(SbcConfiguration::from_info(&with(0, 0x13)), Err(error_a2dp::INVALID_CHANNEL_MODE));
    assert_eq!(SbcConfiguration::from_info(&with(1, 0x35)), Err(error_a2dp::INVALID_BLOCK_LENGTH));
    assert_eq!(SbcConfiguration::from_info(&with(1, 0x1D)), Err(error_a2dp::INVALID_SUBBANDS));
    assert_eq!(SbcConfiguration::from_info(&with(1, 0x17)), Err(error_a2dp::INVALID_ALLOCATION_METHOD));
    assert_eq!(SbcConfiguration::from_info(&with(2, 1)), Err(error_a2dp::INVALID_MINIMUM_BITPOOL_VALUE));
    assert_eq!(SbcConfiguration::from_info(&with(3, 1)), Err(error_a2dp::INVALID_MAXIMUM_BITPOOL_VALUE));
    assert_eq!(SbcConfiguration::from_info(&good[..3]), Err(error::BAD_PAYLOAD_FORMAT));
}

use super::error as error_a2dp;

#[test]
fn media_packets_carry_whole_frames_behind_rtp() {
    let mut p = MediaPackets::new(895);
    assert_eq!(p.frames_per_packet(115), 7);
    assert_eq!(p.frames_per_packet(1000), 0);
    assert_eq!(MediaPackets::new(4000).frames_per_packet(10), MAX_FRAMES);
    let frames = vec![0x9C; 115 * 7];
    let a = p.packet(&frames, 7, 128);
    assert_eq!(a.len(), HEADERS + frames.len());
    assert_eq!(&a[..13], &[0x80, 96, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1, 7]);
    p.skip(256);
    let b = p.packet(&frames[..115], 1, 128);
    // The next sequence number; the timestamp past the frames and the gap.
    assert_eq!(&b[2..8], &[0, 2, 0, 0, 0x04, 0x80]);
}

// ---------------------------------------------------------------------------
// Signalling against a sink the tests play.

/// What the source asks the service to do, its packets parsed.
#[derive(Debug, PartialEq)]
enum Did {
    Sent(Message),
    Other(Event),
}

fn drain(s: &mut Source) -> Vec<Did> {
    let mut r = Reassembler::default();
    let mut out = Vec::new();
    while let Some(e) = s.next_event() {
        out.push(match e {
            Event::Send(p) => Did::Sent(r.push(&p).unwrap().unwrap()),
            other => Did::Other(other),
        });
    }
    out
}

/// The one packet the source sent.
fn sent(s: &mut Source) -> Message {
    match drain(s).as_slice() {
        [Did::Sent(m)] => m.clone(),
        other => panic!("expected one packet, got {other:?}"),
    }
}

fn answer(m: &Message, kind: MessageType, payload: Vec<u8>) -> Vec<u8> {
    Message { label: m.label, kind, signal: m.signal, payload }.encode()
}

fn sink_caps(delay: bool) -> Vec<u8> {
    let mut caps = vec![Capability::media_transport(), Capability::audio_codec(codec::SBC, &full().encode())];
    if delay {
        caps.push(Capability::delay_reporting());
    }
    Capability::encode_list(&caps)
}

/// Brings `s` to a configured, open stream with the sink's endpoint 2,
/// this side the initiator; returns the time.
fn open_as_initiator(s: &mut Source) -> u64 {
    let mut now = 1000;
    s.connect(now);
    let m = sent(s);
    assert_eq!((m.kind, m.signal, m.payload.len()), (MessageType::Command, signal::DISCOVER, 0));
    let busy = Endpoint { seid: 1, in_use: true, media: media::AUDIO, sink: true };
    let free = Endpoint { seid: 2, in_use: false, media: media::AUDIO, sink: true };
    let source = Endpoint { seid: 3, in_use: false, media: media::AUDIO, sink: false };
    let list = [busy.encode(), free.encode(), source.encode()].concat();
    now += 10;
    s.receive(&answer(&m, MessageType::Accept, list), now);
    let m = sent(s);
    assert_eq!((m.signal, m.payload.as_slice()), (signal::GET_CAPABILITIES, &[2 << 2][..]));
    s.receive(&answer(&m, MessageType::Accept, sink_caps(true)), now);
    let m = sent(s);
    assert_eq!(m.signal, signal::SET_CONFIGURATION);
    assert_eq!(&m.payload[..2], &[2 << 2, LOCAL_SEID << 2]);
    // Asked with the older command, the delay reporting it lists is not
    // AVDTP 1.3's: not configured.
    let caps = Capability::parse_list(&m.payload[2..]).unwrap();
    assert_eq!(caps.len(), 2);
    assert_eq!(caps[1].codec(), Some((media::AUDIO, codec::SBC, &[0x11, 0x15, 2, 53][..])));
    s.receive(&answer(&m, MessageType::Accept, vec![]), now);
    let did = drain(s);
    assert!(matches!(&did[0], Did::Other(Event::Configured(st)) if st.remote_seid == 2 && !st.delay_reporting));
    let Did::Sent(open) = &did[1] else { panic!("{did:?}") };
    assert_eq!(open.signal, signal::OPEN);
    s.receive(&answer(open, MessageType::Accept, vec![]), now);
    assert_eq!(drain(s), [Did::Other(Event::OpenTransport)]);
    assert_eq!(s.state(), State::Opening);
    s.transport_opened(now);
    assert_eq!(s.state(), State::Open);
    assert!(drain(s).is_empty(), "nothing starts before there is audio");
    now
}

#[test]
fn the_source_sets_up_starts_suspends_and_closes_a_stream() {
    let mut s = Source::new(None);
    let now = open_as_initiator(&mut s);
    s.start(now);
    let m = sent(&mut s);
    assert_eq!((m.signal, m.payload.as_slice()), (signal::START, &[2 << 2][..]));
    s.receive(&answer(&m, MessageType::Accept, vec![]), now);
    assert_eq!(drain(&mut s), [Did::Other(Event::Streaming(true))]);
    s.suspend(now);
    let m = sent(&mut s);
    assert_eq!(m.signal, signal::SUSPEND);
    s.receive(&answer(&m, MessageType::Accept, vec![]), now);
    assert_eq!(drain(&mut s), [Did::Other(Event::Streaming(false))]);
    s.close(now);
    let m = sent(&mut s);
    assert_eq!(m.signal, signal::CLOSE);
    s.receive(&answer(&m, MessageType::Accept, vec![]), now);
    assert_eq!(drain(&mut s), [Did::Other(Event::Closed)]);
    assert_eq!(s.state(), State::Idle);
}

#[test]
fn a_sink_of_avdtp_1_3_is_asked_for_all_its_capabilities() {
    let mut s = Source::new(Some(0x0103));
    s.connect(0);
    let m = sent(&mut s);
    let sink = Endpoint { seid: 4, in_use: false, media: media::AUDIO, sink: true };
    s.receive(&answer(&m, MessageType::Accept, sink.encode().to_vec()), 0);
    let m = sent(&mut s);
    assert_eq!(m.signal, signal::GET_ALL_CAPABILITIES);
    // It says it does not know the command after all: the older one.
    s.receive(&answer(&m, MessageType::Reject, vec![error::NOT_SUPPORTED_COMMAND]), 0);
    let m = sent(&mut s);
    assert_eq!(m.signal, signal::GET_CAPABILITIES);
    s.receive(&answer(&m, MessageType::Accept, sink_caps(true)), 0);
    let m = sent(&mut s);
    assert_eq!(m.signal, signal::SET_CONFIGURATION);

    // Another that knows it: delay reporting is configured.
    let mut s = Source::new(Some(0x0103));
    s.connect(0);
    let m = sent(&mut s);
    s.receive(&answer(&m, MessageType::Accept, sink.encode().to_vec()), 0);
    let m = sent(&mut s);
    s.receive(&answer(&m, MessageType::Accept, sink_caps(true)), 0);
    let m = sent(&mut s);
    let caps = Capability::parse_list(&m.payload[2..]).unwrap();
    assert!(crate::avdtp::find(&caps, category::DELAY_REPORTING).is_some());
}

#[test]
fn devices_without_a_free_sbc_sink_fail_as_they_should() {
    let try_with = |endpoints: Vec<Endpoint>, caps: Option<Vec<u8>>| {
        let mut s = Source::new(None);
        s.connect(0);
        let m = sent(&mut s);
        let list = endpoints.iter().flat_map(|e| e.encode()).collect();
        s.receive(&answer(&m, MessageType::Accept, list), 0);
        if let Some(caps) = caps {
            let m = sent(&mut s);
            s.receive(&answer(&m, MessageType::Accept, caps), 0);
        }
        drain(&mut s)
    };
    let source = Endpoint { seid: 1, in_use: false, media: media::AUDIO, sink: false };
    assert_eq!(try_with(vec![source], None), [Did::Other(Event::Failed(Failure::NoSink))]);
    let busy = Endpoint { seid: 1, in_use: true, media: media::AUDIO, sink: true };
    assert_eq!(try_with(vec![busy], None), [Did::Other(Event::Failed(Failure::Busy))]);
    // A sink of another codec only (AAC).
    let aac = Capability::encode_list(&[Capability::media_transport(), Capability::audio_codec(0x02, &[0; 6])]);
    let sink = Endpoint { seid: 1, in_use: false, media: media::AUDIO, sink: true };
    assert_eq!(try_with(vec![sink], Some(aac)), [Did::Other(Event::Failed(Failure::NoCodec))]);
}

#[test]
fn a_sink_that_does_not_answer_fails_the_procedure() {
    let mut s = Source::new(None);
    s.connect(0);
    let _ = sent(&mut s);
    assert_eq!(s.deadline(), Some(3000));
    s.tick(2999);
    assert!(drain(&mut s).is_empty());
    s.tick(3000);
    assert_eq!(drain(&mut s), [Did::Other(Event::Failed(Failure::NoAnswer))]);
    assert_eq!(s.deadline(), None);
}

#[test]
fn a_transport_that_does_not_come_aborts_the_stream() {
    let mut s2 = Source::new(None);
    s2.connect(0);
    let m = sent(&mut s2);
    let sink = Endpoint { seid: 2, in_use: false, media: media::AUDIO, sink: true };
    s2.receive(&answer(&m, MessageType::Accept, sink.encode().to_vec()), 0);
    let m = sent(&mut s2);
    s2.receive(&answer(&m, MessageType::Accept, sink_caps(false)), 0);
    let m = sent(&mut s2);
    s2.receive(&answer(&m, MessageType::Accept, vec![]), 0);
    let did = drain(&mut s2);
    let Did::Sent(open) = &did[1] else { panic!() };
    s2.receive(&answer(open, MessageType::Accept, vec![]), 100);
    assert_eq!(drain(&mut s2), [Did::Other(Event::OpenTransport)]);
    assert_eq!(s2.deadline(), Some(5100));
    s2.tick(5100);
    let did = drain(&mut s2);
    assert_eq!(did[0], Did::Other(Event::Failed(Failure::NoAnswer)));
    assert_eq!(did[1], Did::Other(Event::Closed));
    assert!(matches!(&did[2], Did::Sent(m) if m.signal == signal::ABORT));
}

#[test]
fn a_stream_asked_for_while_the_one_before_ends_follows_it() {
    // The sink closes the transport, and is told that the stream is over.
    let ending = || {
        let mut s = Source::new(None);
        let now = open_as_initiator(&mut s);
        s.transport_closed(now);
        let did = drain(&mut s);
        let [Did::Other(Event::Closed), Did::Sent(abort)] = did.as_slice() else { panic!("{did:?}") };
        assert_eq!((abort.signal, s.state()), (signal::ABORT, State::Idle));
        (s, abort.clone(), now)
    };
    let (mut s, abort, now) = ending();
    s.connect(now + 5);
    assert!(drain(&mut s).is_empty(), "one command at a time");
    s.receive(&answer(&abort, MessageType::Accept, vec![]), now + 10);
    assert_eq!(sent(&mut s).signal, signal::DISCOVER);
    // Asked for once, it is set up once.
    s.tick(now + 10 + 3000);
    assert_eq!(drain(&mut s), [Did::Other(Event::Failed(Failure::NoAnswer))]);
    // A sink that does not answer holds it up no longer than that.
    let (mut s, _, now) = ending();
    s.connect(now + 5);
    s.tick(now + 3000);
    assert_eq!(sent(&mut s).signal, signal::DISCOVER);
    // Closed meanwhile, or set up by the sink, it is not.
    let (mut s, abort, now) = ending();
    s.connect(now + 5);
    s.close(now + 6);
    s.receive(&answer(&abort, MessageType::Accept, vec![]), now + 10);
    assert!(drain(&mut s).is_empty());
    let (mut s, abort, now) = ending();
    s.connect(now + 5);
    s.receive(&answer(&abort, MessageType::Accept, vec![]), now + 10);
    let _ = sent(&mut s);
    s.receive(&command(9, signal::SET_CONFIGURATION, sink_configuration()), now + 20);
    assert_eq!(drain(&mut s).len(), 2, "its answer, and the configuration");
}

// ---------------------------------------------------------------------------
// The sink initiating, as headphones that connect by themselves do.

/// A command of the sink's, with its label.
fn command(label: u8, signal: u8, payload: Vec<u8>) -> Vec<u8> {
    Message::command(label, signal, payload).encode()
}

/// The sink's configuration of this source: 44.1 kHz joint stereo,
/// bitpools 2 to 53, delay reporting.
fn sink_configuration() -> Vec<u8> {
    let c = SbcConfiguration {
        frequency: Frequency::Hz44100,
        mode: ChannelMode::JointStereo,
        blocks: 16,
        subbands: 8,
        allocation: Allocation::Loudness,
        min_bitpool: 2,
        max_bitpool: 53,
    };
    let mut payload = vec![LOCAL_SEID << 2, 5 << 2];
    payload.extend_from_slice(&Capability::encode_list(&[
        Capability::media_transport(),
        Capability::audio_codec(codec::SBC, &c.encode()),
        Capability::delay_reporting(),
    ]));
    payload
}

#[test]
fn a_sink_sets_up_and_starts_the_stream_itself() {
    let mut s = Source::new(None);
    s.receive(&command(1, signal::DISCOVER, vec![]), 0);
    let m = sent(&mut s);
    assert_eq!((m.kind, m.label), (MessageType::Accept, 1));
    assert_eq!(Endpoint::parse_list(&m.payload).unwrap(), [Endpoint { seid: 1, in_use: false, media: 0, sink: false }]);
    s.receive(&command(2, signal::GET_ALL_CAPABILITIES, vec![LOCAL_SEID << 2]), 0);
    let m = sent(&mut s);
    let caps = Capability::parse_list(&m.payload).unwrap();
    assert_eq!(caps.len(), 3);
    assert_eq!(caps[1].codec(), Some((0, codec::SBC, &SbcCapabilities::ours().encode()[..])));
    s.receive(&command(3, signal::SET_CONFIGURATION, sink_configuration()), 0);
    let did = drain(&mut s);
    assert!(matches!(&did[0], Did::Sent(m) if m.kind == MessageType::Accept));
    let Did::Other(Event::Configured(stream)) = &did[1] else { panic!("{did:?}") };
    assert_eq!((stream.remote_seid, stream.delay_reporting, stream.configuration.bitpool()), (5, true, 53));
    s.receive(&command(4, signal::OPEN, vec![LOCAL_SEID << 2]), 0);
    assert_eq!(sent(&mut s).kind, MessageType::Accept);
    // The sink opens the transport.
    assert_eq!(s.state(), State::Opening);
    s.transport_opened(0);
    s.receive(&command(5, signal::DELAY_REPORT, vec![LOCAL_SEID << 2, 0x05, 0xDC]), 0);
    assert!(matches!(drain(&mut s).as_slice(), [Did::Sent(_), Did::Other(Event::Delay(1500))]));
    s.receive(&command(6, signal::START, vec![LOCAL_SEID << 2]), 0);
    assert!(matches!(drain(&mut s).as_slice(), [Did::Sent(_), Did::Other(Event::Streaming(true))]));
    assert_eq!(s.state(), State::Streaming);
    s.receive(&command(7, signal::SUSPEND, vec![LOCAL_SEID << 2]), 0);
    assert!(matches!(drain(&mut s).as_slice(), [Did::Sent(_), Did::Other(Event::Streaming(false))]));
    s.receive(&command(8, signal::CLOSE, vec![LOCAL_SEID << 2]), 0);
    assert!(matches!(drain(&mut s).as_slice(), [Did::Sent(_), Did::Other(Event::Closed)]));
}

#[test]
fn what_the_sink_may_not_ask_is_rejected() {
    let rejected = |s: &mut Source, packet: Vec<u8>| -> (MessageType, Vec<u8>) {
        s.receive(&packet, 0);
        let m = sent(s);
        (m.kind, m.payload)
    };
    let mut s = Source::new(None);
    // Another endpoint; a bad length.
    assert_eq!(
        rejected(&mut s, command(1, signal::GET_CAPABILITIES, vec![9 << 2])),
        (MessageType::Reject, vec![error::BAD_ACP_SEID])
    );
    assert_eq!(
        rejected(&mut s, command(1, signal::GET_CAPABILITIES, vec![])),
        (MessageType::Reject, vec![error::BAD_LENGTH])
    );
    // Two frequencies at once.
    let mut two = sink_configuration();
    let at = two.len() - 6;
    two[at] |= 0x80;
    assert_eq!(
        rejected(&mut s, command(1, signal::SET_CONFIGURATION, two)),
        (MessageType::Reject, vec![category::MEDIA_CODEC, error_a2dp::INVALID_SAMPLING_FREQUENCY])
    );
    // Content protection, which this source does not offer.
    let mut cp = vec![LOCAL_SEID << 2, 5 << 2];
    cp.extend_from_slice(&Capability::encode_list(&[
        Capability::media_transport(),
        Capability { category: category::CONTENT_PROTECTION, info: vec![0x02, 0x00] },
    ]));
    assert_eq!(
        rejected(&mut s, command(1, signal::SET_CONFIGURATION, cp)),
        (MessageType::Reject, vec![category::CONTENT_PROTECTION, error_a2dp::INVALID_CP_TYPE])
    );
    // Commands its state does not allow.
    assert_eq!(
        rejected(&mut s, command(1, signal::OPEN, vec![LOCAL_SEID << 2])),
        (MessageType::Reject, vec![error::BAD_STATE])
    );
    assert_eq!(
        rejected(&mut s, command(1, signal::START, vec![LOCAL_SEID << 2])),
        (MessageType::Reject, vec![LOCAL_SEID << 2, error::BAD_STATE])
    );
    assert_eq!(rejected(&mut s, command(1, signal::DELAY_REPORT, vec![LOCAL_SEID << 2, 0, 1])).0, MessageType::Reject);
    // A configured endpoint is in use.
    s.receive(&command(2, signal::SET_CONFIGURATION, sink_configuration()), 0);
    drain(&mut s);
    assert_eq!(
        rejected(&mut s, command(3, signal::SET_CONFIGURATION, sink_configuration())),
        (MessageType::Reject, vec![0, error::SEP_IN_USE])
    );
    // A signal it does not know.
    assert_eq!(rejected(&mut s, command(4, 0x2F, vec![])), (MessageType::GeneralReject, vec![]));
    // A start packet that announces too many.
    s.receive(&[0x44, 250, signal::DISCOVER], 0);
    let m = sent(&mut s);
    assert_eq!(
        (m.kind, m.signal, m.payload.as_slice()),
        (MessageType::Reject, signal::DISCOVER, &[error::BAD_HEADER_FORMAT][..])
    );
}

#[test]
fn the_sink_configuring_first_wins_the_race() {
    let mut s = Source::new(None);
    s.connect(0);
    let discover = sent(&mut s);
    // Meanwhile the sink configures this side's endpoint.
    s.receive(&command(9, signal::SET_CONFIGURATION, sink_configuration()), 10);
    let did = drain(&mut s);
    assert!(matches!(&did[1], Did::Other(Event::Configured(_))));
    // The discovery's answer is not waited for any more.
    let sink = Endpoint { seid: 5, in_use: true, media: media::AUDIO, sink: true };
    s.receive(&answer(&discover, MessageType::Accept, sink.encode().to_vec()), 20);
    assert!(drain(&mut s).is_empty());
    // The sink does not open it: this side does, after a while.
    assert_eq!(s.deadline(), Some(3010));
    s.tick(3010);
    let m = sent(&mut s);
    assert_eq!((m.signal, m.payload.as_slice()), (signal::OPEN, &[5 << 2][..]));
    s.receive(&answer(&m, MessageType::Accept, vec![]), 3020);
    assert_eq!(drain(&mut s), [Did::Other(Event::OpenTransport)]);
}

// ---------------------------------------------------------------------------
// Audio, end to end.

/// The source configures a stream, its SBC frames go out in media packets,
/// and the sink decodes them back to the tone that went in.
#[test]
fn audio_reaches_the_sink_as_it_was_sent() {
    let mut s = Source::new(None);
    open_as_initiator(&mut s);
    let stream = *s.stream().unwrap();
    let config = stream.configuration.config(stream.configuration.bitpool());
    let mut encoder = Encoder::new(config).unwrap();
    let mut packets = MediaPackets::new(895);
    let per_packet = packets.frames_per_packet(config.frame_length());
    assert_eq!(per_packet, 7);
    let rate = config.frequency.hz();
    let pcm = crate::sbc::tests::tone(997.0, 10000.0, rate, 2, 128 * 7 * 30);
    let mut frame = vec![0u8; config.frame_length()];
    let mut sent_packets = Vec::new();
    for chunk in pcm.chunks_exact(128 * 2 * per_packet) {
        let mut frames = Vec::new();
        for f in chunk.as_chunks::<{ 128 * 2 }>().0 {
            let n = encoder.encode(f, &mut frame).unwrap();
            frames.extend_from_slice(&frame[..n]);
        }
        sent_packets.push(packets.packet(&frames, per_packet, 128));
    }
    // The sink's side: RTP, SBC's header, the frames.
    let mut decoder = crate::sbc::decoder::Decoder::new();
    let mut heard = Vec::new();
    let mut expected_timestamp = 0u32;
    for (i, p) in sent_packets.iter().enumerate() {
        assert!(p.len() <= 895);
        assert_eq!(u16::from_be_bytes([p[2], p[3]]), i as u16 + 1);
        assert_eq!(u32::from_be_bytes([p[4], p[5], p[6], p[7]]), expected_timestamp);
        expected_timestamp += 128 * per_packet as u32;
        let count = (p[12] & 0x0F) as usize;
        let mut data = &p[13..];
        for _ in 0..count {
            let (_, len) = decoder.decode(data, &mut heard).unwrap();
            data = &data[len..];
        }
        assert!(data.is_empty());
    }
    let ratio = crate::sbc::tests::snr(&pcm, &heard, 2, 73);
    assert!(ratio > 40.0, "{ratio:.1} dB");
}
