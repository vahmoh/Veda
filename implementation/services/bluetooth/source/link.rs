// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! A paired device's connection: its L2CAP channels, the SDP question
//! asked of it, and its A2DP stream.
//!
//! Connecting a device asks it first which services it has (SDP), unless
//! that is known: an audio sink, and its AVDTP. Then this side opens the
//! signalling channel and sets a stream up ([`a2dp::Source`]), or, when the
//! device connected by itself, lets it, and steps in if it does not; the
//! stream's transport is a second channel, whoever opens it. Once the
//! stream is open the device is an output of the audio service
//! (`crate::audio`). A device whose link is lost out of range is connected
//! again, less often each time (`bluetooth::policy::Reconnect`); one that
//! the user or the device disconnected is not.

use alloc::vec::Vec;

use abi::signals;
use bluetooth::a2dp::{Event, Failure, Source, State};
use bluetooth::policy::Reconnect;
use bluetooth::sdp::{self, Search};
use bluetooth::uuid::{Uuid, protocol, service};
use bluetoothd::devices::without_address;
use proto::bluetooth::{
    Address, BluetoothError, BluetoothEvent, ChannelMode, DisconnectReason, FailReason, LinkStatus, Security,
};
use runtime::object::Channel;

use crate::Bluetooth;
use crate::audio::{self, Audio, Want};

/// How long connecting may take, from the first step to the stream open.
const CONNECT_MS: u64 = 40_000;
/// How long an SDP question may take.
const QUERY_MS: u64 = 15_000;
/// How long a device that connected by itself, or opened the signalling
/// channel, has to set the stream up before this side does.
const DEVICE_SETUP_MS: u64 = 1_500;
/// How long the stream may take to close when disconnecting.
const CLOSE_MS: u64 = 2_000;
/// How soon attaching to the audio service is tried again.
const AUDIO_RETRY_MS: u64 = 2_000;
/// How long a stream that ended is remembered, for the link's end to find.
const ENDED_MS: u64 = 5_000;
/// The most such streams remembered.
const MAX_ENDED: usize = 8;
/// The attributes asked for: the service classes, the protocols, the
/// profiles, the supported features.
const ATTRIBUTES: [(u16, u16); 4] = [
    (sdp::attribute::SERVICE_CLASS_ID_LIST, sdp::attribute::SERVICE_CLASS_ID_LIST),
    (sdp::attribute::PROTOCOL_DESCRIPTOR_LIST, sdp::attribute::PROTOCOL_DESCRIPTOR_LIST),
    (sdp::attribute::PROFILE_DESCRIPTOR_LIST, sdp::attribute::PROFILE_DESCRIPTOR_LIST),
    (sdp::attribute::SUPPORTED_FEATURES, sdp::attribute::SUPPORTED_FEATURES),
];
/// AVDTP's version where a record does not say: 1.0's.
const AVDTP_1_0: u16 = 0x0100;

/// What a channel this side opens is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    Query,
    Signalling,
    Media,
}

/// An open L2CAP channel: the driver's id, its SDUs' channel, and the
/// largest SDU the device takes.
pub struct L2cap {
    pub id: u32,
    pub data: Channel,
    pub mtu_out: u16,
}

/// The SDP question asked of a device.
pub struct Query {
    pub opening: Option<u32>,
    pub channel: Option<L2cap>,
    search: Search,
    deadline_ms: u64,
}

pub struct Link {
    pub address: Address,
    /// It is to be connected (the user asked, or it came back by itself),
    /// and whether the user asked: then its failures are told.
    pub wanted: bool,
    pub by_user: bool,
    /// The controller says the link is up.
    pub acl: bool,
    /// Disconnecting: the stream closes, then the link goes.
    pub closing: bool,
    closing_deadline: u64,
    pub query: Option<Query>,
    pub signalling: Option<L2cap>,
    signalling_opening: Option<u32>,
    pub media: Option<L2cap>,
    media_opening: Option<u32>,
    pub source: Option<Source>,
    /// What the sink last said it delays the sound (tenths of a ms).
    delay: Option<u16>,
    /// When this side sets the stream up itself, if the device has not.
    initiate_at: Option<u64>,
    /// When the attempt to connect gives up.
    give_up_at: Option<u64>,
    /// Connecting again after the link was lost: the next attempt, or the
    /// one under way.
    reconnect: Option<Reconnect>,
}

impl Link {
    fn new(address: Address) -> Link {
        Link {
            address,
            wanted: false,
            by_user: false,
            acl: false,
            closing: false,
            closing_deadline: 0,
            query: None,
            signalling: None,
            signalling_opening: None,
            media: None,
            media_opening: None,
            source: None,
            delay: None,
            initiate_at: None,
            give_up_at: None,
            reconnect: None,
        }
    }

    /// Its stream is open: the device plays the computer's sound, or can.
    pub fn audio_open(&self) -> bool {
        self.media.is_some()
            && self.source.as_ref().is_some_and(|s| matches!(s.state(), State::Open | State::Streaming))
    }

    /// When the link next needs the service (ms).
    pub fn deadline(&self) -> Option<u64> {
        let waiting_reconnect = self.reconnect.filter(|_| !self.wanted).map(|r| r.due_ms);
        [
            self.query.as_ref().map(|q| q.deadline_ms),
            self.source.as_ref().and_then(Source::deadline),
            self.initiate_at,
            self.give_up_at,
            self.closing.then_some(self.closing_deadline),
            waiting_reconnect,
        ]
        .into_iter()
        .flatten()
        .min()
    }
}

fn fail_reason(status: LinkStatus) -> FailReason {
    match status {
        LinkStatus::Timeout => FailReason::NoAnswer,
        LinkStatus::AuthenticationFailed | LinkStatus::NotPaired => FailReason::AuthenticationFailed,
        LinkStatus::Rejected => FailReason::Rejected,
        LinkStatus::Cancelled => FailReason::Cancelled,
        _ => FailReason::Disconnected,
    }
}

impl Bluetooth {
    pub fn link_index(&self, address: &Address) -> Option<usize> {
        self.links.iter().position(|l| l.address == *address)
    }

    fn link_or_new(&mut self, address: Address) -> usize {
        match self.link_index(&address) {
            Some(i) => i,
            None => {
                self.links.push(Link::new(address));
                self.links.len() - 1
            }
        }
    }

    /// Connects a paired device (its audio); `by_user` if the user asked.
    pub fn connect_device(&mut self, address: Address, by_user: bool, now: u64) -> Result<(), BluetoothError> {
        if self.controller.is_none() {
            return Err(BluetoothError::NoAdapter);
        }
        if !self.usable() {
            return Err(BluetoothError::Off);
        }
        let Some(p) = self.paired(&address) else { return Err(BluetoothError::NotPaired) };
        if !p.audio && p.avdtp.is_some() {
            return Err(BluetoothError::Unsupported);
        }
        let i = self.link_or_new(address);
        let l = &mut self.links[i];
        l.closing = false;
        l.by_user |= by_user;
        if by_user {
            l.reconnect = None;
        }
        self.start_connecting(i, now);
        Ok(())
    }

    fn start_connecting(&mut self, i: usize, now: u64) {
        let l = &mut self.links[i];
        l.wanted = true;
        if !l.audio_open() && l.give_up_at.is_none() {
            l.give_up_at = Some(now + CONNECT_MS);
        }
        // The signalling channel may be there still, from a stream that the
        // device ended: this side sets the next one up on it.
        let idle = l.source.as_ref().is_some_and(|s| s.state() == State::Idle);
        if l.signalling.is_some() && idle && l.initiate_at.is_none() {
            l.initiate_at = Some(now);
        }
        let address = l.address;
        self.dirty = true;
        self.advance(address, now);
    }

    /// The next step of connecting `address`, if one is due.
    fn advance(&mut self, address: Address, now: u64) {
        let Some(i) = self.link_index(&address) else { return };
        let queried = self.paired(&address).is_some_and(|p| p.avdtp.is_some());
        let l = &self.links[i];
        if !l.wanted || l.closing || l.query.is_some() || l.signalling.is_some() || l.signalling_opening.is_some() {
            return;
        }
        if !queried {
            return self.start_query(address, now);
        }
        // The device may be setting the stream up itself: a little time.
        if l.initiate_at.is_some_and(|t| now < t) {
            return;
        }
        self.open(address, Purpose::Signalling, now);
    }

    fn start_query(&mut self, address: Address, now: u64) {
        let Some(id) = self.open(address, Purpose::Query, now) else { return };
        let search = Search::new(&[Uuid::from_u16(protocol::L2CAP)], &ATTRIBUTES);
        if let Some(i) = self.link_index(&address) {
            self.links[i].query = Some(Query { opening: Some(id), channel: None, search, deadline_ms: now + QUERY_MS });
        }
    }

    /// Opens a channel to `address` for `purpose`; its id.
    fn open(&mut self, address: Address, purpose: Purpose, now: u64) -> Option<u32> {
        let id = self.channel_id();
        let (psm, security) = match purpose {
            Purpose::Query => (sdp::PSM, Security::Open),
            Purpose::Signalling | Purpose::Media => (bluetooth::avdtp::PSM, Security::Encrypted),
        };
        let c = self.controller.as_mut()?;
        if let Err(e) = c.open_channel(id, address, psm, security) {
            self.log(alloc::format!("cannot open a channel to {}: {e:?}", self.device_name(&address)));
            self.connect_failed(address, FailReason::AdapterFailure, now);
            return None;
        }
        self.opening.insert(id, (address, purpose));
        let i = self.link_index(&address)?;
        match purpose {
            Purpose::Signalling => self.links[i].signalling_opening = Some(id),
            Purpose::Media => self.links[i].media_opening = Some(id),
            Purpose::Query => {}
        }
        Some(id)
    }

    /// Disconnects a device (the user asked): its stream closes, then its
    /// link goes.
    pub fn disconnect_device(&mut self, address: Address, now: u64) -> Result<(), BluetoothError> {
        let Some(i) = self.link_index(&address) else { return Ok(()) };
        let l = &mut self.links[i];
        l.wanted = false;
        l.reconnect = None;
        l.closing = true;
        l.closing_deadline = now + CLOSE_MS;
        self.dirty = true;
        match self.links[i].source.as_mut() {
            Some(s) if s.state() != State::Idle => {
                s.close(now);
                self.source_events(address, now);
            }
            _ => self.drop_link(address, true),
        }
        Ok(())
    }

    /// Ends the link to `address` and everything on it; drops the link
    /// itself too if `disconnect`.
    pub fn drop_link(&mut self, address: Address, disconnect: bool) {
        let Some(i) = self.link_index(&address) else { return };
        let l = self.links.remove(i);
        let pending = [l.signalling_opening, l.media_opening, l.query.as_ref().and_then(|q| q.opening)];
        for id in pending.into_iter().flatten() {
            self.opening.remove(&id);
            if let Some(c) = self.controller.as_mut() {
                c.close_channel(id);
            }
        }
        // Dropped, the open channels close.
        drop(l);
        if self.audio.as_ref().is_some_and(|a| a.address == address) {
            self.drop_audio();
        }
        if disconnect && let Some(c) = self.controller.as_mut() {
            let _ = c.disconnect(address);
        }
        self.dirty = true;
    }

    /// Connecting failed: the user hears why, if they asked; a device lost
    /// out of range is tried again later, while its attempts last.
    fn connect_failed(&mut self, address: Address, reason: FailReason, now: u64) {
        let Some(i) = self.link_index(&address) else { return };
        let (by_user, reconnect, acl) = (self.links[i].by_user, self.links[i].reconnect, self.links[i].acl);
        let name = self.device_name(&address);
        self.log(alloc::format!("could not connect {name}: {reason}"));
        self.counters.connection_failures += 1;
        if by_user && let Some(device) = self.known_id(&address) {
            self.notify(BluetoothEvent::ConnectFailed { device, name, reason });
        }
        self.drop_link(address, acl);
        if let Some(next) = reconnect.and_then(|r| r.failed(now)) {
            let i = self.link_or_new(address);
            self.links[i].reconnect = Some(next);
        }
    }

    // ---------------------------------------------------------------
    // What the controller says of links

    /// A paired device's link came up: if it came by itself, it is to be
    /// used (headphones switched on come back to the computer they used).
    pub fn link_up(&mut self, peer: Address, now: u64) {
        if self.paired(&peer).is_none() {
            return;
        }
        let i = self.link_or_new(peer);
        let l = &mut self.links[i];
        l.acl = true;
        if l.closing {
            return;
        }
        if l.signalling.is_none() && l.signalling_opening.is_none() && l.initiate_at.is_none() {
            l.initiate_at = Some(now + DEVICE_SETUP_MS);
        }
        if !l.wanted {
            l.reconnect = None;
            self.start_connecting(i, now);
        }
        self.dirty = true;
    }

    pub fn link_down(&mut self, peer: Address, reason: DisconnectReason, now: u64) {
        // Its stream may have ended first, as its channels closed.
        let ended = self.ended_streams.iter().any(|&(a, t)| a == peer && now.saturating_sub(t) < ENDED_MS);
        self.ended_streams.retain(|(a, _)| *a != peer);
        let (was_open, wanted) = match self.link_index(&peer) {
            Some(i) => (self.links[i].audio_open() || ended, self.links[i].wanted && !self.links[i].closing),
            None if ended => (true, true),
            None => return,
        };
        let name = self.device_name(&peer);
        self.log(alloc::format!("{name} disconnected ({reason:?})"));
        self.drop_link(peer, false);
        if was_open && wanted && reason == DisconnectReason::Timeout {
            // Out of range: try again, less often each time.
            if let Some(device) = self.known_id(&peer) {
                self.notify(BluetoothEvent::ConnectFailed { device, name, reason: FailReason::SignalLost });
            }
            let i = self.link_or_new(peer);
            self.links[i].reconnect = Some(Reconnect::after_loss(now));
        }
    }

    pub fn authentication_failed(&mut self, peer: Address, status: LinkStatus, now: u64) {
        if self.pairing.as_ref().is_some_and(|p| p.address == peer) {
            return self.pairing_failed(fail_reason(status), now);
        }
        if self.link_index(&peer).is_some() {
            self.connect_failed(peer, FailReason::AuthenticationFailed, now);
        }
    }

    // ---------------------------------------------------------------
    // Channels

    pub fn channel_opened(&mut self, id: u32, data: Channel, mtu_out: u16, now: u64) {
        // A channel no longer wanted closes as `data` is dropped.
        let Some((address, purpose)) = self.opening.remove(&id) else { return };
        let Some(i) = self.link_index(&address) else { return };
        let ch = L2cap { id, data, mtu_out };
        match purpose {
            Purpose::Query => {
                let Some(q) = self.links[i].query.as_mut() else { return };
                q.opening = None;
                let request = q.search.request();
                if ch.data.write(&request, Vec::new()).is_err() {
                    return self.connect_failed(address, FailReason::Disconnected, now);
                }
                q.channel = Some(ch);
            }
            Purpose::Signalling => {
                let avdtp = self.paired(&address).and_then(|p| p.avdtp);
                let l = &mut self.links[i];
                l.signalling_opening = None;
                if l.signalling.is_some() {
                    // The device opened one meanwhile, which stays.
                    return;
                }
                l.signalling = Some(ch);
                l.initiate_at = None;
                let mut source = Source::new(avdtp);
                source.connect(now);
                l.source = Some(source);
                self.source_events(address, now);
            }
            Purpose::Media => {
                self.links[i].media_opening = None;
                self.media_up(address, ch, now);
            }
        }
    }

    pub fn channel_failed(&mut self, id: u32, status: LinkStatus, now: u64) {
        let Some((address, purpose)) = self.opening.remove(&id) else { return };
        let Some(i) = self.link_index(&address) else { return };
        let reason = fail_reason(status);
        match purpose {
            Purpose::Query => {
                self.links[i].query = None;
                self.connect_failed(address, reason, now);
            }
            Purpose::Signalling => {
                self.links[i].signalling_opening = None;
                if self.links[i].signalling.is_none() {
                    self.connect_failed(address, reason, now);
                }
            }
            Purpose::Media => {
                self.links[i].media_opening = None;
                if let Some(s) = self.links[i].source.as_mut() {
                    s.transport_closed(now);
                }
                self.source_events(address, now);
            }
        }
    }

    pub fn channel_incoming(&mut self, id: u32, peer: Address, psm: u16, data: Channel, mtu_out: u16, now: u64) {
        let ch = L2cap { id, data, mtu_out };
        match psm {
            sdp::PSM => self.sdp_session_from(ch, now),
            bluetooth::avdtp::PSM => {
                // The link's encryption says the device has a key; the list
                // says the user paired it.
                if self.paired(&peer).is_none() {
                    self.log(alloc::format!("{} opened audio without being paired; refused", self.device_name(&peer)));
                    return;
                }
                let avdtp = self.paired(&peer).and_then(|p| p.avdtp);
                let i = self.link_or_new(peer);
                let l = &mut self.links[i];
                if l.signalling.is_none() {
                    // The device sets the stream up: this side follows, and
                    // gives up its own channel.
                    if let Some(open) = l.signalling_opening.take() {
                        self.opening.remove(&open);
                        if let Some(c) = self.controller.as_mut() {
                            c.close_channel(open);
                        }
                    }
                    let l = &mut self.links[i];
                    l.signalling = Some(ch);
                    l.source = Some(Source::new(avdtp));
                    l.initiate_at = Some(now + DEVICE_SETUP_MS);
                    if !l.wanted {
                        l.reconnect = None;
                        self.start_connecting(i, now);
                    }
                } else if l.media.is_none()
                    && l.media_opening.is_none()
                    && l.source.as_ref().is_some_and(|s| s.state() == State::Opening)
                {
                    self.media_up(peer, ch, now);
                } else {
                    self.log(alloc::format!("{} opened another audio channel; refused", self.device_name(&peer)));
                }
            }
            _ => {}
        }
    }

    fn sdp_session_from(&mut self, ch: L2cap, now: u64) {
        self.sdp_session(ch.data, ch.mtu_out, now);
    }

    /// The stream's transport is up: the device is connected.
    fn media_up(&mut self, address: Address, ch: L2cap, now: u64) {
        if let Some(c) = self.controller.as_mut()
            && let Err(e) = c.set_mode(ch.id, ChannelMode::Streaming)
        {
            self.log(alloc::format!("cannot stream on the channel: {e:?}"));
        }
        let Some(i) = self.link_index(&address) else { return };
        let l = &mut self.links[i];
        l.media = Some(ch);
        l.give_up_at = None;
        l.reconnect = None;
        if let Some(s) = l.source.as_mut() {
            s.transport_opened(now);
        }
        self.source_events(address, now);
        self.counters.connections += 1;
        let name = self.device_name(&address);
        self.log(alloc::format!("connected to {name}"));
        let unix = runtime::time::unix_time_ns() / 1_000_000_000;
        if let Some(p) = self.paired_mut(&address) {
            p.last_connected = unix;
        }
        self.save();
        self.ensure_audio(now);
        self.dirty = true;
    }

    // ---------------------------------------------------------------
    // What the channels bring

    pub fn signalling_readable(&mut self, address: Address, observed: u32, now: u64) {
        loop {
            let Some(i) = self.link_index(&address) else { return };
            let Some(s) = self.links[i].signalling.as_ref() else { return };
            match s.data.read() {
                Ok(m) => {
                    if let Some(source) = self.links[i].source.as_mut() {
                        source.receive(&m.bytes, now);
                    }
                    self.source_events(address, now);
                }
                Err(abi::Error::ShouldWait) => break,
                Err(_) => return self.signalling_closed(address, now),
            }
        }
        if observed & signals::PEER_CLOSED != 0 && observed & signals::READABLE == 0 {
            self.signalling_closed(address, now);
        }
    }

    /// The device closed the signalling channel: its stream goes with it.
    fn signalling_closed(&mut self, address: Address, now: u64) {
        let Some(i) = self.link_index(&address) else { return };
        if self.links[i].closing {
            return self.drop_link(address, true);
        }
        let open = self.links[i].audio_open();
        self.log(alloc::format!("{} closed its audio", self.device_name(&address)));
        if open {
            // Its link may stay, for its other profiles; the audio ends. If
            // the link is going too (out of range), its end says so.
            self.stream_ended(address, now);
            self.drop_link(address, false);
        } else {
            self.connect_failed(address, FailReason::Disconnected, now);
        }
    }

    /// A stream that was wanted ended: remembered for a moment, for the
    /// link's own end, which may come later.
    fn stream_ended(&mut self, address: Address, now: u64) {
        self.ended_streams.retain(|&(a, t)| a != address && now.saturating_sub(t) < ENDED_MS);
        if self.ended_streams.len() >= MAX_ENDED {
            self.ended_streams.remove(0);
        }
        self.ended_streams.push((address, now));
    }

    pub fn media_readable(&mut self, address: Address, observed: u32, now: u64) {
        let Some(i) = self.link_index(&address) else { return };
        // Sinks send nothing on the transport; what comes is read and
        // dropped.
        if let Some(m) = self.links[i].media.as_ref() {
            while m.data.read().is_ok() {}
        }
        if observed & signals::PEER_CLOSED != 0 {
            if self.links[i].audio_open() && self.links[i].wanted && !self.links[i].closing {
                self.stream_ended(address, now);
            }
            let Some(i) = self.link_index(&address) else { return };
            self.links[i].media = None;
            if let Some(s) = self.links[i].source.as_mut() {
                s.transport_closed(now);
            }
            if self.audio.as_ref().is_some_and(|a| a.address == address) {
                self.drop_audio();
            }
            self.source_events(address, now);
            self.dirty = true;
        }
    }

    pub fn query_readable(&mut self, address: Address, observed: u32, now: u64) {
        loop {
            let Some(i) = self.link_index(&address) else { return };
            let Some(q) = self.links[i].query.as_mut() else { return };
            let Some(ch) = q.channel.as_ref() else { return };
            let answer = match ch.data.read() {
                Ok(m) => m.bytes,
                Err(abi::Error::ShouldWait) => break,
                Err(_) => return self.connect_failed(address, FailReason::Disconnected, now),
            };
            match q.search.response(&answer) {
                Ok(None) => {
                    let request = q.search.request();
                    let ch = q.channel.as_ref().expect("the query's channel");
                    if ch.data.write(&request, Vec::new()).is_err() {
                        return self.connect_failed(address, FailReason::Disconnected, now);
                    }
                }
                Ok(Some(records)) => return self.query_done(address, &records, now),
                Err(e) => {
                    self.log(alloc::format!("{}'s services could not be read: {e}", self.device_name(&address)));
                    return self.connect_failed(address, FailReason::NoAnswer, now);
                }
            }
        }
        if observed & signals::PEER_CLOSED != 0 && observed & signals::READABLE == 0 {
            self.connect_failed(address, FailReason::Disconnected, now);
        }
    }

    /// The device said which services it has: an audio sink, with its
    /// AVDTP, is what the computer plays on.
    fn query_done(&mut self, address: Address, records: &[sdp::ServiceRecord], now: u64) {
        let sink = records.iter().find(|r| r.classes().iter().any(|c| c.as_u16() == Some(service::AUDIO_SINK)));
        let avdtp = sink.map(|r| r.protocol_version(protocol::AVDTP).unwrap_or(AVDTP_1_0));
        let name = self.device_name(&address);
        match avdtp {
            Some(v) => self.log(alloc::format!("{name} is an audio sink (AVDTP {}.{})", v >> 8, v & 0xFF)),
            None => self.log(alloc::format!("{name} has no audio sink")),
        }
        if let Some(p) = self.paired_mut(&address) {
            p.audio = avdtp.is_some();
            p.avdtp = Some(avdtp.unwrap_or(AVDTP_1_0));
        }
        self.save();
        if let Some(i) = self.link_index(&address) {
            // Dropped, its channel closes.
            self.links[i].query = None;
        }
        self.dirty = true;
        if avdtp.is_none() {
            return self.connect_failed(address, FailReason::Unsupported, now);
        }
        self.advance(address, now);
    }

    // ---------------------------------------------------------------
    // The stream's signalling

    /// Carries out what the stream's state machine asks.
    pub fn source_events(&mut self, address: Address, now: u64) {
        loop {
            let Some(i) = self.link_index(&address) else { return };
            let Some(event) = self.links[i].source.as_mut().and_then(Source::next_event) else { return };
            match event {
                Event::Send(packet) => {
                    let sent =
                        self.links[i].signalling.as_ref().is_some_and(|s| s.data.write(&packet, Vec::new()).is_ok());
                    if !sent {
                        return self.signalling_closed(address, now);
                    }
                }
                Event::Configured(stream) => {
                    let c = stream.configuration;
                    let name = self.device_name(&address);
                    self.log(alloc::format!("{name}: {}", audio::describe(&c, c.bitpool())));
                    // Reconfigured while playing: the output starts again
                    // in the new format.
                    if self.audio.as_ref().is_some_and(|a| a.address == address && a.config != c) {
                        self.drop_audio();
                    }
                }
                Event::OpenTransport => {
                    self.open(address, Purpose::Media, now);
                }
                Event::Streaming(on) => {
                    if let Some(a) = self.audio.as_mut().filter(|a| a.address == address) {
                        a.set_streaming(on, runtime::time::now_ns());
                    }
                    self.dirty = true;
                }
                Event::Delay(d) => {
                    self.links[i].delay = Some(d);
                    if let Some(a) = self.audio.as_mut().filter(|a| a.address == address) {
                        a.delay_ns = Some(d as u64 * 100_000);
                    }
                }
                Event::Closed => {
                    let l = &mut self.links[i];
                    l.media = None;
                    if let Some(id) = l.media_opening.take() {
                        self.opening.remove(&id);
                        if let Some(c) = self.controller.as_mut() {
                            c.close_channel(id);
                        }
                    }
                    if self.audio.as_ref().is_some_and(|a| a.address == address) {
                        self.drop_audio();
                    }
                    if self.links[i].closing {
                        return self.drop_link(address, true);
                    }
                    // The device ended the stream (it plays from another
                    // source, say): it is not to be set up again unless it,
                    // or the user, asks.
                    let l = &mut self.links[i];
                    l.wanted = false;
                    l.give_up_at = None;
                    self.dirty = true;
                }
                Event::Failed(f) => {
                    let name = self.device_name(&address);
                    self.log(alloc::format!("{name}: the audio stream failed: {f:?}"));
                    let reason = match f {
                        Failure::NoSink | Failure::NoCodec => {
                            if let Some(p) = self.paired_mut(&address) {
                                p.audio = false;
                            }
                            self.save();
                            FailReason::Unsupported
                        }
                        Failure::Busy | Failure::Rejected(_) => FailReason::AudioFailed,
                        Failure::NoAnswer | Failure::BadAnswer => FailReason::NoAnswer,
                    };
                    if self.links[i].closing {
                        return self.drop_link(address, true);
                    }
                    return self.connect_failed(address, reason, now);
                }
            }
        }
    }

    /// Timers of the links.
    pub fn links_tick(&mut self, now: u64) {
        let addresses: Vec<Address> = self.links.iter().map(|l| l.address).collect();
        for address in addresses {
            let Some(i) = self.link_index(&address) else { continue };
            if let Some(s) = self.links[i].source.as_mut() {
                s.tick(now);
            }
            self.source_events(address, now);
            let Some(i) = self.link_index(&address) else { continue };
            let l = &self.links[i];
            if l.query.as_ref().is_some_and(|q| now >= q.deadline_ms) {
                self.connect_failed(address, FailReason::NoAnswer, now);
                continue;
            }
            if l.closing && now >= l.closing_deadline {
                self.drop_link(address, true);
                continue;
            }
            if l.give_up_at.is_some_and(|t| now >= t) && !l.audio_open() {
                self.connect_failed(address, FailReason::NoAnswer, now);
                continue;
            }
            if !l.wanted && l.reconnect.is_some_and(|r| now >= r.due_ms) {
                self.log(alloc::format!("connecting {} again", self.device_name(&address)));
                self.start_connecting(i, now);
                continue;
            }
            if l.initiate_at.is_some_and(|t| now >= t) {
                self.links[i].initiate_at = None;
                // The device did not set the stream up: this side does.
                let idle = self.links[i].source.as_ref().map(|s| s.state() == State::Idle);
                match idle {
                    Some(true) => {
                        if let Some(s) = self.links[i].source.as_mut() {
                            s.connect(now);
                        }
                        self.source_events(address, now);
                    }
                    Some(false) => {}
                    None => self.advance(address, now),
                }
            }
        }
    }

    // ---------------------------------------------------------------
    // The stream's audio

    /// Makes the open stream's device the audio service's output, if it is
    /// not yet (the latest stream opened, if there are several).
    pub fn ensure_audio(&mut self, now: u64) {
        if self.audio.is_some() || now < self.audio_retry_ms {
            return;
        }
        let Some(i) = self.links.iter().rposition(Link::audio_open) else { return };
        let l = &self.links[i];
        let (Some(source), Some(media)) = (l.source.as_ref(), l.media.as_ref()) else { return };
        let Some(stream) = source.stream().copied() else { return };
        let (address, streaming, mtu, delay) = (l.address, source.state() == State::Streaming, media.mtu_out, l.delay);
        let name = self.device_name(&address);
        let now_ns = runtime::time::now_ns();
        // The audio service names its output to every program.
        match Audio::attach(address, &without_address(name.clone()), stream.configuration, mtu, now_ns) {
            Ok(mut a) => {
                a.set_streaming(streaming, now_ns);
                a.delay_ns = delay.map(|d| d as u64 * 100_000);
                self.log(alloc::format!("{name} plays the computer's sound"));
                self.audio = Some(a);
                self.audio_failures = 0;
                self.dirty = true;
            }
            Err(e) => {
                // Said once; tried again quietly, less often.
                if self.audio_failures == 0 {
                    self.log(alloc::format!("{name} cannot play the computer's sound: {e}"));
                }
                self.audio_failures += 1;
                self.audio_retry_ms = now + AUDIO_RETRY_MS * self.audio_failures.min(15) as u64;
            }
        }
    }

    /// Stops the output, keeping its counts.
    pub fn drop_audio(&mut self) {
        if let Some(a) = self.audio.take() {
            self.counters.media_packets += a.sent;
            self.counters.media_dropped += a.dropped;
            self.counters.underruns += a.underrun_frames;
            self.dirty = true;
        }
    }

    /// Sends the stream's packets that are due, and starts or suspends it
    /// as the mixer has audio or not.
    pub fn audio_tick(&mut self, now: u64) {
        self.ensure_audio(now);
        let Some(address) = self.audio.as_ref().map(|a| a.address) else { return };
        let Some(i) = self.link_index(&address) else { return self.drop_audio() };
        let media = self.links[i].media.as_ref().map(|m| &m.data);
        let Some(a) = self.audio.as_mut() else { return };
        let want = a.pump(media, runtime::time::now_ns());
        let raised = a.recover(now);
        if let Some(bitpool) = raised {
            self.counters.bitrate_changes += 1;
            self.log(alloc::format!("the link is clear again: bitpool {bitpool}"));
        }
        match want {
            Want::Nothing => {}
            Want::Start => {
                if let Some(s) = self.links[i].source.as_mut() {
                    s.start(now);
                }
                self.source_events(address, now);
            }
            Want::Suspend => {
                self.log(alloc::format!("{}: nothing to play; suspending", self.device_name(&address)));
                if let Some(s) = self.links[i].source.as_mut() {
                    s.suspend(now);
                }
                self.source_events(address, now);
            }
            Want::Gone => self.drop_audio(),
        }
    }

    /// The driver dropped packets of channel `id`: the audio's bitrate
    /// falls, if it is the stream's.
    pub fn congested(&mut self, id: u32, dropped: u32, now: u64) {
        let Some(address) = self.audio.as_ref().map(|a| a.address) else { return };
        let ours = self.link_index(&address).and_then(|i| self.links[i].media.as_ref()).is_some_and(|m| m.id == id);
        if !ours {
            return;
        }
        self.counters.media_dropped += dropped as u64;
        let lowered = self.audio.as_mut().and_then(|a| a.congested(now));
        if let Some(bitpool) = lowered {
            self.counters.bitrate_changes += 1;
            self.log(alloc::format!("the link drops audio: bitpool {bitpool}"));
        }
    }
}

/// The link's audio stream's information, for diagnostics.
pub fn stream_info(b: &Bluetooth) -> Option<proto::bluetooth::StreamInfo> {
    let a = b.audio.as_ref()?;
    Some(a.info(&b.device_name(&a.address)))
}
