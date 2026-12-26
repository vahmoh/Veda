// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! A controller as the Bluetooth service's: its commands
//! ([`bluetoothdev_ctl`]) carried out through mgmt and L2CAP sockets, what
//! Linux reports turned into [`ControllerEvent`]s ([`Controller::linux_event`]),
//! and its L2CAP channels, each a socket of Linux's and a channel of Veda's
//! with the channel's SDUs between them ([`Controller::pump`]).
//!
//! A channel's SDU waits, rather than being lost, when the other side has
//! no room for it (the service's channel is full, or the link's queue),
//! but for a streaming channel's to the link: those are dropped, and
//! counted, so that the media heard stay close to the media sent.

use std::collections::VecDeque;
use std::io;
use std::os::fd::OwnedFd;
use std::time::{Duration, Instant};

use abi::signals;
use ipc::Bytes;
use proto::bluetooth::{
    Address, ChannelMode, ControllerConfig, ControllerError, ControllerEvent, ControllerInfo, ControllerStats,
    INCOMING_CHANNEL, LinkInfo, LinkKey, LinkStatus, MAX_NAME, PairingAnswer, PairingPrompt, Security,
    bluetoothdev_ctl, controller_caps, found_flags,
};
use runtime::guest::Watch;
use runtime::object::Channel;

use crate::l2cap;
use crate::mgmt::{self, Failed, Info, Message, Mgmt, addr_info, ev, op, setting, status, to_veda};

/// The most channels (open or opening) and listeners a controller keeps.
const MAX_CHANNELS: usize = 24;
const MAX_LISTENERS: usize = 8;
/// How long opening a channel may take: paging a device that is off ends
/// sooner (5 s), a device that pairs first takes longer.
const OPEN_TIMEOUT: Duration = Duration::from_secs(30);
/// How often a streaming channel's drops are told.
const CONGESTION_EVERY: Duration = Duration::from_millis(500);
/// A streaming channel's queue in the kernel (which Linux doubles): about
/// a fifth of a second of SBC at its highest quality, enough to ride out a
/// moment the radio is busy (a combined card's Wi-Fi shares its antenna),
/// little enough that what is heard stays close to what is sent.
const STREAMING_QUEUE: i32 = 8192;
/// The largest SDU taken from a socket (the most an L2CAP MTU is).
const MAX_SDU: usize = 65535;

/// A channel being opened.
struct Opening {
    id: u32,
    socket: OwnedFd,
    since: Instant,
}

/// An open channel.
pub struct Open {
    pub id: u32,
    pub socket: OwnedFd,
    /// This side's end of the channel to the service, and its watch.
    veda: Channel,
    pub watch: Watch,
    mode: ChannelMode,
    /// An SDU of the socket's the service's channel had no room for, and
    /// one of the service's the link had no room for.
    pub to_veda: Option<Vec<u8>>,
    pub to_socket: Option<Vec<u8>>,
    dropped: u32,
    told: Instant,
}

/// A socket listening on a PSM.
struct Listener {
    psm: u16,
    socket: OwnedFd,
}

/// A controller, served.
pub struct Controller {
    pub index: u16,
    pub info: ControllerInfo,
    pub mgmt: Mgmt,
    address: Address,
    powered: bool,
    /// The prompts of pairings waiting for an answer, by device.
    prompts: Vec<(Address, PairingPrompt)>,
    /// The device this side pairs with.
    pairing: Option<Address>,
    /// Whether devices that ask to pair may keep a bond, as the service
    /// last said ([`Controller::apply_bondable`]).
    bondable: bool,
    opening: Vec<Opening>,
    pub open: Vec<Open>,
    listeners: Vec<Listener>,
    next_incoming: u32,
    /// What the service is to hear, in order.
    pub out: VecDeque<ControllerEvent>,
    stats: ControllerStats,
    /// The controller went away (Linux removed it).
    pub gone: bool,
}

fn error_of(f: Failed) -> ControllerError {
    match f.0 {
        status::NOT_POWERED | status::INVALID_INDEX => ControllerError::NotReady,
        status::BUSY => ControllerError::Busy,
        status::NOT_SUPPORTED => ControllerError::NotSupported,
        status::INVALID_PARAMS => ControllerError::InvalidArgument,
        status::NOT_CONNECTED => ControllerError::NotConnected,
        _ => ControllerError::Failed,
    }
}

/// What sysfs says of controller `index`: Linux's driver and where it is
/// (`usb 3-10`).
fn describe(index: u16) -> (String, String) {
    let dir = format!("/sys/class/bluetooth/hci{index}/device");
    let driver = guest_sys::sysfs::link_name(format!("{dir}/driver")).unwrap_or_else(|| "linux".into());
    let bus = guest_sys::sysfs::link_name(format!("{dir}/subsystem")).unwrap_or_default();
    let device = guest_sys::sysfs::link_name(&dir).unwrap_or_default();
    let location = match bus.as_str() {
        // A USB interface's device: `3-10:1.0` is the device `3-10`.
        "usb" => format!("usb {}", device.split(':').next().unwrap_or(&device)),
        "pci" => format!("pci {}", device.trim_start_matches("0000:")),
        "" => String::from("virtual"),
        _ => format!("{bus} {device}"),
    };
    (driver, location)
}

/// Whether an extended inquiry response holds a complete name.
fn has_complete_name(mut eir: &[u8]) -> bool {
    while let [len, rest @ ..] = eir {
        let len = *len as usize;
        if len == 0 || rest.len() < len {
            return false;
        }
        if rest[0] == 0x09 {
            return true;
        }
        eir = &rest[len..];
    }
    false
}

impl Controller {
    /// Controller `index`, switched off, pairing with Secure Simple Pairing
    /// and Secure Connections as a computer with a display and a yes or no,
    /// neither connectable nor bondable: what the service sets up, it sets
    /// up from there.
    pub fn open(index: u16) -> io::Result<Controller> {
        let mut mgmt = Mgmt::open()?;
        let refused = |what: &str, f: Failed| io::Error::other(format!("{what}: {f}"));
        let info = mgmt.call(op::READ_INFO, index, &[])?.map_err(|f| refused("cannot read the controller", f))?;
        let info = Info::parse(&info).ok_or_else(|| io::Error::other("the controller's information is malformed"))?;
        if info.supported & setting::BREDR == 0 {
            return Err(io::Error::other("the controller has no classic Bluetooth (BR/EDR), which audio needs"));
        }
        let mut set = |code: u16, value: u8, what: &str| -> io::Result<()> {
            mgmt.call(code, index, &[value])?.map(|_| ()).map_err(|f| refused(what, f))
        };
        if info.current & setting::POWERED != 0 {
            set(op::SET_POWERED, 0, "cannot switch it off")?;
        }
        if info.supported & setting::SSP != 0 {
            set(op::SET_SSP, 1, "cannot turn Secure Simple Pairing on")?;
        }
        if info.supported & setting::SECURE_CONN != 0 {
            set(op::SET_SECURE_CONN, 1, "cannot turn Secure Connections on")?;
        }
        set(op::SET_IO_CAPABILITY, mgmt::IO_DISPLAY_YES_NO, "cannot set its IO capability")?;
        set(op::SET_BONDABLE, 0, "cannot make it unbondable")?;
        set(op::SET_CONNECTABLE, 0, "cannot make it unconnectable")?;
        let mut caps = controller_caps::BREDR;
        for (s, c) in [
            (setting::LE, controller_caps::LE),
            (setting::SSP, controller_caps::SSP),
            (setting::SECURE_CONN, controller_caps::SECURE_CONNECTIONS),
        ] {
            if info.supported & s != 0 {
                caps |= c;
            }
        }
        let (driver, location) = describe(index);
        let offered = ControllerInfo {
            driver: format!("{driver} (Linux)"),
            location,
            address: info.address,
            manufacturer: info.manufacturer,
            version: info.version,
            caps,
        };
        Ok(Controller::new(index, offered, mgmt))
    }

    /// The controller `info` describes, as [`Controller::open`] leaves it.
    fn new(index: u16, info: ControllerInfo, mgmt: Mgmt) -> Controller {
        Controller {
            index,
            address: info.address,
            info,
            mgmt,
            powered: false,
            prompts: Vec::new(),
            pairing: None,
            bondable: false,
            opening: Vec::new(),
            open: Vec::new(),
            listeners: Vec::new(),
            next_incoming: 0,
            out: VecDeque::new(),
            stats: ControllerStats::default(),
            gone: false,
        }
    }

    /// Whoever comes next starts from a controller switched off, without
    /// channels, listeners or prompts.
    pub fn reset(&mut self) {
        self.drop_channels();
        self.listeners.clear();
        self.prompts.clear();
        self.pairing = None;
        self.bondable = false;
        self.out.clear();
        for (code, value) in [(op::SET_POWERED, 0u8), (op::SET_BONDABLE, 0), (op::SET_CONNECTABLE, 0)] {
            let _ = self.mgmt.call(code, self.index, &[value]);
        }
        let _ = self.mgmt.call(op::LOAD_LINK_KEYS, self.index, &[0, 0, 0]);
        self.powered = false;
    }

    fn drop_channels(&mut self) {
        self.opening.clear();
        self.open.clear();
    }

    fn call(&mut self, code: u16, params: &[u8]) -> Result<Vec<u8>, ControllerError> {
        match self.mgmt.call(code, self.index, params) {
            Ok(Ok(r)) => Ok(r),
            Ok(Err(f)) => {
                println!("bluetooth: hci{}: command {code:#06x}: {f}", self.index);
                Err(error_of(f))
            }
            Err(e) => {
                println!("bluetooth: hci{}: command {code:#06x}: {e}", self.index);
                Err(ControllerError::Failed)
            }
        }
    }

    /// Lets a pairing make a key to keep, or not. Linux asks a device for
    /// a bond only while the controller is bondable, also when this side
    /// pairs: a key of any other pairing it takes for one of this link
    /// alone. So the controller is bondable while this side pairs, whatever
    /// the service said of the pairings that devices ask for.
    fn apply_bondable(&mut self) -> Result<(), ControllerError> {
        let on = self.bondable || self.pairing.is_some();
        self.call(op::SET_BONDABLE, &[on as u8]).map(|_| ())
    }

    /// The pairing this side asked for is over.
    fn end_pairing(&mut self) {
        if self.pairing.take().is_some() {
            // Said in the log if it fails; the next pairing or change of
            // visibility sets it again.
            let _ = self.apply_bondable();
        }
    }

    // ---------------------------------------------------------------
    // What Linux reports

    /// Turns an event of mgmt's into what the service hears.
    pub fn linux_event(&mut self, m: Message) {
        if m.index != self.index {
            return;
        }
        let p = m.params.as_slice();
        // The address an event starts with, if it is a classic device's.
        let peer = p.get(..7).filter(|a| a[6] == mgmt::BDADDR_BREDR).map(to_veda);
        let le32 = |i: usize| p.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        match m.code {
            ev::INDEX_REMOVED => self.gone = true,
            ev::NEW_SETTINGS => {
                let Some(settings) = le32(0) else { return };
                let on = settings & setting::POWERED != 0;
                if on != self.powered {
                    self.powered = on;
                    if on {
                        // Linux switched it by itself (it was reset, say),
                        // on again as visible as it was before. A failure
                        // is in the log.
                        let _ = bluetoothdev_ctl::Server::set_visibility(self, false, false, false);
                    } else {
                        self.drop_channels();
                        self.prompts.clear();
                    }
                    self.out.push_back(ControllerEvent::Powered { on });
                }
            }
            ev::DEVICE_FOUND => {
                let (Some(peer), Some(flags)) = (peer, le32(8)) else { return };
                let Some(len) = p.get(12..14).map(|l| u16::from_le_bytes([l[0], l[1]]) as usize) else { return };
                let eir = p.get(14..14 + len).unwrap_or(&[]);
                if flags & mgmt::FOUND_CONFIRM_NAME != 0 {
                    // Linux asks for the names it should find out (by asking
                    // the device, once discovery ends).
                    let mut params = addr_info(&peer).to_vec();
                    params.push(has_complete_name(eir) as u8);
                    let _ = self.mgmt.send(op::CONFIRM_NAME, self.index, &params);
                }
                let mut veda_flags = 0;
                if flags & mgmt::FOUND_LEGACY_PAIRING != 0 {
                    veda_flags |= found_flags::LEGACY_PAIRING;
                }
                if flags & mgmt::FOUND_NOT_CONNECTABLE != 0 {
                    veda_flags |= found_flags::NOT_CONNECTABLE;
                }
                self.out.push_back(ControllerEvent::DeviceFound {
                    peer,
                    rssi: p[7] as i8,
                    flags: veda_flags,
                    eir: Bytes(eir.to_vec()),
                });
            }
            ev::DISCOVERING => {
                if let Some(&on) = p.get(1) {
                    self.out.push_back(ControllerEvent::Discovering { on: on != 0 });
                }
            }
            ev::DEVICE_CONNECTED => {
                let Some(peer) = peer else { return };
                let len = p.get(11..13).map_or(0, |l| u16::from_le_bytes([l[0], l[1]]) as usize);
                let eir = p.get(13..13 + len).unwrap_or(&[]);
                self.out.push_back(ControllerEvent::Connected { peer, eir: Bytes(eir.to_vec()) });
            }
            ev::DEVICE_DISCONNECTED => {
                let (Some(peer), Some(&reason)) = (peer, p.get(7)) else { return };
                self.prompts.retain(|(a, _)| *a != peer);
                self.out.push_back(ControllerEvent::Disconnected { peer, reason: mgmt::disconnect_reason(reason) });
            }
            ev::CONNECT_FAILED => {
                let (Some(peer), Some(&s)) = (peer, p.get(7)) else { return };
                self.out.push_back(ControllerEvent::ConnectFailed { peer, status: mgmt::link_status(s) });
            }
            ev::PIN_CODE_REQUEST => {
                let (Some(peer), Some(&secure)) = (peer, p.get(7)) else { return };
                self.prompt(peer, PairingPrompt::Pin { secure: secure != 0 });
            }
            ev::USER_CONFIRM_REQUEST => {
                let (Some(peer), Some(&hint), Some(passkey)) = (peer, p.get(7), le32(8)) else { return };
                self.prompt(peer, PairingPrompt::Confirm { passkey, just_works: hint != 0 });
            }
            ev::USER_PASSKEY_REQUEST => {
                let Some(peer) = peer else { return };
                self.prompt(peer, PairingPrompt::Passkey {});
            }
            ev::PASSKEY_NOTIFY => {
                let (Some(peer), Some(passkey), Some(&entered)) = (peer, le32(7), p.get(11)) else { return };
                self.prompt(peer, PairingPrompt::Display { passkey, entered });
            }
            ev::AUTH_FAILED => {
                let (Some(peer), Some(&s)) = (peer, p.get(7)) else { return };
                self.prompts.retain(|(a, _)| *a != peer);
                self.out.push_back(ControllerEvent::AuthenticationFailed { peer, status: mgmt::link_status(s) });
            }
            ev::NEW_LINK_KEY => {
                // The hint to store it, then the key: its address, type,
                // value and PIN's length.
                let Some(k) = p.get(1..1 + 7 + 1 + 16 + 1).filter(|k| k[6] == mgmt::BDADDR_BREDR) else { return };
                let mut value = [0u8; 16];
                value.copy_from_slice(&k[8..24]);
                let key = LinkKey { peer: to_veda(&k[..6]), kind: k[7], value, pin_length: k[24] };
                self.out.push_back(ControllerEvent::NewKey { key, store: p[0] != 0 });
            }
            ev::DEVICE_UNPAIRED => {
                if let Some(peer) = peer {
                    self.out.push_back(ControllerEvent::Unpaired { peer });
                }
            }
            ev::CMD_COMPLETE | ev::CMD_STATUS => {
                // Pair Device's answer is the end of the pairing; the others
                // are those of commands sent without waiting.
                if let Some((op::PAIR_DEVICE, s, rest)) = m.answer() {
                    let peer = rest.get(..6).map(to_veda).or(self.pairing);
                    self.end_pairing();
                    if let Some(peer) = peer {
                        self.prompts.retain(|(a, _)| *a != peer);
                        self.out.push_back(ControllerEvent::Paired { peer, status: mgmt::link_status(s) });
                    }
                }
            }
            ev::CONTROLLER_ERROR => {
                println!("bluetooth: hci{}: controller error {:#04x}", self.index, p.first().copied().unwrap_or(0));
            }
            _ => {}
        }
    }

    fn prompt(&mut self, peer: Address, prompt: PairingPrompt) {
        self.prompts.retain(|(a, _)| *a != peer);
        self.prompts.push((peer, prompt));
        self.out.push_back(ControllerEvent::Prompt { peer, prompt });
    }

    // ---------------------------------------------------------------
    // Channels

    /// The channels' sockets are polled: what each is waited for. Opening
    /// ones until writable, listeners until they have one, open ones as
    /// what they hold allows.
    pub fn pollable(&self) -> Vec<(&OwnedFd, rustix::event::PollFlags)> {
        use rustix::event::PollFlags;
        let mut v: Vec<(&OwnedFd, PollFlags)> = Vec::new();
        v.extend(self.opening.iter().map(|o| (&o.socket, PollFlags::OUT)));
        v.extend(self.listeners.iter().map(|l| (&l.socket, PollFlags::IN)));
        for o in &self.open {
            let mut f = PollFlags::empty();
            if o.to_veda.is_none() {
                f |= PollFlags::IN;
            }
            if o.to_socket.is_some() {
                f |= PollFlags::OUT;
            }
            v.push((&o.socket, f));
        }
        v
    }

    /// Whether an SDU waits for the service's channel to have room: then
    /// the loop looks again soon, as nothing says when it has.
    pub fn holding(&self) -> bool {
        self.open.iter().any(|o| o.to_veda.is_some())
    }

    /// Moves what can move: channels that opened or failed, channels that
    /// came in, SDUs both ways; closes what closed on either side. The
    /// channels whose watches `poll` found ready are in `woken`, by id (a
    /// command may have closed others meanwhile).
    pub fn pump(&mut self, woken: &[u32]) {
        let now = Instant::now();
        // Channels being opened.
        let mut i = 0;
        while i < self.opening.len() {
            let o = &self.opening[i];
            let writable = rustix::event::poll(
                &mut [rustix::event::PollFd::new(&o.socket, rustix::event::PollFlags::OUT)],
                guest_sys::poll_timeout(0).as_ref(),
            )
            .unwrap_or(0)
                > 0;
            if !writable && now.duration_since(o.since) < OPEN_TIMEOUT {
                i += 1;
                continue;
            }
            let o = self.opening.remove(i);
            let result = if writable { l2cap::opened(&o.socket) } else { Err(LinkStatus::Timeout) };
            match result.and_then(|()| self.adopt(o.id, o.socket, now).map_err(|_| LinkStatus::Failed)) {
                Ok((data, mtu_in, mtu_out)) => {
                    self.out.push_back(ControllerEvent::ChannelOpened { id: o.id, data, mtu_in, mtu_out });
                }
                Err(status) => self.out.push_back(ControllerEvent::ChannelFailed { id: o.id, status }),
            }
        }
        // Channels coming in.
        for l in 0..self.listeners.len() {
            loop {
                let accepted = match l2cap::accept(&self.listeners[l].socket) {
                    Ok(Some(a)) => a,
                    Ok(None) => break,
                    Err(e) => {
                        println!("bluetooth: hci{}: cannot accept a channel: {e}", self.index);
                        break;
                    }
                };
                let (socket, peer) = accepted;
                if self.opening.len() + self.open.len() >= MAX_CHANNELS {
                    println!("bluetooth: hci{}: too many channels; refusing one", self.index);
                    continue;
                }
                let id = INCOMING_CHANNEL | (self.next_incoming & !INCOMING_CHANNEL);
                self.next_incoming = self.next_incoming.wrapping_add(1);
                let psm = self.listeners[l].psm;
                match self.adopt(id, socket, now) {
                    Ok((data, mtu_in, mtu_out)) => {
                        self.out.push_back(ControllerEvent::ChannelIncoming { id, peer, psm, data, mtu_in, mtu_out })
                    }
                    Err(e) => println!("bluetooth: hci{}: cannot take a channel: {e}", self.index),
                }
            }
        }
        // Open channels.
        let mut buf = vec![0u8; MAX_SDU];
        let mut closed = Vec::new();
        for (i, o) in self.open.iter_mut().enumerate() {
            let ready = woken.contains(&o.id);
            if !move_sdus(o, ready, &mut buf, &mut self.stats) {
                closed.push(i);
                continue;
            }
            if o.dropped > 0 && now.duration_since(o.told) >= CONGESTION_EVERY {
                self.out.push_back(ControllerEvent::Congested { id: o.id, dropped: o.dropped });
                o.dropped = 0;
                o.told = now;
            }
        }
        for i in closed.into_iter().rev() {
            // Dropping it closes the socket and the service's channel.
            self.open.remove(i);
        }
        self.stats.channels = (self.opening.len() + self.open.len()) as u32;
    }

    /// Makes `socket` an open channel `id`: the service's channel to it,
    /// and its MTUs.
    fn adopt(&mut self, id: u32, socket: OwnedFd, now: Instant) -> io::Result<(Channel, u16, u16)> {
        let (mtu_in, mtu_out) = l2cap::mtus(&socket)?;
        let (veda, theirs) = Channel::create().map_err(|e| io::Error::other(format!("{e:?}")))?;
        let watch = Watch::new(veda.raw(), signals::READABLE | signals::PEER_CLOSED)
            .map_err(|e| io::Error::other(format!("cannot watch the channel: {e:?}")))?;
        self.open.push(Open {
            id,
            socket,
            veda,
            watch,
            mode: ChannelMode::Reliable,
            to_veda: None,
            to_socket: None,
            dropped: 0,
            told: now,
        });
        Ok((theirs, mtu_in, mtu_out))
    }
}

/// Moves one open channel's SDUs: from its socket to the service, and, if
/// its watch was `ready`, from the service to its socket. False once the
/// channel is over (either side closed it, or it failed).
fn move_sdus(o: &mut Open, ready: bool, buf: &mut [u8], stats: &mut ControllerStats) -> bool {
    use rustix::net::{RecvFlags, SendFlags, recv, send};
    // What the service's channel had no room for, first.
    if let Some(sdu) = o.to_veda.take() {
        match o.veda.write(&sdu, Vec::new()) {
            Ok(()) => stats.sdus_received += 1,
            Err(abi::Error::ShouldWait) => o.to_veda = Some(sdu),
            Err(_) => return false,
        }
    }
    while o.to_veda.is_none() {
        match recv(&o.socket, &mut *buf, RecvFlags::DONTWAIT) {
            // A seqpacket socket reads nothing once the channel is closed.
            Ok((0, _)) => return false,
            Ok((n, _)) => match o.veda.write(&buf[..n], Vec::new()) {
                Ok(()) => stats.sdus_received += 1,
                Err(abi::Error::ShouldWait) => o.to_veda = Some(buf[..n].to_vec()),
                Err(_) => return false,
            },
            Err(rustix::io::Errno::AGAIN) => break,
            Err(_) => return false,
        }
    }
    // The service's SDUs.
    match o.watch.take(ready) {
        Ok(Some(seen)) if seen & signals::PEER_CLOSED != 0 && seen & signals::READABLE == 0 => return false,
        Ok(_) => {}
        // The watch failed: the channel cannot go on.
        Err(_) => return false,
    }
    if let Some(sdu) = o.to_socket.take() {
        match send(&o.socket, &sdu, SendFlags::DONTWAIT) {
            Ok(_) => stats.sdus_sent += 1,
            Err(rustix::io::Errno::AGAIN) => {
                o.to_socket = Some(sdu);
                return true;
            }
            Err(_) => return false,
        }
    }
    loop {
        let msg = match o.veda.read() {
            Ok(m) => m,
            Err(abi::Error::ShouldWait) => return true,
            Err(_) => return false,
        };
        match send(&o.socket, &msg.bytes, SendFlags::DONTWAIT) {
            Ok(_) => stats.sdus_sent += 1,
            Err(rustix::io::Errno::AGAIN) => match o.mode {
                ChannelMode::Reliable => {
                    o.to_socket = Some(msg.bytes);
                    return true;
                }
                ChannelMode::Streaming => {
                    o.dropped += 1;
                    stats.sdus_dropped += 1;
                }
            },
            Err(_) => return false,
        }
    }
}

impl bluetoothdev_ctl::Server for Controller {
    fn set_powered(&mut self, on: bool) -> Result<(), ControllerError> {
        if !on {
            self.drop_channels();
            self.listeners.clear();
            self.prompts.clear();
        } else if !self.powered {
            // What Linux was told before it keeps while the controller is
            // off, which would come on as visible as it was then.
            self.set_visibility(false, false, false)?;
        }
        self.call(op::SET_POWERED, &[on as u8])?;
        if on != self.powered {
            self.powered = on;
        }
        Ok(())
    }

    fn configure(&mut self, config: ControllerConfig) -> Result<(), ControllerError> {
        if config.name.len() > MAX_NAME || config.services.len() > 16 {
            return Err(ControllerError::InvalidArgument);
        }
        // The name, then a short one (the first ten bytes that end a
        // character), each NUL-terminated.
        let mut params = vec![0u8; 249 + 11];
        params[..config.name.len()].copy_from_slice(config.name.as_bytes());
        let mut short = config.name.len().min(10);
        while !config.name.is_char_boundary(short) {
            short -= 1;
        }
        params[249..249 + short].copy_from_slice(&config.name.as_bytes()[..short]);
        self.call(op::SET_LOCAL_NAME, &params)?;
        self.call(op::SET_DEV_CLASS, &[config.major_class & 0x1F, config.minor_class << 2])?;
        // Every UUID out (a UUID of zeros), then those offered.
        self.call(op::REMOVE_UUID, &[0; 16])?;
        for s in &config.services {
            let mut params = bluetooth_uuid(s.uuid).to_vec();
            params.push(s.class_hint);
            self.call(op::ADD_UUID, &params)?;
        }
        Ok(())
    }

    fn set_visibility(&mut self, connectable: bool, discoverable: bool, bondable: bool) -> Result<(), ControllerError> {
        // Discoverable takes connectable: not connectable any more, a
        // controller is not discoverable either, and Linux refuses to be
        // told so.
        let connectable = connectable || discoverable;
        self.call(op::SET_CONNECTABLE, &[connectable as u8])?;
        if connectable {
            self.call(op::SET_DISCOVERABLE, &[discoverable as u8, 0, 0])?;
        }
        self.bondable = bondable;
        self.apply_bondable()
    }

    fn discover(&mut self, on: bool) -> Result<(), ControllerError> {
        let code = if on { op::START_DISCOVERY } else { op::STOP_DISCOVERY };
        match self.call(code, &[mgmt::DISCOVER_BREDR]) {
            // Already as asked.
            Ok(_) | Err(ControllerError::Busy) => Ok(()),
            Err(_) if !on => Ok(()),
            Err(e) => Err(e),
        }
    }

    fn load_keys(&mut self, keys: Vec<LinkKey>) -> Result<(), ControllerError> {
        if keys.len() > 256 {
            return Err(ControllerError::InvalidArgument);
        }
        let mut params = vec![0u8];
        params.extend_from_slice(&(keys.len() as u16).to_le_bytes());
        for k in &keys {
            params.extend_from_slice(&addr_info(&k.peer));
            params.push(k.kind);
            params.extend_from_slice(&k.value);
            params.push(k.pin_length);
        }
        let r = self.call(op::LOAD_LINK_KEYS, &params).map(|_| ());
        zeroize(&mut params);
        r
    }

    fn allow(&mut self, peer: Address, allowed: bool) -> Result<(), ControllerError> {
        let mut params = addr_info(&peer).to_vec();
        if allowed {
            params.push(mgmt::ACTION_ALLOW_INCOMING);
            self.call(op::ADD_DEVICE, &params).map(|_| ())
        } else {
            match self.call(op::REMOVE_DEVICE, &params) {
                Ok(_) | Err(ControllerError::InvalidArgument) => Ok(()),
                Err(e) => Err(e),
            }
        }
    }

    fn pair(&mut self, peer: Address) -> Result<(), ControllerError> {
        if self.pairing.is_some() {
            return Err(ControllerError::Busy);
        }
        self.pairing = Some(peer);
        let mut params = addr_info(&peer).to_vec();
        params.push(mgmt::IO_DISPLAY_YES_NO);
        // Its answer is the pairing's end (`linux_event`).
        let begun = self
            .apply_bondable()
            .and_then(|()| self.mgmt.send(op::PAIR_DEVICE, self.index, &params).map_err(|_| ControllerError::Failed));
        if begun.is_err() {
            self.end_pairing();
        }
        begun
    }

    fn answer(&mut self, peer: Address, answer: PairingAnswer) -> Result<(), ControllerError> {
        let Some(at) = self.prompts.iter().position(|(a, _)| *a == peer) else {
            return Err(ControllerError::InvalidArgument);
        };
        let prompt = self.prompts[at].1;
        let a = addr_info(&peer).to_vec();
        let (code, mut params) = match (&answer, prompt) {
            (PairingAnswer::Accept {}, PairingPrompt::Confirm { .. }) => (op::USER_CONFIRM_REPLY, a),
            (PairingAnswer::Reject {}, PairingPrompt::Confirm { .. }) => (op::USER_CONFIRM_NEG_REPLY, a),
            (PairingAnswer::Pin { pin }, PairingPrompt::Pin { secure }) => {
                if !proto::bluetooth::valid_pin(pin, secure) {
                    return Err(ControllerError::InvalidArgument);
                }
                let mut p = a;
                p.push(pin.len() as u8);
                let mut code = [0u8; 16];
                code[..pin.len()].copy_from_slice(pin.as_bytes());
                p.extend_from_slice(&code);
                zeroize(&mut code);
                (op::PIN_CODE_REPLY, p)
            }
            (PairingAnswer::Reject {}, PairingPrompt::Pin { .. }) => (op::PIN_CODE_NEG_REPLY, a),
            (PairingAnswer::Passkey { passkey }, PairingPrompt::Passkey {}) if *passkey <= 999_999 => {
                let mut p = a;
                p.extend_from_slice(&passkey.to_le_bytes());
                (op::USER_PASSKEY_REPLY, p)
            }
            (PairingAnswer::Reject {}, PairingPrompt::Passkey {}) => (op::USER_PASSKEY_NEG_REPLY, a),
            (PairingAnswer::Reject {}, PairingPrompt::Display { .. }) => (op::CANCEL_PAIR_DEVICE, a),
            _ => return Err(ControllerError::InvalidArgument),
        };
        self.prompts.remove(at);
        let r = self.call(code, &params).map(|_| ());
        zeroize(&mut params);
        r
    }

    fn cancel_pairing(&mut self, peer: Address) -> Result<(), ControllerError> {
        self.prompts.retain(|(a, _)| *a != peer);
        match self.call(op::CANCEL_PAIR_DEVICE, &addr_info(&peer)) {
            Ok(_) | Err(ControllerError::InvalidArgument) => Ok(()),
            Err(e) => Err(e),
        }
    }

    fn unpair(&mut self, peer: Address) -> Result<(), ControllerError> {
        let mut params = addr_info(&peer).to_vec();
        params.push(1);
        match self.call(op::UNPAIR_DEVICE, &params) {
            Ok(_) => Ok(()),
            // Not paired here already.
            Err(ControllerError::Failed | ControllerError::InvalidArgument) => Ok(()),
            Err(e) => Err(e),
        }
    }

    fn disconnect(&mut self, peer: Address) -> Result<(), ControllerError> {
        match self.call(op::DISCONNECT, &addr_info(&peer)) {
            Ok(_) | Err(ControllerError::NotConnected) => Ok(()),
            Err(e) => Err(e),
        }
    }

    fn listen(&mut self, psm: u16, security: Security) -> Result<(), ControllerError> {
        if self.listeners.iter().any(|l| l.psm == psm) {
            return Ok(());
        }
        if self.listeners.len() >= MAX_LISTENERS {
            return Err(ControllerError::LimitReached);
        }
        let socket = l2cap::listener(&self.address, psm, security).map_err(|e| {
            println!("bluetooth: hci{}: cannot listen on PSM {psm:#06x}: {e}", self.index);
            ControllerError::Failed
        })?;
        self.listeners.push(Listener { psm, socket });
        Ok(())
    }

    fn open_channel(&mut self, id: u32, peer: Address, psm: u16, security: Security) -> Result<(), ControllerError> {
        if id & INCOMING_CHANNEL != 0 || self.has_channel(id) {
            return Err(ControllerError::InvalidArgument);
        }
        if self.opening.len() + self.open.len() >= MAX_CHANNELS {
            return Err(ControllerError::LimitReached);
        }
        if !self.powered {
            return Err(ControllerError::NotReady);
        }
        let socket = l2cap::open(&self.address, &peer, psm, security).map_err(|e| {
            println!("bluetooth: hci{}: cannot open a channel to PSM {psm:#06x}: {e}", self.index);
            ControllerError::Failed
        })?;
        self.opening.push(Opening { id, socket, since: Instant::now() });
        Ok(())
    }

    fn close_channel(&mut self, id: u32) -> Result<(), ControllerError> {
        self.opening.retain(|o| o.id != id);
        self.open.retain(|o| o.id != id);
        Ok(())
    }

    fn set_mode(&mut self, id: u32, mode: ChannelMode) -> Result<(), ControllerError> {
        let o = self.open.iter_mut().find(|o| o.id == id).ok_or(ControllerError::InvalidArgument)?;
        if mode == ChannelMode::Streaming {
            l2cap::set_send_buffer(&o.socket, STREAMING_QUEUE).map_err(|_| ControllerError::Failed)?;
        }
        o.mode = mode;
        Ok(())
    }

    fn link_info(&mut self, peer: Address) -> Result<LinkInfo, ControllerError> {
        let r = self.call(op::GET_CONN_INFO, &addr_info(&peer))?;
        // Its address, then the received signal and the transmit power.
        match r.get(7..9) {
            Some(&[rssi, tx]) => Ok(LinkInfo { rssi: rssi as i8, tx_power: tx as i8 }),
            _ => Err(ControllerError::Failed),
        }
    }

    fn stats(&mut self) -> ControllerStats {
        self.stats
    }
}

impl Controller {
    fn has_channel(&self, id: u32) -> bool {
        self.opening.iter().any(|o| o.id == id) || self.open.iter().any(|o| o.id == id)
    }
}

/// The SIG's 16-bit UUID `v` in full, least significant byte first, as
/// mgmt takes it.
fn bluetooth_uuid(v: u16) -> [u8; 16] {
    let mut be = [0, 0, 0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0x80, 0x5F, 0x9B, 0x34, 0xFB];
    be[2..4].copy_from_slice(&v.to_be_bytes());
    be.reverse();
    be
}

/// Clears a buffer that held a key or a PIN, in a way the compiler keeps.
fn zeroize(buf: &mut [u8]) {
    for b in buf.iter_mut() {
        // SAFETY: `b` is a valid, exclusive reference.
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use proto::bluetooth::bluetoothdev_ctl::Server;
    use rustix::net::{RecvFlags, SendFlags, recv, send};

    use super::*;

    const HEADPHONES: Address = [0x00, 0x1B, 0x66, 0xAA, 0xBB, 0xCC];

    /// What Linux keeps of a controller, on or off.
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    struct Kept {
        powered: bool,
        connectable: bool,
        discoverable: bool,
        bondable: bool,
    }

    /// Linux's end of the management interface, as far as these tests go
    /// (`net/bluetooth/mgmt.c`).
    struct Linux {
        socket: Arc<OwnedFd>,
        kept: Arc<Mutex<Kept>>,
    }

    impl Linux {
        /// A controller, switched on, and Linux behind it, which answers
        /// every command but Pair Device at once.
        fn with_controller() -> (Linux, Controller) {
            let (mgmt, socket) = Mgmt::pair();
            let info = ControllerInfo {
                driver: "test".into(),
                location: "virtual".into(),
                address: [0x02; 6],
                manufacturer: 0,
                version: 12,
                caps: controller_caps::BREDR,
            };
            let linux = Linux { socket: Arc::new(socket), kept: Arc::default() };
            let (socket, kept) = (linux.socket.clone(), linux.kept.clone());
            std::thread::spawn(move || {
                let mut buf = [0u8; 512];
                while let Ok((n @ 1.., _)) = recv(&*socket, &mut buf, RecvFlags::empty()) {
                    let m = Message::parse(&buf[..n]).expect("a command");
                    if m.code != op::PAIR_DEVICE {
                        let status = kept.lock().unwrap().command(&m);
                        answer(&socket, m.code, status, &[]);
                    }
                }
            });
            let mut c = Controller::new(0, info, mgmt);
            c.set_powered(true).expect("switched on");
            (linux, c)
        }

        fn kept(&self) -> Kept {
            *self.kept.lock().unwrap()
        }

        /// The pairing asked for ends well, with a key; what `c` then has
        /// for the service.
        fn paired(&self, c: &mut Controller, peer: &Address) -> Vec<ControllerEvent> {
            let mut key = vec![self.kept().bondable as u8];
            key.extend_from_slice(&addr_info(peer));
            key.extend_from_slice(&[4; 1 + 16 + 1]);
            event(&self.socket, ev::NEW_LINK_KEY, &key);
            answer(&self.socket, op::PAIR_DEVICE, status::SUCCESS, &addr_info(peer));
            c.mgmt.events().expect("events").into_iter().for_each(|m| c.linux_event(m));
            c.out.drain(..).collect()
        }
    }

    fn event(socket: &OwnedFd, code: u16, params: &[u8]) {
        let m = Message { code, index: 0, params: params.to_vec() }.encode();
        send(socket, &m, SendFlags::NOSIGNAL).expect("an event sent");
    }

    fn answer(socket: &OwnedFd, code: u16, status: u8, rest: &[u8]) {
        event(socket, ev::CMD_COMPLETE, &[&code.to_le_bytes()[..], &[status], rest].concat());
    }

    impl Kept {
        /// Carries a command out; its status.
        fn command(&mut self, m: &Message) -> u8 {
            let on = m.params.first() == Some(&1);
            match m.code {
                op::SET_POWERED => self.powered = on,
                op::SET_BONDABLE => self.bondable = on,
                op::SET_CONNECTABLE => {
                    self.connectable = on;
                    self.discoverable &= on;
                }
                op::SET_DISCOVERABLE if !self.connectable => return status::REJECTED,
                op::SET_DISCOVERABLE => self.discoverable = on,
                _ => {}
            }
            status::SUCCESS
        }
    }

    const UNSEEN: Kept = Kept { powered: true, connectable: false, discoverable: false, bondable: false };
    const VISIBLE: Kept = Kept { powered: true, connectable: true, discoverable: true, bondable: true };

    /// Whether the service hears of a key of `peer`'s to keep, and then of
    /// its pairing's good end.
    fn bonded(events: &[ControllerEvent], peer: &Address) -> bool {
        matches!(events, [
            ControllerEvent::NewKey { key, store: true },
            ControllerEvent::Paired { peer: paired, status: LinkStatus::Success },
        ] if key.peer == *peer && paired == peer)
    }

    #[test]
    fn a_pairing_asked_for_here_makes_a_key_to_keep() {
        let (linux, mut c) = Linux::with_controller();
        for _ in 0..2 {
            assert_eq!(c.pair(HEADPHONES), Ok(()));
            assert_eq!(linux.kept(), Kept { bondable: true, ..UNSEEN });
            assert_eq!(c.pair([0x44; 6]), Err(ControllerError::Busy));
            assert!(bonded(&linux.paired(&mut c, &HEADPHONES), &HEADPHONES));
            // No device that asks to pair gets one then.
            assert_eq!(linux.kept(), UNSEEN);
        }
    }

    #[test]
    fn pairing_and_visibility_do_not_end_each_other() {
        let (linux, mut c) = Linux::with_controller();
        // Visible, then paired with: visible still.
        assert_eq!(c.set_visibility(true, true, true), Ok(()));
        assert_eq!(c.pair(HEADPHONES), Ok(()));
        assert!(bonded(&linux.paired(&mut c, &HEADPHONES), &HEADPHONES));
        assert_eq!(linux.kept(), VISIBLE);
        // Not visible any more while it pairs: the key is one to keep.
        assert_eq!(c.pair(HEADPHONES), Ok(()));
        assert_eq!(c.set_visibility(false, false, false), Ok(()));
        assert!(bonded(&linux.paired(&mut c, &HEADPHONES), &HEADPHONES));
        assert_eq!(linux.kept(), UNSEEN);
        // Visible from then on, for as long as the service says.
        assert_eq!(c.pair(HEADPHONES), Ok(()));
        assert_eq!(c.set_visibility(true, true, true), Ok(()));
        assert!(bonded(&linux.paired(&mut c, &HEADPHONES), &HEADPHONES));
        assert_eq!(linux.kept(), VISIBLE);
    }

    #[test]
    fn a_controller_comes_on_unseen() {
        let (linux, mut c) = Linux::with_controller();
        assert_eq!(linux.kept(), UNSEEN);
        assert_eq!(c.set_visibility(true, true, true), Ok(()));
        assert_eq!(linux.kept(), VISIBLE);
        assert_eq!(c.set_powered(false), Ok(()));
        assert_eq!(c.set_powered(true), Ok(()));
        assert_eq!(linux.kept(), UNSEEN);
        // Connectable alone, and back.
        assert_eq!(c.set_visibility(true, false, false), Ok(()));
        assert_eq!(linux.kept(), Kept { connectable: true, ..UNSEEN });
        assert_eq!(c.set_visibility(false, false, false), Ok(()));
        assert_eq!(linux.kept(), UNSEEN);
        // Off and on again without having been asked: the service hears of
        // both, and takes the controller for unseen from the first on.
        assert_eq!(c.set_visibility(true, true, true), Ok(()));
        for settings in [0, setting::POWERED] {
            event(&linux.socket, ev::NEW_SETTINGS, &settings.to_le_bytes());
        }
        c.mgmt.events().expect("events").into_iter().for_each(|m| c.linux_event(m));
        assert!(matches!(
            c.out.make_contiguous(),
            [ControllerEvent::Powered { on: false }, ControllerEvent::Powered { on: true },]
        ));
        assert_eq!(linux.kept(), UNSEEN);
    }

    #[test]
    fn names_are_found_in_inquiry_responses() {
        assert!(has_complete_name(&[2, 0x01, 0x06, 5, 0x09, b'B', b'o', b's', b'e']));
        assert!(!has_complete_name(&[4, 0x08, b'B', b'o', b's']));
        assert!(!has_complete_name(&[9, 0x09, b'B']));
        assert!(!has_complete_name(&[]));
    }

    #[test]
    fn uuids_are_given_as_mgmt_takes_them() {
        let u = bluetooth_uuid(0x110A);
        assert_eq!(&u[12..16], &[0x0A, 0x11, 0x00, 0x00]);
        assert_eq!(&u[..4], &[0xFB, 0x34, 0x9B, 0x5F]);
    }
}
