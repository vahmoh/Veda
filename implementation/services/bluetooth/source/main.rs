// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! `bluetooth` — the Bluetooth service.
//!
//! * Drivers offer their controllers through `bluetoothdev`: Linux's, in the
//!   driver VM (`implementation/guests/linux/bluetooth`), are the host's
//!   lower layers (HCI, the links, L2CAP, the controller's pairing). The
//!   service gives them commands and takes their events; each L2CAP channel
//!   it opens or takes is a channel of its own, one SDU a message.
//! * The service decides the rest with `bluetooth`: whether Bluetooth is on,
//!   what to look for and pair with, the answers to pairing's prompts
//!   (Settings asks the user; legacy audio devices get their usual PIN),
//!   which devices may connect (the paired ones; others only while the
//!   computer is visible), the keys (kept here, loaded into the controller
//!   at every attach), and the profiles: SDP (its server, and the questions
//!   it asks a device), AVDTP and A2DP. A paired sink's stream is an output
//!   device of the audio service: connected headphones play the computer's
//!   sound, in SBC.
//! * Applications (Settings, the desktop, the agent, the Terminal) use the
//!   `bluetooth` protocol, by who they are (`bluetoothd::rights`).
//!
//! A device that loses its link (out of range) is connected again, less
//! often each time, then left to come back by itself, as paired headphones
//! do when they are switched on. A driver that stops answering is dropped
//! rather than hanging the service, and if the service exits, `init`
//! restarts it and the driver offers the controller again.
//!
//! Everything runs on one thread around a single wait, which wakes for the
//! audio's packets too, a few dozen a second while a stream plays.

#![no_std]
#![no_main]

extern crate alloc;

mod api;
mod audio;
mod controller;
mod link;
mod pairing;
mod store;

use alloc::collections::{BTreeMap, VecDeque};
use alloc::string::String;
use alloc::vec::Vec;

use abi::signals;
use bluetooth::class::Class;
use bluetooth::eir::Eir;
use bluetooth::sdp;
use bluetooth::store::Settings;
use bluetooth::uuid::service;
use bluetoothd::devices::{self, Devices};
use bluetoothd::rights::{Rights, room};
use files::fs::Fs;
use ipc::{Decode, WaitSet};
use proto::bluetooth::{
    AdapterState, Address, BLUETOOTH_EVENT, BluetoothCounters, BluetoothEvent, BluetoothStatus, CONTROLLER_EVENT,
    ControllerConfig, ControllerError, ControllerEvent, ControllerInfo, DeviceInfo, DeviceKind, DeviceState, LinkKey,
    LogEntry, OfferedService, Security, bluetooth as api_proto, bluetoothdev, controller_caps, format_address,
};
use runtime::object::Channel;
use runtime::println;

use audio::Audio;
use controller::Controller;
use link::{Link, Purpose};
use pairing::Pairing;

runtime::entry!(main);

/// Lines kept in the service's log.
const LOG_LINES: usize = 200;
/// Status watchers, of all processes and of one, and clients' connections;
/// of each, what only system services may take.
const MAX_WATCHERS: usize = 32;
const MAX_WATCHERS_PER_PROCESS: usize = 4;
const MAX_CLIENTS: usize = 64;
const MAX_CLIENTS_PER_PROCESS: usize = 8;
const RESERVED_WATCHERS: usize = 8;
const RESERVED_CLIENTS: usize = 16;
/// Requests handled per client per pass of the loop.
const CLIENT_BUDGET: usize = 16;
/// Drivers whose attach has not come yet.
const MAX_PENDING_CONTROLLERS: usize = 4;
/// How long a search and visibility last, unless asked for again.
pub const DISCOVERY_MS: u64 = 120_000;
pub const VISIBILITY_MS: u64 = 180_000;
/// SDP sessions devices hold with this computer's server at once, and how
/// long one may stay quiet.
const MAX_SDP_SESSIONS: usize = 8;
const SDP_IDLE_MS: u64 = 30_000;
/// While audio plays, how long the search rests between inquiries, which
/// take the radio's time from the stream.
const DISCOVERY_REST_MS: u64 = 20_000;
/// How soon switching the controller is tried again after it failed.
const POWER_RETRY_MS: u64 = 5_000;
/// The name the computer has, unless the user gives it another.
pub const DEFAULT_NAME: &str = "Veda";
/// This computer's class: a computer of no particular kind.
const MAJOR_CLASS: u8 = bluetooth::class::major::COMPUTER;
const MINOR_CLASS: u8 = 0;
/// The audio source's service, with the Capturing bit A2DP has a source
/// set (A2DP 5.5.1).
pub const AUDIO_SOURCE: OfferedService = OfferedService { uuid: service::AUDIO_SOURCE, class_hint: 0x08 };

pub fn now_ms() -> u64 {
    runtime::time::now_ns() / 1_000_000
}

/// An application's connection.
struct Client {
    channel: Channel,
    /// Its process.
    owner: u64,
    rights: Rights,
}

/// A status watcher.
struct Watcher {
    channel: Channel,
    owner: u64,
    /// Sees addresses.
    inspect: bool,
}

/// A device's session with this computer's SDP server.
struct SdpSession {
    data: Channel,
    mtu_out: u16,
    last_ms: u64,
}

/// What a wait woke for.
#[derive(Clone, Copy)]
enum Wake {
    DriverListener,
    ApiListener,
    Controller,
    PendingController(u64),
    Client(u64),
    Signalling(Address),
    Media(Address),
    Query(Address),
    SdpSession(usize),
    AudioData,
    AudioService,
}

pub struct Bluetooth {
    dev_listener: Channel,
    api_listener: Channel,
    /// Driver connections waiting for their `attach`.
    pending_controllers: BTreeMap<u64, Channel>,
    clients: BTreeMap<u64, Client>,
    watchers: Vec<Watcher>,
    next_key: u64,
    fs: Fs,
    pub settings: Settings,
    pub devices: Devices,
    pub controller: Option<Controller>,
    pub links: Vec<Link>,
    pub pairing: Option<Pairing>,
    /// The clients that ask to look for devices and to be visible, and
    /// until when.
    pub discovery: Vec<(u64, u64)>,
    pub visibility: Vec<(u64, u64)>,
    /// Looking for devices, as the controller says, and when the last
    /// inquiry ended; visible, as it was set.
    pub discovering: bool,
    discovery_ended_ms: u64,
    /// When a search that could not start is tried again.
    discovery_retry_ms: u64,
    pub visible: bool,
    pub audio: Option<Audio>,
    /// When attaching to the audio service may be tried again.
    pub audio_retry_ms: u64,
    sdp_server: sdp::Server,
    sdp_sessions: Vec<SdpSession>,
    pub counters: BluetoothCounters,
    log: VecDeque<LogEntry>,
    last_status: Option<BluetoothStatus>,
    /// The devices as watchers last saw them, by id.
    shown: BTreeMap<u32, DeviceInfo>,
    /// Something a device's information shows may have changed.
    pub dirty: bool,
    /// The channels this side is opening, and what for.
    pub opening: BTreeMap<u32, (Address, Purpose)>,
    next_channel: u32,
    /// Streams that ended though they were wanted, and when: the link's own
    /// end, which may come before or after, says whether to connect again.
    pub ended_streams: Vec<(Address, u64)>,
    /// Attempts to attach to the audio service that failed in a row (the
    /// first is logged).
    pub audio_failures: u32,
    /// When switching the controller may be tried again, after it failed.
    power_retry_ms: u64,
    waits: WaitSet,
}

impl Bluetooth {
    fn key(&mut self) -> u64 {
        self.next_key += 1;
        self.next_key
    }

    /// A new id for a channel this side opens.
    pub fn channel_id(&mut self) -> u32 {
        self.next_channel = (self.next_channel % (proto::bluetooth::INCOMING_CHANNEL - 1)) + 1;
        self.next_channel
    }

    /// Adds a line to the log (and the debug console).
    pub fn log(&mut self, message: String) {
        println!("{}", message);
        if self.log.len() >= LOG_LINES {
            self.log.pop_front();
        }
        self.log.push_back(LogEntry { time_ms: now_ms(), message });
    }

    pub fn log_lines(&self) -> Vec<LogEntry> {
        self.log.iter().cloned().collect()
    }

    pub fn save(&mut self) -> bool {
        let ok = store::save(&self.fs, &self.settings);
        if !ok {
            self.log("could not save the paired devices".into());
        }
        ok
    }

    pub fn name(&self) -> &str {
        self.settings.name.as_deref().unwrap_or(DEFAULT_NAME)
    }

    /// Who the controller says the computer is: its name, a computer, an
    /// audio source.
    pub fn controller_config(&self) -> ControllerConfig {
        ControllerConfig {
            name: String::from(self.name()),
            major_class: MAJOR_CLASS,
            minor_class: MINOR_CLASS,
            services: alloc::vec![AUDIO_SOURCE],
        }
    }

    /// Whether the controller is there, working and on.
    pub fn usable(&self) -> bool {
        self.controller.as_ref().is_some_and(|c| c.powered && !c.broken)
    }

    pub fn paired(&self, address: &Address) -> Option<&bluetooth::store::Paired> {
        self.settings.devices.iter().find(|d| d.address == *address)
    }

    pub fn paired_mut(&mut self, address: &Address) -> Option<&mut bluetooth::store::Paired> {
        self.settings.devices.iter_mut().find(|d| d.address == *address)
    }

    /// A device's name, as the user knows it (with its address, if it has
    /// not said one: see [`without_addresses`]).
    pub fn device_name(&self, address: &Address) -> String {
        self.paired(address)
            .map(|p| p.name.clone())
            .or_else(|| self.devices.found(address).and_then(|f| f.name.clone()))
            .unwrap_or_else(|| alloc::format!("Device {}", format_address(address)))
    }

    pub fn device_class(&self, address: &Address) -> Class {
        self.paired(address)
            .map(|p| Class(p.class))
            .or_else(|| self.devices.found(address).map(|f| f.class))
            .unwrap_or_default()
    }

    /// Sends an event to every watcher, dropping those that went away; a
    /// device or status goes without addresses to those that may not see
    /// them.
    pub fn notify(&mut self, ev: BluetoothEvent) {
        self.watchers.retain(|w| {
            let ev = if w.inspect { ev.clone() } else { without_addresses(ev.clone()) };
            match ipc::send_event(&w.channel, BLUETOOTH_EVENT, ev) {
                Ok(()) => true,
                // A watcher that does not read misses this one.
                Err(ipc::IpcError::Kernel(abi::Error::ShouldWait)) => true,
                Err(_) => false,
            }
        });
    }

    /// Adds a status watcher of process `owner` (sent the status at once);
    /// false if it has as many as it may, or the channel is closed.
    pub fn add_watcher(&mut self, ch: Channel, owner: u64, rights: Rights) -> bool {
        let mine = self.watchers.iter().filter(|w| w.owner == owner).count();
        if !room(rights.service, self.watchers.len(), MAX_WATCHERS, RESERVED_WATCHERS)
            || mine >= MAX_WATCHERS_PER_PROCESS
        {
            return false;
        }
        let mut ev = BluetoothEvent::StatusChanged { status: self.status() };
        if !rights.inspect {
            ev = without_addresses(ev);
        }
        if ipc::send_event(&ch, BLUETOOTH_EVENT, ev).is_err() {
            return false;
        }
        self.watchers.push(Watcher { channel: ch, owner, inspect: rights.inspect });
        true
    }

    /// The status reported to applications.
    pub fn status(&self) -> BluetoothStatus {
        let (state, adapter, address) = match &self.controller {
            None => (AdapterState::NoAdapter, String::new(), [0; 6]),
            Some(c) if c.broken => (AdapterState::NoAdapter, String::new(), [0; 6]),
            Some(c) => {
                (if c.powered { AdapterState::On } else { AdapterState::Off }, c.info.driver.clone(), c.info.address)
            }
        };
        let on = state == AdapterState::On;
        BluetoothStatus {
            state,
            adapter,
            address,
            name: String::from(self.name()),
            discovering: on && (self.discovering || !self.discovery.is_empty()),
            visible: on && self.visible,
            connected: self.links.iter().filter(|l| l.audio_open()).count() as u32,
            audio_device: self.audio.as_ref().map(|a| self.device_name(&a.address)).unwrap_or_default(),
            pairing: self.pairing.as_ref().and_then(|p| self.known_id(&p.address)),
        }
    }

    /// The id of a device the service has met (`None` for one it has not).
    pub fn known_id(&self, address: &Address) -> Option<u32> {
        self.devices.known_id(address)
    }

    /// What a device's entry shows.
    pub fn device_info(&self, id: u32, address: &Address) -> DeviceInfo {
        let paired = self.paired(address);
        let found = self.devices.found(address);
        let link = self.links.iter().find(|l| l.address == *address);
        let class = self.device_class(address);
        let state = match link {
            Some(l) if l.closing => DeviceState::Disconnecting,
            Some(l) if l.audio_open() => DeviceState::Connected,
            Some(l) if l.wanted => DeviceState::Connecting,
            _ => DeviceState::Disconnected,
        };
        let kind = match class.kind() {
            DeviceKind::Unknown if paired.is_some_and(|p| p.audio) || found.is_some_and(|f| f.sink) => {
                DeviceKind::Headphones
            }
            k => k,
        };
        DeviceInfo {
            id,
            address: *address,
            name: self.device_name(address),
            kind,
            paired: paired.is_some(),
            state,
            pairing: self.pairing.as_ref().is_some_and(|p| p.address == *address),
            audio: paired.map_or_else(|| found.is_some_and(|f| f.audio()), |p| p.audio),
            playing: self.audio.as_ref().is_some_and(|a| a.address == *address && a.streaming),
            in_range: found.is_some(),
            rssi: found.map_or(0, |f| f.rssi),
            auto_connect: paired.is_some_and(|p| p.auto_connect),
            last_connected: paired.map_or(0, |p| p.last_connected),
        }
    }

    /// The paired devices (connected first, then the latest used), then
    /// those found nearby (named first, the strongest first).
    pub fn device_list(&mut self) -> Vec<DeviceInfo> {
        let mut paired: Vec<Address> = self.settings.devices.iter().map(|d| d.address).collect();
        paired.sort_by_key(|a| {
            let p = self.paired(a).expect("listed");
            let connected = self.links.iter().any(|l| l.address == *a && l.audio_open());
            (!connected, u64::MAX - p.last_connected)
        });
        let mut found: Vec<(Address, bool, i8)> = self
            .devices
            .all_found()
            .filter(|f| !paired.contains(&f.address))
            .map(|f| (f.address, f.name.is_some(), f.rssi))
            .collect();
        found.sort_by_key(|&(_, named, rssi)| (!named, -(rssi as i16)));
        let mut out = Vec::with_capacity(paired.len() + found.len());
        for a in paired.into_iter().chain(found.into_iter().map(|(a, _, _)| a)) {
            if let Some(id) = self.id_of(&a) {
                out.push(self.device_info(id, &a));
            }
        }
        out
    }

    /// The id of `address`, a new one the first time.
    pub fn id_of(&mut self, address: &Address) -> Option<u32> {
        self.devices.id(address)
    }

    /// Tells watchers what changed: the status, and each device that
    /// changed or went.
    fn publish(&mut self) {
        let status = self.status();
        if self.last_status.as_ref() != Some(&status) {
            self.last_status = Some(status.clone());
            self.notify(BluetoothEvent::StatusChanged { status });
        }
        if !core::mem::take(&mut self.dirty) {
            return;
        }
        let now: BTreeMap<u32, DeviceInfo> = self.device_list().into_iter().map(|d| (d.id, d)).collect();
        let changed: Vec<DeviceInfo> = now.values().filter(|d| self.shown.get(&d.id) != Some(*d)).cloned().collect();
        let gone: Vec<u32> = self.shown.keys().filter(|id| !now.contains_key(id)).copied().collect();
        self.shown = now;
        for device in changed {
            self.notify(BluetoothEvent::DeviceChanged { device });
        }
        for id in gone {
            self.notify(BluetoothEvent::DeviceRemoved { id });
        }
    }

    // ---------------------------------------------------------------
    // The controller

    fn accept(&mut self) {
        for (ch, who) in proto::accept_waiting(&self.dev_listener) {
            // Controllers come from the device manager: its drivers, the
            // driver VM's programs included, speak as it.
            if !(who.service && who.name == "device-manager") {
                println!("{} may not offer a Bluetooth controller; refused", who.name);
                continue;
            }
            if self.pending_controllers.len() < MAX_PENDING_CONTROLLERS {
                let k = self.key();
                self.pending_controllers.insert(k, ch);
            }
        }
        for (ch, who) in proto::accept_waiting(&self.api_listener) {
            let mine = self.clients.values().filter(|c| c.owner == who.koid).count();
            if !room(who.service, self.clients.len(), MAX_CLIENTS, RESERVED_CLIENTS) || mine >= MAX_CLIENTS_PER_PROCESS
            {
                println!("{} has too many connections; refused one", who.name);
                continue;
            }
            let k = self.key();
            self.clients.insert(k, Client { channel: ch, owner: who.koid, rights: Rights::of(&who) });
        }
    }

    /// Handles the `attach` of a driver's connection.
    fn handle_pending_controller(&mut self, key: u64, now: u64) {
        struct Session<'a> {
            busy: bool,
            offer: &'a mut Option<(Channel, ControllerInfo)>,
        }
        impl bluetoothdev::Server for Session<'_> {
            fn attach(&mut self, info: ControllerInfo, control: Channel) -> Result<(), ControllerError> {
                if self.busy {
                    // One controller at a time.
                    return Err(ControllerError::Busy);
                }
                let address_ok = info.address != [0; 6] && info.address != [0xFF; 6];
                if !address_ok
                    || info.caps & controller_caps::BREDR == 0
                    || info.driver.len() > 64
                    || info.location.len() > 64
                {
                    return Err(ControllerError::NotSupported);
                }
                *self.offer = Some((control, info));
                Ok(())
            }
        }
        let Some(ch) = self.pending_controllers.get(&key) else { return };
        let msg = match ch.read() {
            Ok(m) => m,
            Err(abi::Error::ShouldWait) => return,
            Err(_) => {
                self.pending_controllers.remove(&key);
                return;
            }
        };
        let mut offer = None;
        let mut s = Session { busy: self.controller.is_some(), offer: &mut offer };
        match bluetoothdev::dispatch(&mut s, msg) {
            Ok(reply) => {
                let _ = reply.send(ch);
            }
            Err(e) => println!("bad bluetoothdev request: {}", e),
        }
        if let Some((control, info)) = offer {
            let channel = self.pending_controllers.remove(&key).expect("pending driver");
            self.log(alloc::format!(
                "Bluetooth adapter {} ({}), address {}",
                info.driver,
                info.location,
                format_address(&info.address)
            ));
            self.controller = Some(Controller::new(channel, control, info));
            self.controller_attached(now);
        }
    }

    /// A controller came: tell it who the computer is and which devices
    /// it knows, and switch it on if Bluetooth is.
    fn controller_attached(&mut self, now: u64) {
        let config = self.controller_config();
        let keys = self.keys();
        let allowed: Vec<Address> = self.settings.devices.iter().map(|d| d.address).collect();
        let powered = self.settings.powered;
        let Some(c) = self.controller.as_mut() else { return };
        // Off, it is switched on only if the switch is: a power change the
        // switch asked for meanwhile waits for `apply_power`.
        let setup = c.configure(config).and_then(|()| c.load_keys(keys));
        if let Err(e) = setup {
            self.log(alloc::format!("could not set the adapter up: {e:?}"));
        }
        for a in allowed {
            if let Some(c) = self.controller.as_mut() {
                let _ = c.allow(a, true);
            }
        }
        if powered {
            self.power_on(now);
        }
        self.dirty = true;
    }

    fn keys(&self) -> Vec<LinkKey> {
        self.settings.devices.iter().map(|d| d.link_key()).collect()
    }

    /// Gives the controller the paired devices' keys, and no others: Linux
    /// takes a device it has a key of for paired, and lets it in as such,
    /// whatever became of it here.
    pub fn load_keys(&mut self) {
        let keys = self.keys();
        if let Some(c) = self.controller.as_mut()
            && let Err(e) = c.load_keys(keys)
        {
            self.log(alloc::format!("could not give the adapter the devices' keys: {e:?}"));
        }
    }

    /// Switches the controller as the settings say, if it is not already;
    /// after a failure, a while later.
    fn apply_power(&mut self, now: u64) {
        let Some(c) = self.controller.as_ref().filter(|c| !c.broken) else { return };
        if now < self.power_retry_ms {
            return;
        }
        let done = match (self.settings.powered, c.powered) {
            (true, false) => {
                self.power_on(now);
                self.controller.as_ref().is_some_and(|c| c.powered)
            }
            (false, true) => {
                self.power_off();
                self.controller.as_ref().is_some_and(|c| !c.powered)
            }
            _ => true,
        };
        if !done {
            self.power_retry_ms = now + POWER_RETRY_MS;
        }
    }

    /// Switches the controller on, takes the channels devices open to this
    /// computer, and connects the device used last.
    pub fn power_on(&mut self, now: u64) {
        let Some(c) = self.controller.as_mut() else { return };
        if let Err(e) = c.set_powered(true) {
            self.log(alloc::format!("could not switch the adapter on: {e:?}"));
            return;
        }
        let listening = c
            .listen(bluetooth::sdp::PSM, Security::Open)
            .and_then(|()| c.listen(bluetooth::avdtp::PSM, Security::Encrypted));
        if let Err(e) = listening {
            self.log(alloc::format!("could not take connections from devices: {e:?}"));
        }
        self.log("Bluetooth is on".into());
        // The audio device used last, if it is about.
        let last = self
            .settings
            .devices
            .iter()
            .filter(|d| d.audio && d.auto_connect)
            .max_by_key(|d| d.last_connected)
            .map(|d| d.address);
        if let Some(a) = last {
            let _ = self.connect_device(a, false, now);
        }
    }

    /// Switches the controller off: every link, stream and search ends.
    pub fn power_off(&mut self) {
        self.end_everything();
        if let Some(c) = self.controller.as_mut()
            && let Err(e) = c.set_powered(false)
        {
            self.log(alloc::format!("could not switch the adapter off: {e:?}"));
            return;
        }
        self.log("Bluetooth is off".into());
    }

    /// Drops the links, the stream, the pairing and the searches (the
    /// controller went off, or away).
    fn end_everything(&mut self) {
        let now = now_ms();
        if self.pairing.is_some() {
            self.pairing_failed(proto::bluetooth::FailReason::AdapterFailure, now);
        }
        self.audio = None;
        self.links.clear();
        self.opening.clear();
        self.sdp_sessions.clear();
        self.discovering = false;
        // A controller comes on unseen, and stays so until a client asks
        // again.
        self.visible = false;
        self.visibility.clear();
        self.dirty = true;
    }

    /// Sets the controller's visibility as the clients ask: visible (and
    /// bondable) while one asks; else only the paired devices may connect.
    pub fn apply_visibility(&mut self) {
        let want = !self.visibility.is_empty() && self.usable();
        if want == self.visible {
            return;
        }
        let Some(c) = self.controller.as_mut() else { return };
        match c.set_visibility(want, want, want) {
            Ok(()) => {
                self.visible = want;
                self.log(if want { "visible to devices nearby".into() } else { "no longer visible".into() });
            }
            Err(e) => self.log(alloc::format!("could not change the visibility: {e:?}")),
        }
    }

    /// Looks for devices while clients ask (and no pairing is under way,
    /// which a search would slow); while audio plays, with rests.
    fn apply_discovery(&mut self, now: u64) {
        let resting = (self.audio.as_ref().is_some_and(|a| a.streaming)
            && now < self.discovery_ended_ms + DISCOVERY_REST_MS)
            || now < self.discovery_retry_ms;
        let want = !self.discovery.is_empty() && self.usable() && self.pairing.is_none();
        if want && !self.discovering && !resting {
            if let Some(c) = self.controller.as_mut() {
                match c.discover(true) {
                    Ok(()) => {
                        self.discovering = true;
                        self.counters.discoveries += 1;
                    }
                    Err(e) => {
                        self.discovery_retry_ms = now + DISCOVERY_REST_MS;
                        self.log(alloc::format!("could not look for devices: {e:?}"));
                    }
                }
            }
        } else if !want && self.discovering {
            if let Some(c) = self.controller.as_mut() {
                let _ = c.discover(false);
            }
            self.discovering = false;
        }
    }

    /// Events from the driver, as many as it has in one turn.
    fn handle_controller(&mut self, now: u64) {
        let is_there = ipc::turn(|| {
            // An event may have ended it: nothing more is read.
            let controller = self.controller.as_ref().ok_or(abi::Error::ShouldWait)?;
            let mut msg = controller.channel.read()?;
            match ipc::open(&mut msg) {
                Ok((h, mut d)) if h.ordinal == CONTROLLER_EVENT => match ControllerEvent::decode(&mut d) {
                    Ok(e) => self.controller_event(e, now),
                    Err(_) => println!("bad event from the Bluetooth driver"),
                },
                _ => println!("unexpected message from the Bluetooth driver"),
            }
            Ok(())
        });
        if !is_there {
            self.controller_gone();
        }
    }

    fn controller_event(&mut self, e: ControllerEvent, now: u64) {
        match e {
            ControllerEvent::Powered { on } => {
                let was = self.controller.as_ref().is_some_and(|c| c.powered);
                if let Some(c) = self.controller.as_mut() {
                    c.powered = on;
                }
                if was && !on {
                    // Linux switched it off (it was reset, say).
                    self.log("the adapter went off".into());
                    self.end_everything();
                }
            }
            ControllerEvent::DeviceFound { peer, rssi, flags, eir } => {
                let eir = Eir::parse(&eir.0);
                let legacy = flags & proto::bluetooth::found_flags::LEGACY_PAIRING != 0;
                if let Some((_, changed)) = self.devices.heard(&peer, rssi, &eir, legacy, now) {
                    // A paired device's name follows what it says now.
                    if let Some(name) = eir.name.filter(|_| eir.name_complete)
                        && let Some(p) = self.paired_mut(&peer)
                        && p.name != name
                    {
                        p.name = name;
                        self.save();
                    }
                    self.dirty |= changed;
                }
            }
            ControllerEvent::Discovering { on } => {
                if self.discovering && !on {
                    self.discovery_ended_ms = now;
                }
                self.discovering = on;
                self.dirty = true;
            }
            ControllerEvent::Connected { peer, eir } => {
                let eir = Eir::parse(&eir.0);
                self.devices.connected(&peer, &eir, now);
                let _ = self.id_of(&peer);
                self.link_up(peer, now);
            }
            ControllerEvent::Disconnected { peer, reason } => self.link_down(peer, reason, now),
            ControllerEvent::ConnectFailed { peer, status } => {
                self.log(alloc::format!("could not reach {}: {status:?}", self.device_name(&peer)));
            }
            ControllerEvent::Prompt { peer, prompt } => self.pairing_prompt(peer, prompt, now),
            ControllerEvent::Paired { peer, status } => self.pairing_ended(peer, status, now),
            ControllerEvent::NewKey { key, store } => self.pairing_key(key, store, now),
            ControllerEvent::AuthenticationFailed { peer, status } => self.authentication_failed(peer, status, now),
            ControllerEvent::ChannelOpened { id, data, mtu_in: _, mtu_out } => {
                self.channel_opened(id, data, mtu_out, now)
            }
            ControllerEvent::ChannelFailed { id, status } => self.channel_failed(id, status, now),
            ControllerEvent::ChannelIncoming { id, peer, psm, data, mtu_in: _, mtu_out } => {
                self.channel_incoming(id, peer, psm, data, mtu_out, now)
            }
            ControllerEvent::Unpaired { peer } => {
                // Linux forgot the key (it never does unasked; the service
                // keeps its own).
                self.log(alloc::format!("the adapter forgot {}'s key", self.device_name(&peer)));
            }
            ControllerEvent::Congested { id, dropped } => self.congested(id, dropped, now),
        }
    }

    fn controller_gone(&mut self) {
        if self.controller.is_none() {
            return;
        }
        self.log("the Bluetooth adapter was removed".into());
        self.end_everything();
        self.controller = None;
    }

    // ---------------------------------------------------------------
    // SDP's server

    fn sdp_session(&mut self, data: Channel, mtu_out: u16, now: u64) {
        if self.sdp_sessions.len() >= MAX_SDP_SESSIONS {
            // Dropping the channel closes it.
            return;
        }
        self.sdp_sessions.push(SdpSession { data, mtu_out, last_ms: now });
    }

    /// Answers a session's requests; false once it is closed.
    fn serve_sdp(&mut self, index: usize, now: u64) -> bool {
        let Some(s) = self.sdp_sessions.get_mut(index) else { return false };
        for _ in 0..CLIENT_BUDGET {
            match s.data.read() {
                Ok(m) => {
                    s.last_ms = now;
                    let answer = self.sdp_server.answer(&m.bytes, s.mtu_out as usize);
                    if s.data.write(&answer, Vec::new()).is_err() {
                        return false;
                    }
                }
                Err(abi::Error::ShouldWait) => return true,
                Err(_) => return false,
            }
        }
        true
    }

    // ---------------------------------------------------------------
    // Clients

    fn handle_client(&mut self, key: u64, now: u64) {
        for _ in 0..CLIENT_BUDGET {
            let Some(c) = self.clients.get(&key) else { return };
            let (owner, rights) = (c.owner, c.rights);
            let msg = match c.channel.read() {
                Ok(m) => m,
                Err(abi::Error::ShouldWait) => return,
                Err(_) => {
                    self.client_gone(key);
                    return;
                }
            };
            let mut s = api::Session { b: self, now, key, owner, rights };
            match api_proto::dispatch(&mut s, msg) {
                Ok(reply) => {
                    if let Some(c) = self.clients.get(&key) {
                        let _ = reply.send(&c.channel);
                    }
                }
                Err(e) => {
                    println!("bad bluetooth request: {}", e);
                    self.client_gone(key);
                    return;
                }
            }
        }
    }

    /// A client went: what it asked for while connected (a search,
    /// visibility) ends with it.
    fn client_gone(&mut self, key: u64) {
        self.clients.remove(&key);
        self.discovery.retain(|(k, _)| *k != key);
        self.visibility.retain(|(k, _)| *k != key);
    }

    // ---------------------------------------------------------------
    // The loop

    /// Timers: what is due.
    fn tick(&mut self, now: u64) {
        self.discovery.retain(|&(_, until)| until > now);
        self.visibility.retain(|&(_, until)| until > now);
        self.sdp_sessions.retain(|s| now.saturating_sub(s.last_ms) < SDP_IDLE_MS);
        self.apply_power(now);
        self.pairing_tick(now);
        self.apply_discovery(now);
        self.apply_visibility();
        let keep: Vec<Address> = self.links.iter().map(|l| l.address).collect();
        if !self
            .devices
            .expire(now, |a| keep.contains(a) || self.pairing.as_ref().is_some_and(|p| p.address == *a))
            .is_empty()
        {
            self.dirty = true;
        }
        self.links_tick(now);
        self.audio_tick(now);
        if self.controller.as_ref().is_some_and(|c| c.broken) {
            self.log("the Bluetooth adapter's driver stopped responding".into());
            self.controller_gone();
        }
    }

    /// When the loop is next due (ns).
    fn deadline(&self, now: u64) -> u64 {
        let ms = |t: u64| t.saturating_mul(1_000_000);
        let mut d = abi::DEADLINE_INFINITE;
        for &(_, until) in self.discovery.iter().chain(self.visibility.iter()) {
            d = d.min(ms(until));
        }
        if let Some(p) = &self.pairing {
            d = d.min(ms(p.deadline_ms()));
        }
        if self.power_retry_ms > now {
            d = d.min(ms(self.power_retry_ms));
        }
        // A search resting, or that could not start, goes on later.
        let rest = (self.discovery_ended_ms + DISCOVERY_REST_MS).max(self.discovery_retry_ms);
        if !self.discovery.is_empty() && !self.discovering && rest > now {
            d = d.min(ms(rest));
        }
        if !self.sdp_sessions.is_empty() {
            d = d.min(ms(now + SDP_IDLE_MS));
        }
        for l in &self.links {
            if let Some(t) = l.deadline() {
                d = d.min(ms(t));
            }
        }
        if let Some(t) = self.audio.as_ref().and_then(|a| a.deadline(runtime::time::now_ns())) {
            d = d.min(t);
        }
        if self.audio.is_some() {
            // The bitrate's recovery, now and then.
            d = d.min(ms(now + 1000));
        } else if self.audio_retry_ms > now && self.links.iter().any(Link::audio_open) {
            // Attaching to the audio service again.
            d = d.min(ms(self.audio_retry_ms));
        }
        d
    }

    fn wait(&mut self, now: u64) {
        let mut wakes: Vec<Wake> = Vec::new();
        let mut ws = core::mem::take(&mut self.waits);
        ws.clear();
        let mut add = |ws: &mut WaitSet, raw, signals, wake| {
            ws.add(raw, signals, wakes.len() as u64);
            wakes.push(wake);
        };
        add(&mut ws, self.dev_listener.raw(), signals::READABLE, Wake::DriverListener);
        add(&mut ws, self.api_listener.raw(), signals::READABLE, Wake::ApiListener);
        if let Some(c) = &self.controller {
            add(&mut ws, c.channel.raw(), signals::READABLE | signals::PEER_CLOSED, Wake::Controller);
        }
        for (&k, ch) in &self.pending_controllers {
            add(&mut ws, ch.raw(), signals::READABLE | signals::PEER_CLOSED, Wake::PendingController(k));
        }
        for (&k, c) in &self.clients {
            add(&mut ws, c.channel.raw(), signals::READABLE | signals::PEER_CLOSED, Wake::Client(k));
        }
        for l in &self.links {
            if let Some(s) = &l.signalling {
                add(&mut ws, s.data.raw(), signals::READABLE | signals::PEER_CLOSED, Wake::Signalling(l.address));
            }
            if let Some(m) = &l.media {
                add(&mut ws, m.data.raw(), signals::READABLE | signals::PEER_CLOSED, Wake::Media(l.address));
            }
            if let Some(q) = l.query.as_ref().and_then(|q| q.channel.as_ref()) {
                add(&mut ws, q.data.raw(), signals::READABLE | signals::PEER_CLOSED, Wake::Query(l.address));
            }
        }
        for (i, s) in self.sdp_sessions.iter().enumerate() {
            add(&mut ws, s.data.raw(), signals::READABLE | signals::PEER_CLOSED, Wake::SdpSession(i));
        }
        if let Some(a) = &self.audio {
            add(&mut ws, a.data_event.raw(), signals::SIGNALED, Wake::AudioData);
            add(&mut ws, a.connection.raw(), signals::PEER_CLOSED, Wake::AudioService);
        }
        let deadline = self.deadline(now);
        let ready = ws.wait(deadline).unwrap_or_default();
        self.waits = ws;
        let now = now_ms();
        let mut closed_sessions = Vec::new();
        for (key, observed) in ready {
            let Some(&wake) = wakes.get(key as usize) else { continue };
            match wake {
                Wake::DriverListener | Wake::ApiListener => {}
                Wake::Controller => self.handle_controller(now),
                Wake::PendingController(k) => self.handle_pending_controller(k, now),
                Wake::Client(k) => self.handle_client(k, now),
                Wake::Signalling(a) => self.signalling_readable(a, observed, now),
                Wake::Media(a) => self.media_readable(a, observed, now),
                Wake::Query(a) => self.query_readable(a, observed, now),
                Wake::SdpSession(i) => {
                    if !self.serve_sdp(i, now) || observed & signals::PEER_CLOSED != 0 {
                        closed_sessions.push(i);
                    }
                }
                Wake::AudioData => {
                    if let Some(a) = &self.audio {
                        let _ = a.data_event.clear();
                    }
                }
                Wake::AudioService => {
                    self.log("the audio service went away; attaching again".into());
                    self.audio = None;
                    self.audio_retry_ms = now + 1000;
                }
            }
        }
        closed_sessions.sort_unstable();
        for i in closed_sessions.into_iter().rev() {
            if i < self.sdp_sessions.len() {
                self.sdp_sessions.remove(i);
            }
        }
    }

    fn run(&mut self) -> ! {
        loop {
            let now = now_ms();
            self.accept();
            self.tick(now);
            self.publish();
            self.wait(now);
        }
    }
}

/// A device without what identifies it anywhere: its address.
pub fn without_address(mut device: DeviceInfo) -> DeviceInfo {
    device.address = [0; 6];
    device.name = devices::without_address(device.name);
    device
}

/// A status without the computer's address and the device's.
pub fn status_without_addresses(mut status: BluetoothStatus) -> BluetoothStatus {
    status.address = [0; 6];
    status.audio_device = devices::without_address(status.audio_device);
    status
}

/// An event without addresses.
fn without_addresses(ev: BluetoothEvent) -> BluetoothEvent {
    let hidden = devices::without_address;
    match ev {
        BluetoothEvent::StatusChanged { status } => {
            BluetoothEvent::StatusChanged { status: status_without_addresses(status) }
        }
        BluetoothEvent::DeviceChanged { device } => BluetoothEvent::DeviceChanged { device: without_address(device) },
        BluetoothEvent::DeviceRemoved { id } => BluetoothEvent::DeviceRemoved { id },
        BluetoothEvent::PairingPrompt { device, name, prompt } => {
            BluetoothEvent::PairingPrompt { device, name: hidden(name), prompt }
        }
        BluetoothEvent::PairingDone { device, name, failure } => {
            BluetoothEvent::PairingDone { device, name: hidden(name), failure }
        }
        BluetoothEvent::ConnectFailed { device, name, reason } => {
            BluetoothEvent::ConnectFailed { device, name: hidden(name), reason }
        }
    }
}

fn main() -> i32 {
    let (Ok(dev_listener), Ok(api_listener)) = (proto::register(bluetoothdev::NAME), proto::register(api_proto::NAME))
    else {
        println!("cannot register the Bluetooth services");
        return 1;
    };
    let fs = Fs::connect();
    let settings = store::load(&fs);
    println!(
        "Bluetooth service started ({} paired devices; Bluetooth {})",
        settings.devices.len(),
        if settings.powered { "on" } else { "off" }
    );
    let mut b = Bluetooth {
        dev_listener,
        api_listener,
        pending_controllers: BTreeMap::new(),
        clients: BTreeMap::new(),
        watchers: Vec::new(),
        next_key: 0,
        fs,
        settings,
        devices: Devices::new(),
        controller: None,
        links: Vec::new(),
        pairing: None,
        discovery: Vec::new(),
        visibility: Vec::new(),
        discovering: false,
        discovery_ended_ms: 0,
        discovery_retry_ms: 0,
        visible: false,
        audio: None,
        audio_retry_ms: 0,
        sdp_server: sdp::Server::audio_source(),
        sdp_sessions: Vec::new(),
        counters: BluetoothCounters::default(),
        log: VecDeque::new(),
        last_status: None,
        shown: BTreeMap::new(),
        dirty: true,
        opening: BTreeMap::new(),
        next_channel: 0,
        ended_streams: Vec::new(),
        audio_failures: 0,
        power_retry_ms: 0,
        waits: WaitSet::new(),
    };
    // Every paired device has its id from the start.
    let paired: Vec<Address> = b.settings.devices.iter().map(|d| d.address).collect();
    for a in paired {
        let _ = b.id_of(&a);
    }
    b.run()
}
