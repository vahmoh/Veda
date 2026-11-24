// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! A stream's audio. The sink is an output device of the audio service
//! (`audiodev`, a wireless one: it plays over the sound card while it is
//! there), whose mixed output the service takes from the device ring at the
//! stream's pace ([`MediaClock`]), codes into SBC frames and sends, whole
//! frames in each media packet, on the stream's transport channel.
//!
//! A packet waits for the mixer while the sink has some of the stream left
//! to play, and goes with silence for what is missing once it would not
//! (an underrun). When the mixer has had nothing to play for a few seconds
//! the stream is suspended, which lets the sink rest; it starts again when
//! the mixer has audio. When the link drops packets, the bitpool falls,
//! and rises again once it has not for a while (`bluetooth::policy::Bitrate`).

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use bluetooth::a2dp::{MediaPackets, SbcConfiguration};
use bluetooth::policy::{self, Bitrate};
use bluetooth::sbc::{self, ChannelMode, Encoder};
use bluetoothd::media::{self, MediaClock};
use proto::audio::{DeviceFormat, OutputKind, Ring, Role, audiodev, ring::flags};
use proto::bluetooth::{Address, StreamInfo};
use runtime::object::{Channel, Event};

/// How long the audio service may take to attach the device.
const ATTACH_TIMEOUT_NS: u64 = 2_000_000_000;
/// The device ring's channels: the mixer's output is stereo.
const CHANNELS: usize = 2;
/// The most packets sent in one go (the lead, once the stream starts).
const MAX_BURST: usize = 8;

/// What the stream's signalling is to do for the audio.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Want {
    Nothing,
    /// The mixer has audio: start the stream.
    Start,
    /// It has had none for a while: suspend it.
    Suspend,
    /// The transport channel is gone.
    Gone,
}

pub struct Audio {
    pub address: Address,
    /// The connection to the audio service (`PEER_CLOSED` when it goes), and
    /// the device ring with its events: the mixer's that there is new audio,
    /// and this side's that it took some.
    pub connection: Channel,
    ring: Ring,
    pub data_event: Event,
    space_event: Event,
    pub config: SbcConfiguration,
    encoder: Encoder,
    packets: MediaPackets,
    /// SBC frames a packet, and samples of each channel a frame.
    per_packet: usize,
    samples: usize,
    clock: MediaClock,
    pub bitrate: Bitrate,
    /// The sink takes media now (the stream is started).
    pub streaming: bool,
    /// Since when the mixer has had nothing (ns).
    idle_since: Option<u64>,
    /// The stream was asked to start, or to be suspended, and has not yet:
    /// asked once.
    asked: Option<Want>,
    /// What the sink says it delays the sound (ns).
    pub delay_ns: Option<u64>,
    pcm: Vec<i16>,
    mono: Vec<i16>,
    frame: Vec<u8>,
    frames: Vec<u8>,
    pub sent: u64,
    pub dropped: u64,
    pub underrun_frames: u64,
}

impl Audio {
    /// Attaches the sink `name` to the audio service, its frames as
    /// `config` says, its packets of at most `mtu` bytes.
    pub fn attach(address: Address, name: &str, config: SbcConfiguration, mtu: u16, now: u64) -> Result<Audio, String> {
        let bitpool = config.bitpool();
        let sbc = config.config(bitpool);
        let encoder = Encoder::new(sbc).map_err(|e| format!("cannot code {}: {e}", describe(&config, bitpool)))?;
        let packets = MediaPackets::new(mtu);
        let per_packet = packets.frames_per_packet(sbc.frame_length());
        if per_packet == 0 {
            return Err(format!("its transport's MTU ({mtu}) is too small for a frame"));
        }
        let samples = sbc.samples();
        let rate = sbc.frequency.hz();
        let ch = proto::connect(audiodev::NAME).map_err(|e| format!("cannot reach the audio service: {e:?}"))?;
        let client = audiodev::Client::new(ch);
        client.set_timeout(ATTACH_TIMEOUT_NS);
        let format = DeviceFormat {
            name: format!("{name} (Bluetooth)"),
            rate,
            channels: CHANNELS as u32,
            period_frames: (per_packet * samples) as u32,
            max_periods: 1,
            kind: OutputKind::Wireless,
        };
        let link = client
            .attach(format)
            .map_err(|e| format!("the audio service did not answer: {e}"))?
            .map_err(|e| format!("the audio service refused the device: {e}"))?;
        let ring = Ring::map(link.ring, Role::Consumer).map_err(|e| format!("the device ring is bad: {e:?}"))?;
        if ring.rate() != rate || ring.channels() as usize != CHANNELS {
            return Err(String::from("the device ring is not of the stream's format"));
        }
        let frames_per_packet = per_packet * samples;
        Ok(Audio {
            address,
            connection: client.into_channel(),
            ring,
            data_event: link.data_event,
            space_event: link.space_event,
            config,
            encoder,
            packets,
            per_packet,
            samples,
            clock: MediaClock::new(rate, now),
            bitrate: Bitrate::new(bitpool, config.min_bitpool, now / 1_000_000),
            streaming: false,
            idle_since: None,
            asked: None,
            delay_ns: None,
            pcm: vec![0; frames_per_packet * CHANNELS],
            mono: vec![0; frames_per_packet],
            frame: vec![0; sbc.frame_length() * 2],
            frames: Vec::with_capacity(mtu as usize),
            sent: 0,
            dropped: 0,
            underrun_frames: 0,
        })
    }

    fn frames_per_packet(&self) -> usize {
        self.per_packet * self.samples
    }

    /// The sink started taking media, or stopped.
    pub fn set_streaming(&mut self, on: bool, now: u64) {
        self.streaming = on;
        self.asked = None;
        if on {
            self.clock.restart(now);
            self.idle_since = None;
        }
        self.ring.set_consumer_flags(if on { flags::RUNNING } else { 0 });
    }

    /// The link dropped packets: a lower bitpool, if it is time.
    pub fn congested(&mut self, now_ms: u64) -> Option<u8> {
        let bitpool = self.bitrate.congested(now_ms)?;
        self.encoder.set_bitpool(bitpool).ok()?;
        Some(bitpool)
    }

    /// Time passed: a higher bitpool again, if it is time.
    pub fn recover(&mut self, now_ms: u64) -> Option<u8> {
        let bitpool = self.bitrate.tick(now_ms)?;
        self.encoder.set_bitpool(bitpool).ok()?;
        Some(bitpool)
    }

    /// Sends what is due on `media`, the transport channel, at `now`; and
    /// says what the stream's signalling is to do.
    pub fn pump(&mut self, media: Option<&Channel>, now: u64) -> Want {
        let active = self.ring.producer_flags() & flags::ACTIVE != 0;
        let has_audio = active || self.ring.filled() > 0;
        if !self.streaming {
            return if has_audio { self.ask(Want::Start) } else { Want::Nothing };
        }
        let Some(media) = media else { return Want::Gone };
        if !has_audio {
            let since = *self.idle_since.get_or_insert(now);
            if now.saturating_sub(since) >= policy::IDLE_SUSPEND_MS * 1_000_000 {
                return self.ask(Want::Suspend);
            }
            return Want::Nothing;
        }
        if self.idle_since.take().is_some() {
            // The audio comes back after a pause: the sink is to be filled
            // again before it plays.
            self.clock.restart(now);
            self.asked = None;
        }
        let mut took = false;
        for _ in 0..MAX_BURST {
            if !self.clock.due(now) {
                break;
            }
            let filled = self.ring.filled() as usize;
            let whole = filled >= self.frames_per_packet();
            // Short of a packet: wait for the mixer while the sink has some
            // left, unless what is there is the end of the audio.
            if !whole && active && now < self.clock.urgent_ns() {
                break;
            }
            if filled == 0 && !active {
                break;
            }
            took = true;
            match self.send(media, now) {
                Ok(()) => {}
                Err(()) => return Want::Gone,
            }
        }
        if took {
            let _ = self.space_event.signal();
        }
        let delay = self.delay_ns.unwrap_or(media::USUAL_DELAY_NS);
        self.ring.set_played(self.clock.played(now, delay), now);
        self.ring.set_latency(self.clock.latency(now, delay).min(u32::MAX as u64) as u32);
        Want::Nothing
    }

    /// `want`, unless it was asked already and has not come about.
    fn ask(&mut self, want: Want) -> Want {
        if self.asked == Some(want) {
            return Want::Nothing;
        }
        self.asked = Some(want);
        want
    }

    /// Codes and sends a packet of the mixer's frames, with silence for any
    /// it does not have yet. Err if the transport channel is gone.
    fn send(&mut self, media: &Channel, now: u64) -> Result<(), ()> {
        let n = self.frames_per_packet();
        let got = self.ring.read(&mut self.pcm[..n * CHANNELS]);
        self.pcm[got * CHANNELS..n * CHANNELS].fill(0);
        if got < n {
            self.underrun_frames += (n - got) as u64;
        }
        let config = *self.encoder.config();
        let input: &[i16] = if config.mode == ChannelMode::Mono {
            for (m, pair) in self.mono.iter_mut().zip(self.pcm.as_chunks::<2>().0) {
                *m = ((pair[0] as i32 + pair[1] as i32) / 2) as i16;
            }
            &self.mono[..n]
        } else {
            &self.pcm[..n * CHANNELS]
        };
        let step = self.samples * config.channels();
        self.frames.clear();
        for chunk in input.chunks_exact(step).take(self.per_packet) {
            match self.encoder.encode(chunk, &mut self.frame) {
                Ok(len) => self.frames.extend_from_slice(&self.frame[..len]),
                Err(_) => return Err(()),
            }
        }
        let packet = self.packets.packet(&self.frames, self.per_packet, self.samples);
        match media.write(&packet, Vec::new()) {
            Ok(()) => self.sent += 1,
            // The driver has not taken the last ones yet: this one is lost,
            // as the link would have lost it.
            Err(abi::Error::ShouldWait) => self.dropped += 1,
            Err(_) => return Err(()),
        }
        self.clock.sent(n as u64, got as u64, now);
        Ok(())
    }

    /// When the stream next needs the service (ns): a packet due, a packet
    /// that can wait no more, or a pause long enough to suspend. The
    /// mixer's new audio wakes it too (`data_event`).
    pub fn deadline(&self, now: u64) -> Option<u64> {
        if !self.streaming {
            return None;
        }
        if let Some(since) = self.idle_since {
            // Once suspending was asked for, the stream's answer wakes the
            // service, as the mixer's audio does.
            return (self.asked != Some(Want::Suspend)).then_some(since + policy::IDLE_SUSPEND_MS * 1_000_000);
        }
        let next = self.clock.next_ns().max(now);
        let filled = self.ring.filled() as usize;
        Some(if filled >= self.frames_per_packet() { next } else { next.max(self.clock.urgent_ns()) })
    }

    pub fn info(&self, device: &str) -> StreamInfo {
        let bitpool = self.encoder.config().bitpool;
        StreamInfo {
            device: String::from(device),
            codec: describe(&self.config, bitpool),
            bitrate_kbps: self.encoder.config().bitrate() / 1000,
            delay_ms: self.delay_ns.map_or(0, |d| (d / 1_000_000) as u32),
            streaming: self.streaming,
        }
    }
}

/// A configuration as people read it: `SBC 48 kHz joint stereo, bitpool 51`.
pub fn describe(c: &SbcConfiguration, bitpool: u8) -> String {
    let khz = match c.frequency {
        sbc::Frequency::Hz16000 => "16",
        sbc::Frequency::Hz32000 => "32",
        sbc::Frequency::Hz44100 => "44.1",
        sbc::Frequency::Hz48000 => "48",
    };
    format!("SBC {khz} kHz {}, bitpool {bitpool}", c.mode.label())
}
