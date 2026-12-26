// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The Bluetooth protocols served by the `bluetooth` service.
//!
//! * [`bluetooth`] (service `"bluetooth"`): Bluetooth for the desktop,
//!   Settings, the agent and the Terminal: the adapter's switch, finding
//!   devices, pairing, connecting and disconnecting, forgetting, the
//!   computer's visibility and name, status events and diagnostics.
//! * [`bluetoothdev`] (service `"bluetoothdev"`): a driver offers its
//!   Bluetooth controller to the service. The driver is the host's lower
//!   layers, as Linux's Bluetooth stack in the driver VM is: HCI, the link
//!   manager's procedures, L2CAP, and the controller's pairing (which makes
//!   the link keys). On the service's commands ([`bluetoothdev_ctl`]) it
//!   powers the controller, finds devices, pairs, and opens L2CAP channels,
//!   each a channel of its own whose messages are the channel's SDUs. What
//!   decides stays in the service: what to pair and connect, whom to answer,
//!   which keys to keep (the driver keeps none: the service gives them at
//!   every attach), and the profiles above L2CAP (SDP, AVDTP, A2DP).
//!
//! A2DP sinks the service streams to are output devices of the audio
//! service (`audiodev`), so connected headphones play the computer's sound.
//!
//! Addresses are written most significant byte first, as people write them
//! (`00:1A:7D:DA:71:13`): the driver turns them round for HCI.
//!
//! # Who may do what
//!
//! The service knows who opened each connection (the registry's client
//! identity):
//!
//! * only the device manager (whose drivers, the driver VM's programs
//!   included, speak as it) offers controllers ([`bluetoothdev`]);
//! * only the desktop shell, the agent service, Settings and the Terminal
//!   switch Bluetooth, look for devices, pair, connect, disconnect and
//!   forget them;
//! * only Settings and the Terminal answer pairing prompts (a code to
//!   confirm, a PIN), make the computer visible to other devices and rename
//!   it: the agent can start pairing with a device that needs no code, but
//!   never confirm one;
//! * only Settings and the Terminal see what identifies the computer or the
//!   devices it knows: Bluetooth addresses and diagnostics. Others get
//!   [`BluetoothError::Denied`], and statuses and devices without
//!   addresses;
//! * every program may see the status and the devices.

use alloc::string::String;
use alloc::vec::Vec;

use ipc::{Bytes, enumeration, message, protocol, union};
use runtime::object::Channel;

/// A Bluetooth device address, most significant byte first.
pub type Address = [u8; 6];

/// Bits of [`ControllerInfo::caps`].
pub mod controller_caps {
    /// Classic Bluetooth (BR/EDR): what headphones' audio uses.
    pub const BREDR: u32 = 1;
    /// Bluetooth Low Energy.
    pub const LE: u32 = 2;
    /// Secure Simple Pairing (Bluetooth 2.1 and later).
    pub const SSP: u32 = 4;
    /// Secure Connections (P-256 pairing, Bluetooth 4.1 and later).
    pub const SECURE_CONNECTIONS: u32 = 8;
}

message! {
    /// A controller offered to the Bluetooth service.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct ControllerInfo {
        /// The driver, e.g. `btusb (Linux)`.
        pub driver: String,
        /// Where the controller is, e.g. `usb 3-10`.
        pub location: String,
        /// Its public address.
        pub address: Address,
        /// Its maker (a company identifier of the Bluetooth assigned
        /// numbers: 2 is Intel) and the core specification its HCI follows
        /// (12 is 5.3).
        pub manufacturer: u16,
        pub version: u8,
        /// [`controller_caps`].
        pub caps: u32,
    }
}

enumeration! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ControllerError {
        /// The controller is off, or gone.
        NotReady = 1,
        /// Another such operation is under way.
        Busy = 2,
        NotSupported = 3,
        InvalidArgument = 4,
        /// The driver's bound on what it keeps (channels, listeners).
        LimitReached = 5,
        /// The device is not connected.
        NotConnected = 6,
        Failed = 7,
    }
}

message! {
    /// A service this computer offers, which its class of device and its
    /// inquiry response list.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct OfferedService {
        /// The service class's 16-bit UUID (0x110A: an audio source).
        pub uuid: u16,
        /// Its major service class bits (bits 16 to 23 of the class of
        /// device, shifted down: 0x08 is Capturing).
        pub class_hint: u8,
    }
}

message! {
    /// Who the controller says it is.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct ControllerConfig {
        /// The name other devices see (at most [`MAX_NAME`] bytes).
        pub name: String,
        /// The class of device's major and minor device classes (a
        /// computer, a laptop).
        pub major_class: u8,
        pub minor_class: u8,
        pub services: Vec<OfferedService>,
    }
}

message! {
    /// A BR/EDR link key, as the controller made it when a device paired.
    /// It is a secret: whoever has it can pass for either side.
    #[derive(Clone, PartialEq, Eq)]
    pub struct LinkKey {
        pub peer: Address,
        /// HCI's link key type (Core, Vol 4, Part E, 7.7.24): 0 a
        /// combination key (legacy pairing), 4 and 5 unauthenticated and
        /// authenticated P-192, 7 and 8 unauthenticated and authenticated
        /// P-256.
        pub kind: u8,
        pub value: [u8; 16],
        /// The PIN's length, for a key of legacy pairing.
        pub pin_length: u8,
    }
}

impl core::fmt::Debug for LinkKey {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("LinkKey")
            .field("peer", &format_address(&self.peer))
            .field("kind", &self.kind)
            .field("value", &"..")
            .field("pin_length", &self.pin_length)
            .finish()
    }
}

enumeration! {
    /// What an L2CAP channel's link must be.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Security {
        /// None: for SDP alone, which devices reach before they pair.
        Open = 1,
        /// Paired and encrypted: every profile's.
        Encrypted = 2,
        /// Paired with protection from a man in the middle, and encrypted.
        Authenticated = 3,
    }
}

enumeration! {
    /// How the driver moves an L2CAP channel's SDUs.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ChannelMode {
        /// Every SDU, in order: what the link cannot take yet waits.
        Reliable = 1,
        /// Media: a short queue in the link, and an SDU the link has no
        /// room for is dropped (counted), so that what is heard stays
        /// close to what is sent.
        Streaming = 2,
    }
}

enumeration! {
    /// Why a link went.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum DisconnectReason {
        Unknown = 1,
        /// The device stopped answering: out of range, or switched off.
        Timeout = 2,
        /// This computer ended it.
        Local = 3,
        /// The device ended it.
        Remote = 4,
        /// Authentication failed (the device lost its key).
        AuthenticationFailed = 5,
    }
}

enumeration! {
    /// How pairing, or opening a channel, ended.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum LinkStatus {
        Success = 1,
        /// The device refused.
        Rejected = 2,
        /// It was cancelled (here, or by a prompt's answer).
        Cancelled = 3,
        /// The device did not answer: out of range or switched off.
        Timeout = 4,
        /// Authentication failed: the codes did not match, or a key was
        /// wrong.
        AuthenticationFailed = 5,
        /// The device is not paired (a channel that needs it).
        NotPaired = 6,
        /// The device was already paired.
        AlreadyPaired = 7,
        /// The controller failed, or another reason.
        Failed = 8,
    }
}

union! {
    /// What pairing asks of the user.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum PairingPrompt {
        /// Confirm the six-digit `passkey` the device shows too (numeric
        /// comparison); with `just_works`, there is no number to compare,
        /// and the question is whether to pair at all.
        1 => Confirm { passkey: u32, just_works: bool },
        /// Enter the device's PIN (a device from before Bluetooth 2.1); a
        /// `secure` one has 16 digits.
        2 => Pin { secure: bool },
        /// Enter the six-digit passkey the device shows.
        3 => Passkey {},
        /// Type `passkey` on the device (a keyboard), then Enter; it has
        /// had `entered` digits so far.
        4 => Display { passkey: u32, entered: u8 },
    }
}

union! {
    /// The user's answer to a [`PairingPrompt`].
    #[derive(Clone, PartialEq, Eq)]
    pub enum PairingAnswer {
        /// Yes, to a [`PairingPrompt::Confirm`].
        1 => Accept {},
        /// No, to any prompt: pairing ends.
        2 => Reject {},
        /// The PIN, to a [`PairingPrompt::Pin`] (1 to 16 characters).
        3 => Pin { pin: String },
        /// The passkey, to a [`PairingPrompt::Passkey`] (0 to 999999).
        4 => Passkey { passkey: u32 },
    }
}

impl core::fmt::Debug for PairingAnswer {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        // A PIN or a passkey is a secret while pairing lasts.
        f.write_str(match self {
            PairingAnswer::Accept {} => "Accept",
            PairingAnswer::Reject {} => "Reject",
            PairingAnswer::Pin { .. } => "Pin(..)",
            PairingAnswer::Passkey { .. } => "Passkey(..)",
        })
    }
}

message! {
    /// The state of a link.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    pub struct LinkInfo {
        /// The received signal (dBm), and this side's transmit power.
        pub rssi: i8,
        pub tx_power: i8,
    }
}

message! {
    /// The driver's own counts.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    pub struct ControllerStats {
        pub sdus_sent: u64,
        pub sdus_received: u64,
        /// SDUs of streaming channels dropped for want of room in the link.
        pub sdus_dropped: u64,
        pub channels: u32,
    }
}

/// Event ordinal on a [`bluetoothdev`] channel (driver to service, after
/// `attach`): a [`ControllerEvent`]. Events are one-way, so that a driver
/// telling can never deadlock against the service calling it through
/// [`bluetoothdev_ctl`].
pub const CONTROLLER_EVENT: u32 = 1;

union! {
    /// What a controller's driver reports.
    #[derive(Debug)]
    pub enum ControllerEvent {
        /// The controller came on or went off.
        1 => Powered { on: bool },
        /// A device answered an inquiry: its signal (dBm, or 127 if
        /// unknown), the driver's flags ([`found_flags`]) and its extended
        /// inquiry response, which carries its name, class and services.
        2 => DeviceFound { peer: Address, rssi: i8, flags: u32, eir: Bytes },
        /// Discovery started or ended.
        3 => Discovering { on: bool },
        /// A link to the device came up (it connected, or this side did),
        /// with what the controller knows of it (its name, class), as an
        /// extended inquiry response.
        4 => Connected { peer: Address, eir: Bytes },
        5 => Disconnected { peer: Address, reason: DisconnectReason },
        /// A link this side asked for did not come up.
        6 => ConnectFailed { peer: Address, status: LinkStatus },
        /// Pairing (this side's, or the device's) asks the user; the
        /// service answers with [`bluetoothdev_ctl::Client::answer`].
        7 => Prompt { peer: Address, prompt: PairingPrompt },
        /// The pairing this side asked for ended.
        8 => Paired { peer: Address, status: LinkStatus },
        /// Pairing made a key, to keep if `store` (a bond) and give back
        /// with [`bluetoothdev_ctl::Client::load_keys`] at every attach.
        9 => NewKey { key: LinkKey, store: bool },
        /// Authentication with the device failed.
        10 => AuthenticationFailed { peer: Address, status: LinkStatus },
        /// The channel this side asked for (`id`) is open: its SDUs come
        /// and go on `data`; the largest each way.
        11 => ChannelOpened { id: u32, data: Channel, mtu_in: u16, mtu_out: u16 },
        /// The channel this side asked for did not open.
        12 => ChannelFailed { id: u32, status: LinkStatus },
        /// A device opened a channel to a PSM this side listens on.
        13 => ChannelIncoming { id: u32, peer: Address, psm: u16, data: Channel, mtu_in: u16, mtu_out: u16 },
        /// The device's key is gone (unpaired, here or by the controller).
        14 => Unpaired { peer: Address },
        /// SDUs of a streaming channel were dropped since the last such
        /// event: the link is congested.
        15 => Congested { id: u32, dropped: u32 },
    }
}

/// Bits of [`ControllerEvent::DeviceFound`]'s `flags`.
pub mod found_flags {
    /// The device pairs the old way (a PIN), before Bluetooth 2.1.
    pub const LEGACY_PAIRING: u32 = 1;
    /// The device takes no connections.
    pub const NOT_CONNECTABLE: u32 = 2;
}

protocol! {
    /// Drivers offering a controller to the Bluetooth service. One
    /// controller per channel; closing it removes the controller.
    pub mod bluetoothdev = "bluetoothdev" {
        /// Offers a controller, switched off. `control` is served by the
        /// driver with the [`bluetoothdev_ctl`] protocol.
        1 => fn attach(info: ControllerInfo, control: Channel) -> Result<(), ControllerError>;
    }
}

protocol! {
    /// Commands from the Bluetooth service to a controller's driver. Each
    /// answers at once: what takes longer (finding devices, pairing,
    /// opening a channel) reports how it went as [`ControllerEvent`]s.
    pub mod bluetoothdev_ctl = "bluetoothdev-ctl" {
        /// Switches the controller on or off. Off, it forgets its links,
        /// channels and listeners; it comes on unseen
        /// ([`set_visibility`](Client::set_visibility): neither).
        1 => fn set_powered(on: bool) -> Result<(), ControllerError>;
        /// Sets the name, class and services the controller tells others.
        2 => fn configure(config: ControllerConfig) -> Result<(), ControllerError>;
        /// Whether devices that are not allowed ([`allow`](Client::allow))
        /// may connect, find this computer, and pair with it (what
        /// [`pair`](Client::pair) pairs with is no matter of this).
        3 => fn set_visibility(connectable: bool, discoverable: bool, bondable: bool) -> Result<(), ControllerError>;
        /// Starts or stops looking for classic devices: they come as
        /// [`ControllerEvent::DeviceFound`], and the end of each inquiry
        /// as [`ControllerEvent::Discovering`].
        4 => fn discover(on: bool) -> Result<(), ControllerError>;
        /// The keys of the paired devices, in place of those the controller
        /// had.
        5 => fn load_keys(keys: Vec<LinkKey>) -> Result<(), ControllerError>;
        /// Lets `peer` connect even when the controller is not connectable
        /// (a paired device, which comes back by itself), or no more.
        6 => fn allow(peer: Address, allowed: bool) -> Result<(), ControllerError>;
        /// Pairs with `peer` (a bond), this computer able to show a code
        /// and take a yes or no. Prompts come as
        /// [`ControllerEvent::Prompt`], the key as
        /// [`ControllerEvent::NewKey`], the end as
        /// [`ControllerEvent::Paired`].
        7 => fn pair(peer: Address) -> Result<(), ControllerError>;
        /// Answers a [`ControllerEvent::Prompt`] of `peer`'s.
        8 => fn answer(peer: Address, answer: PairingAnswer) -> Result<(), ControllerError>;
        9 => fn cancel_pairing(peer: Address) -> Result<(), ControllerError>;
        /// Forgets `peer`'s key, and drops its link.
        10 => fn unpair(peer: Address) -> Result<(), ControllerError>;
        11 => fn disconnect(peer: Address) -> Result<(), ControllerError>;
        /// Takes channels that devices open to `psm` (as
        /// [`ControllerEvent::ChannelIncoming`]), on links of `security`.
        12 => fn listen(psm: u16, security: Security) -> Result<(), ControllerError>;
        /// Opens a channel to `peer`'s `psm` (bringing the link up if it is
        /// down), which the service calls `id` (below 2^31; the driver's
        /// incoming channels have the bit set): it comes as
        /// [`ControllerEvent::ChannelOpened`] or
        /// [`ControllerEvent::ChannelFailed`].
        13 => fn open_channel(id: u32, peer: Address, psm: u16, security: Security) -> Result<(), ControllerError>;
        /// Closes the channel `id`, open or opening (closing its `data`
        /// closes an open one too).
        14 => fn close_channel(id: u32) -> Result<(), ControllerError>;
        15 => fn set_mode(id: u32, mode: ChannelMode) -> Result<(), ControllerError>;
        16 => fn link_info(peer: Address) -> Result<LinkInfo, ControllerError>;
        17 => fn stats() -> ControllerStats;
    }
}

/// The first id of the driver's incoming channels.
pub const INCOMING_CHANNEL: u32 = 1 << 31;

/// The longest name a controller takes (HCI's, in bytes of UTF-8).
pub const MAX_NAME: usize = 248;

enumeration! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum AdapterState {
        /// No Bluetooth adapter.
        NoAdapter = 1,
        /// Bluetooth is turned off.
        Off = 2,
        On = 3,
    }
}

enumeration! {
    /// What a device is, as its class of device says.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum DeviceKind {
        Unknown = 1,
        Computer = 2,
        Phone = 3,
        /// Headphones, earbuds and headsets.
        Headphones = 4,
        /// Loudspeakers and hi-fi systems.
        Speaker = 5,
        CarAudio = 6,
        /// Other audio and video: television sets, set-top boxes, cameras.
        AudioVideo = 7,
        Keyboard = 8,
        /// Mice and other pointing devices.
        Mouse = 9,
        /// Game controllers and joysticks.
        Gamepad = 10,
        /// Watches and other wearables.
        Wearable = 11,
        Printer = 12,
        /// Network access points, health devices, toys and the rest.
        Other = 13,
    }
}

impl DeviceKind {
    pub const fn label(self) -> &'static str {
        match self {
            DeviceKind::Unknown => "Device",
            DeviceKind::Computer => "Computer",
            DeviceKind::Phone => "Phone",
            DeviceKind::Headphones => "Headphones",
            DeviceKind::Speaker => "Speaker",
            DeviceKind::CarAudio => "Car audio",
            DeviceKind::AudioVideo => "Audio and video",
            DeviceKind::Keyboard => "Keyboard",
            DeviceKind::Mouse => "Mouse",
            DeviceKind::Gamepad => "Game controller",
            DeviceKind::Wearable => "Wearable",
            DeviceKind::Printer => "Printer",
            DeviceKind::Other => "Device",
        }
    }
}

enumeration! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum DeviceState {
        Disconnected = 1,
        Connecting = 2,
        Connected = 3,
        Disconnecting = 4,
    }
}

message! {
    /// A device the service knows: paired, or found nearby.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct DeviceInfo {
        /// The service's name for the device while it runs.
        pub id: u32,
        /// Its address (zeros for most programs: see the module docs).
        pub address: Address,
        pub name: String,
        pub kind: DeviceKind,
        pub paired: bool,
        pub state: DeviceState,
        /// Pairing with it is under way.
        pub pairing: bool,
        /// It plays audio (it is an A2DP sink): connected, it is the
        /// computer's sound output.
        pub audio: bool,
        /// The computer's sound plays on it now.
        pub playing: bool,
        /// It answered the latest search, with this signal (dBm).
        pub in_range: bool,
        pub rssi: i8,
        /// Join it by itself when it comes back (a paired device's).
        pub auto_connect: bool,
        /// Unix time of the last connection (0 = never).
        pub last_connected: u64,
    }
}

message! {
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct BluetoothStatus {
        pub state: AdapterState,
        /// The adapter's driver ("" without one), and its address (zeros
        /// for most programs).
        pub adapter: String,
        pub address: Address,
        /// The name other devices see the computer by.
        pub name: String,
        /// Looking for devices.
        pub discovering: bool,
        /// Other devices can find the computer and pair with it.
        pub visible: bool,
        /// Devices connected.
        pub connected: u32,
        /// The device the computer's sound plays on ("" for none).
        pub audio_device: String,
        /// The device being paired with.
        pub pairing: Option<u32>,
    }
}

enumeration! {
    /// Why pairing or connecting failed, or a connection ended.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum FailReason {
        /// The device refused.
        Rejected = 1,
        /// Pairing was cancelled, or a code rejected.
        Cancelled = 2,
        /// The device did not answer: it is out of range, switched off, or
        /// not in pairing mode.
        NoAnswer = 3,
        /// The codes did not match, or the device has forgotten this
        /// computer (pair it again).
        AuthenticationFailed = 4,
        /// It has nothing Veda uses yet (Veda plays audio on headphones and
        /// speakers).
        Unsupported = 5,
        /// The device ended the connection.
        Disconnected = 6,
        /// The signal was lost.
        SignalLost = 7,
        /// The Bluetooth adapter stopped working.
        AdapterFailure = 8,
        /// The device's audio could not be set up.
        AudioFailed = 9,
    }
}

impl FailReason {
    pub const fn description(self) -> &'static str {
        match self {
            FailReason::Rejected => "the device refused",
            FailReason::Cancelled => "pairing was cancelled",
            FailReason::NoAnswer => "the device did not answer: is it on, near and ready to pair?",
            FailReason::AuthenticationFailed => {
                "the device did not accept the key: forget it here and on the device, then pair again"
            }
            FailReason::Unsupported => "it offers nothing Veda uses yet: Veda plays sound on headphones and speakers",
            FailReason::Disconnected => "the device disconnected",
            FailReason::SignalLost => "the signal was lost",
            FailReason::AdapterFailure => "the Bluetooth adapter stopped working",
            FailReason::AudioFailed => "its sound could not be set up",
        }
    }
}

impl core::fmt::Display for FailReason {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.description())
    }
}

enumeration! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum BluetoothError {
        NoAdapter = 1,
        /// Bluetooth is turned off.
        Off = 2,
        NoSuchDevice = 3,
        /// The device must be paired first.
        NotPaired = 4,
        /// Another pairing is under way.
        Busy = 5,
        /// Nothing waits for this answer (the prompt is over).
        NoPrompt = 6,
        /// The PIN or passkey does not fit the prompt.
        BadAnswer = 7,
        /// The name is empty, too long, or not printable.
        BadName = 8,
        Storage = 9,
        LimitReached = 10,
        /// The caller may not do this (see the module docs).
        Denied = 11,
        /// The device has nothing Veda uses yet.
        Unsupported = 12,
    }
}

impl core::fmt::Display for BluetoothError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            BluetoothError::NoAdapter => "no Bluetooth adapter",
            BluetoothError::Off => "Bluetooth is turned off",
            BluetoothError::NoSuchDevice => "no such device",
            BluetoothError::NotPaired => "the device is not paired",
            BluetoothError::Busy => "another pairing is under way",
            BluetoothError::NoPrompt => "nothing is waiting for that answer",
            BluetoothError::BadAnswer => "that answer does not fit the question",
            BluetoothError::BadName => "the name must be 1 to 248 bytes of printable text",
            BluetoothError::Storage => "could not save the paired devices",
            BluetoothError::LimitReached => "too many paired devices",
            BluetoothError::Denied => "not allowed",
            BluetoothError::Unsupported => "the device offers nothing Veda uses yet",
        })
    }
}

message! {
    /// One line of the service's log, as diagnostics show it.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct LogEntry {
        /// Milliseconds since boot.
        pub time_ms: u64,
        pub message: String,
    }
}

message! {
    #[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
    pub struct BluetoothCounters {
        pub discoveries: u64,
        pub pairings: u64,
        pub pairing_failures: u64,
        pub connections: u64,
        pub connection_failures: u64,
        /// Audio packets sent, and those dropped for want of room in the
        /// link.
        pub media_packets: u64,
        pub media_dropped: u64,
        /// Times the audio was quietened (a lower bitpool) or raised again
        /// for the link.
        pub bitrate_changes: u64,
        /// Frames of audio played as silence because the mixer had none
        /// ready.
        pub underruns: u64,
    }
}

message! {
    /// An audio stream's state, for diagnostics.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct StreamInfo {
        pub device: String,
        /// The codec's settings, e.g. `SBC 48 kHz joint stereo, bitpool 51`.
        pub codec: String,
        pub bitrate_kbps: u32,
        /// What the device says it delays the sound (ms), if it says.
        pub delay_ms: u32,
        pub streaming: bool,
    }
}

message! {
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct BluetoothDiagnostics {
        pub status: BluetoothStatus,
        pub counters: BluetoothCounters,
        pub stream: Option<StreamInfo>,
        pub log: Vec<LogEntry>,
        /// The driver's own counts (none without a controller, or if it did
        /// not answer).
        pub controller: Option<ControllerStats>,
    }
}

union! {
    /// Notifications on a [`bluetooth::Client::watch`] channel.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum BluetoothEvent {
        1 => StatusChanged { status: BluetoothStatus },
        /// A device was found, or changed (paired, connected, renamed).
        2 => DeviceChanged { device: DeviceInfo },
        /// A device found earlier is gone from the list.
        3 => DeviceRemoved { id: u32 },
        /// Pairing with `device` asks the user ([`bluetooth::Client::answer`]
        /// answers, for Settings and the Terminal).
        4 => PairingPrompt { device: u32, name: String, prompt: PairingPrompt },
        /// Pairing with `device` ended: paired, unless `failure` says why
        /// not.
        5 => PairingDone { device: u32, name: String, failure: Option<FailReason> },
        /// Connecting `device` failed, or its connection ended against the
        /// user's wish.
        6 => ConnectFailed { device: u32, name: String, reason: FailReason },
    }
}

/// Event ordinal of [`BluetoothEvent`]s on a watch channel.
pub const BLUETOOTH_EVENT: u32 = 1;

protocol! {
    /// Bluetooth for applications.
    pub mod bluetooth = "bluetooth" {
        /// The status (without addresses for most programs: see the module
        /// docs).
        1 => fn status() -> BluetoothStatus;
        /// Turns Bluetooth on or off (kept across restarts).
        2 => fn set_powered(on: bool) -> Result<(), BluetoothError>;
        /// The paired devices, then those found nearby.
        3 => fn devices() -> Vec<DeviceInfo>;
        /// Looks for devices nearby (they come as
        /// [`BluetoothEvent::DeviceChanged`]) while this connection asks,
        /// two minutes at most each time.
        4 => fn discover(on: bool) -> Result<(), BluetoothError>;
        /// Pairs with `device`, then connects it. Prompts, and how it ends,
        /// come as [`BluetoothEvent`]s.
        5 => fn pair(device: u32) -> Result<(), BluetoothError>;
        /// Answers the prompt of the pairing with `device` (Settings and
        /// the Terminal).
        6 => fn answer(device: u32, answer: PairingAnswer) -> Result<(), BluetoothError>;
        /// Connects a paired device (its audio, for headphones).
        7 => fn connect(device: u32) -> Result<(), BluetoothError>;
        8 => fn disconnect(device: u32) -> Result<(), BluetoothError>;
        /// Unpairs a device, or stops pairing with it.
        9 => fn forget(device: u32) -> Result<(), BluetoothError>;
        /// Whether to connect a paired device by itself when it comes back.
        10 => fn set_auto_connect(device: u32, on: bool) -> Result<(), BluetoothError>;
        /// Makes the computer visible to devices nearby, which may then ask
        /// to pair, while this connection asks, three minutes at most
        /// (Settings and the Terminal).
        11 => fn set_visible(on: bool) -> Result<(), BluetoothError>;
        /// Renames the computer as other devices see it (Settings and the
        /// Terminal; kept across restarts).
        12 => fn set_name(name: String) -> Result<(), BluetoothError>;
        /// Sends [`BluetoothEvent`]s (ordinal [`BLUETOOTH_EVENT`]) on
        /// `events` until it is closed.
        13 => fn watch(events: Channel) -> Result<(), BluetoothError>;
        14 => fn diagnostics() -> Result<BluetoothDiagnostics, BluetoothError>;
    }
}

/// Formats an address as people write it: `00:1A:7D:DA:71:13`.
pub fn format_address(a: &Address) -> String {
    use core::fmt::Write;
    let mut s = String::with_capacity(17);
    for (i, b) in a.iter().enumerate() {
        if i > 0 {
            s.push(':');
        }
        let _ = write!(s, "{b:02X}");
    }
    s
}

/// Parses an address as [`format_address`] writes it (either case).
pub fn parse_address(s: &str) -> Option<Address> {
    let mut out = [0u8; 6];
    let mut parts = s.split(':');
    for b in out.iter_mut() {
        let p = parts.next()?;
        if p.len() != 2 {
            return None;
        }
        *b = u8::from_str_radix(p, 16).ok()?;
    }
    parts.next().is_none().then_some(out)
}

/// Whether `name` may be the computer's name: 1 to [`MAX_NAME`] bytes,
/// without control characters, and not only spaces.
pub fn valid_name(name: &str) -> bool {
    (1..=MAX_NAME).contains(&name.len()) && !name.chars().any(char::is_control) && !name.trim().is_empty()
}

/// Whether `pin` may answer a [`PairingPrompt::Pin`] (`secure` asks for 16
/// digits): 1 to 16 printable ASCII characters.
pub fn valid_pin(pin: &str, secure: bool) -> bool {
    let printable = pin.bytes().all(|b| (0x20..=0x7E).contains(&b));
    printable && if secure { pin.len() == 16 } else { (1..=16).contains(&pin.len()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    use ipc::{Decode, Decoder, Encode, Encoder};

    #[test]
    fn addresses_read_as_written() {
        let a = [0x00, 0x1A, 0x7D, 0xDA, 0x71, 0x13];
        assert_eq!(format_address(&a), "00:1A:7D:DA:71:13");
        assert_eq!(parse_address("00:1a:7d:da:71:13"), Some(a));
        assert_eq!(parse_address("00:1A:7D:DA:71"), None);
        assert_eq!(parse_address("00:1A:7D:DA:71:13:00"), None);
        assert_eq!(parse_address("00:1A:7D:DA:71:1"), None);
        assert_eq!(parse_address("00:1A:7D:DA:71:GG"), None);
    }

    #[test]
    fn names_and_pins() {
        assert!(valid_name("Veda"));
        assert!(valid_name("Café ☕"));
        assert!(!valid_name(""));
        assert!(!valid_name("   "));
        assert!(!valid_name("tab\there"));
        assert!(!valid_name(&"x".repeat(MAX_NAME + 1)));
        assert!(valid_pin("0000", false));
        assert!(!valid_pin("", false));
        assert!(!valid_pin("0000", true));
        assert!(valid_pin("0123456789abcdef", true));
        assert!(!valid_pin("12345678901234567", false));
    }

    #[test]
    fn secrets_stay_out_of_debug() {
        let key = LinkKey { peer: [1, 2, 3, 4, 5, 6], kind: 7, value: [0xAB; 16], pin_length: 0 };
        let shown = alloc::format!("{key:?}");
        assert!(!shown.contains("171") && !shown.contains("AB") && !shown.contains("ab"), "{shown}");
        let pin = PairingAnswer::Pin { pin: "8642".into() };
        assert!(!alloc::format!("{pin:?}").contains("8642"));
    }

    #[test]
    fn events_round_trip() {
        let ev = BluetoothEvent::PairingPrompt {
            device: 7,
            name: "WH-1000XM4".into(),
            prompt: PairingPrompt::Confirm { passkey: 123456, just_works: false },
        };
        let mut e = Encoder::new();
        ev.clone().encode(&mut e);
        let mut d = Decoder::new(&e.bytes, vec![]);
        assert_eq!(BluetoothEvent::decode(&mut d).unwrap(), ev);
        let key = LinkKey { peer: [9; 6], kind: 8, value: [3; 16], pin_length: 0 };
        let mut e = Encoder::new();
        key.clone().encode(&mut e);
        let mut d = Decoder::new(&e.bytes, vec![]);
        assert_eq!(LinkKey::decode(&mut d).unwrap(), key);
    }
}
