// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Bluetooth for applications: the adapter's switch, the devices paired
//! and nearby, pairing, connecting and forgetting them, status events and
//! diagnostics (through the Bluetooth service's `bluetooth` protocol).
//!
//! ```ignore
//! use bluetooth::client;
//! client::discover(true)?;
//! for d in client::devices()? {
//!     println!("{} ({}){}", d.name, d.kind.label(), if d.paired { ", paired" } else { "" });
//! }
//! client::pair(device.id)?;
//! ```
//!
//! Pairing and connecting happen in the background: the calls return once
//! they have started, and how they go shows in [`devices`] and in the
//! events of a [`Watcher`], which brings pairing's prompts too.
//!
//! Looking for devices ([`discover`]) and being visible to them
//! ([`set_visible`]) last while the process's connection to the service
//! asks for them, two and three minutes at most. Changing Bluetooth is for
//! the desktop, the agent, Settings and the Terminal; answering prompts,
//! visibility, the computer's name, addresses and diagnostics are for
//! Settings and the Terminal (`BluetoothError::Denied` otherwise).

use alloc::string::String;
use alloc::vec::Vec;

pub use proto::bluetooth::{
    AdapterState, BluetoothCounters, BluetoothDiagnostics, BluetoothError, BluetoothEvent, BluetoothStatus, DeviceInfo,
    DeviceKind, DeviceState, FailReason, LogEntry, PairingAnswer, PairingPrompt, StreamInfo, format_address,
    valid_name, valid_pin,
};

use ipc::IpcError;
use proto::bluetooth::{BLUETOOTH_EVENT, bluetooth};
use runtime::object::Channel;
use runtime::sync::Mutex;
use runtime::time::Duration;

static CLIENT: Mutex<Option<bluetooth::Client>> = Mutex::new(None);

/// Errors of the Bluetooth API.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// The Bluetooth service is not running.
    Unavailable,
    /// The service refused the request.
    Refused(BluetoothError),
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Error::Unavailable => f.write_str("the Bluetooth service is not running"),
            Error::Refused(e) => write!(f, "{e}"),
        }
    }
}

/// Whether the Bluetooth service is running.
pub fn available() -> bool {
    proto::with_registry(|r| r.list().map(|l| l.iter().any(|n| n == bluetooth::NAME)).unwrap_or(false)).unwrap_or(false)
}

/// Runs `f` on the process's connection, connecting first; a call that
/// fails because the connection did (the service restarted) is made once
/// more on a new one.
fn with_client<R>(mut f: impl FnMut(&bluetooth::Client) -> Result<R, IpcError>) -> Result<R, Error> {
    let mut slot = CLIENT.lock();
    for _ in 0..2 {
        if slot.is_none() {
            if !available() {
                return Err(Error::Unavailable);
            }
            let ch = proto::connect(bluetooth::NAME).map_err(|_| Error::Unavailable)?;
            let c = bluetooth::Client::new(ch);
            // The service answers at once; do not hang if it is stuck.
            c.set_timeout(10_000_000_000);
            *slot = Some(c);
        }
        match f(slot.as_ref().expect("connected")) {
            Ok(r) => return Ok(r),
            Err(_) => *slot = None,
        }
    }
    Err(Error::Unavailable)
}

fn flat<T>(r: Result<Result<T, BluetoothError>, Error>) -> Result<T, Error> {
    r?.map_err(Error::Refused)
}

pub fn status() -> Result<BluetoothStatus, Error> {
    with_client(|c| c.status())
}

/// Turns Bluetooth on or off (kept across restarts).
pub fn set_powered(on: bool) -> Result<(), Error> {
    flat(with_client(|c| c.set_powered(on)))
}

/// The paired devices, then those found nearby.
pub fn devices() -> Result<Vec<DeviceInfo>, Error> {
    with_client(|c| c.devices())
}

/// Looks for devices nearby while `on`, two minutes at most.
pub fn discover(on: bool) -> Result<(), Error> {
    flat(with_client(|c| c.discover(on)))
}

/// Pairs with `device`, then connects it.
pub fn pair(device: u32) -> Result<(), Error> {
    flat(with_client(|c| c.pair(device)))
}

/// Answers the prompt of the pairing with `device`.
pub fn answer(device: u32, answer: PairingAnswer) -> Result<(), Error> {
    flat(with_client(|c| c.answer(device, answer.clone())))
}

pub fn connect(device: u32) -> Result<(), Error> {
    flat(with_client(|c| c.connect(device)))
}

pub fn disconnect(device: u32) -> Result<(), Error> {
    flat(with_client(|c| c.disconnect(device)))
}

/// Unpairs `device`, or stops pairing with it.
pub fn forget(device: u32) -> Result<(), Error> {
    flat(with_client(|c| c.forget(device)))
}

pub fn set_auto_connect(device: u32, on: bool) -> Result<(), Error> {
    flat(with_client(|c| c.set_auto_connect(device, on)))
}

/// Makes the computer visible to devices nearby while `on`, three minutes
/// at most.
pub fn set_visible(on: bool) -> Result<(), Error> {
    flat(with_client(|c| c.set_visible(on)))
}

pub fn set_name(name: &str) -> Result<(), Error> {
    flat(with_client(|c| c.set_name(String::from(name))))
}

/// The service's log and counters (for Settings and the Terminal).
pub fn diagnostics() -> Result<BluetoothDiagnostics, Error> {
    flat(with_client(|c| c.diagnostics()))
}

/// The device of `name` (as people would say it: case and spaces aside),
/// paired ones first.
pub fn find(devices: &[DeviceInfo], name: &str) -> Option<DeviceInfo> {
    let fold = |s: &str| s.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect::<String>();
    let wanted = fold(name);
    if wanted.is_empty() {
        return None;
    }
    let pick = |matches: &dyn Fn(&str) -> bool| -> Option<&DeviceInfo> {
        let mut found = devices.iter().filter(|d| matches(&fold(&d.name)));
        let first = found.clone().next();
        found.find(|d| d.paired).or(first)
    };
    pick(&|n| n == wanted).or_else(|| pick(&|n| n.contains(wanted.as_str()))).cloned()
}

/// A channel of Bluetooth events (status changes, devices found and
/// changed, pairing's prompts and ends, failed connections). The current
/// status arrives first.
pub struct Watcher {
    channel: Channel,
}

impl Watcher {
    pub fn new() -> Result<Watcher, Error> {
        let (mine, theirs) = Channel::create().map_err(|_| Error::Unavailable)?;
        let mut theirs = Some(theirs);
        flat(with_client(|c| match theirs.take() {
            Some(ch) => c.watch(ch),
            // Sent already, on a connection that failed: the service has it
            // or is gone.
            None => Ok(Err(BluetoothError::LimitReached)),
        }))?;
        Ok(Watcher { channel: mine })
    }

    /// The channel to wait on (readable when an event is pending).
    pub fn handle(&self) -> &Channel {
        &self.channel
    }

    /// The next pending event, without blocking. `Err` means the service
    /// went away (make a new watcher once it is back).
    pub fn try_next(&self) -> Result<Option<BluetoothEvent>, Error> {
        match self.channel.read() {
            Ok(msg) => match ipc::decode_event::<BluetoothEvent>(msg) {
                Ok((BLUETOOTH_EVENT, ev)) => Ok(Some(ev)),
                _ => Ok(None),
            },
            Err(abi::Error::ShouldWait) => Ok(None),
            Err(_) => Err(Error::Unavailable),
        }
    }

    /// Waits up to `timeout` for the next event.
    pub fn next(&self, timeout: Duration) -> Result<Option<BluetoothEvent>, Error> {
        let deadline = runtime::time::deadline_after(timeout);
        loop {
            if let Some(ev) = self.try_next()? {
                return Ok(Some(ev));
            }
            match self.channel.wait(abi::signals::READABLE | abi::signals::PEER_CLOSED, deadline) {
                Ok(s) if s & abi::signals::READABLE != 0 => continue,
                Ok(_) => return Err(Error::Unavailable),
                Err(_) => return Ok(None),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(id: u32, name: &str, paired: bool) -> DeviceInfo {
        DeviceInfo {
            id,
            address: [0; 6],
            name: name.into(),
            kind: DeviceKind::Headphones,
            paired,
            state: DeviceState::Disconnected,
            pairing: false,
            audio: true,
            playing: false,
            in_range: true,
            rssi: -60,
            auto_connect: true,
            last_connected: 0,
        }
    }

    #[test]
    fn devices_are_found_by_what_people_call_them() {
        let list = [device(1, "WH-1000XM4", false), device(2, "Kitchen speaker", true), device(3, "wh-1000xm4", true)];
        // An exact name, the paired device first.
        assert_eq!(find(&list, "WH-1000XM4").map(|d| d.id), Some(3));
        // Part of a name, spaces and case aside.
        assert_eq!(find(&list, "kitchenspeaker").map(|d| d.id), Some(2));
        assert_eq!(find(&list, "kitchen").map(|d| d.id), Some(2));
        assert_eq!(find(&list, "radio"), None);
        assert_eq!(find(&list, "  "), None);
    }
}
