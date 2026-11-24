// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The `bluetooth` protocol for applications. What each may do depends on
//! who it is (`bluetoothd::rights`): changing Bluetooth is for the desktop
//! shell, the agent, Settings and the Terminal; answering pairing's
//! prompts, visibility, the computer's name, addresses and diagnostics for
//! Settings and the Terminal.

use alloc::string::String;
use alloc::vec::Vec;

use bluetoothd::rights::Rights;
use proto::bluetooth::{
    Address, BluetoothDiagnostics, BluetoothError, BluetoothStatus, DeviceInfo, PairingAnswer, bluetooth, valid_name,
};
use runtime::object::Channel;

use crate::{Bluetooth, DISCOVERY_MS, VISIBILITY_MS, link, without_addresses};

pub struct Session<'a> {
    pub b: &'a mut Bluetooth,
    pub now: u64,
    /// The client's connection, and its process.
    pub key: u64,
    pub owner: u64,
    pub rights: Rights,
}

impl Session<'_> {
    fn may_change(&self) -> Result<(), BluetoothError> {
        if self.rights.change { Ok(()) } else { Err(BluetoothError::Denied) }
    }

    fn may_answer(&self) -> Result<(), BluetoothError> {
        if self.rights.answer { Ok(()) } else { Err(BluetoothError::Denied) }
    }

    fn ready(&self) -> Result<(), BluetoothError> {
        match &self.b.controller {
            None => Err(BluetoothError::NoAdapter),
            Some(c) if c.broken => Err(BluetoothError::NoAdapter),
            Some(c) if !c.powered => Err(BluetoothError::Off),
            Some(_) => Ok(()),
        }
    }

    /// The address of the device of `id`.
    fn device(&self, id: u32) -> Result<Address, BluetoothError> {
        self.b.devices.address(id).ok_or(BluetoothError::NoSuchDevice)
    }

    /// Holds (`on`) or lets go of a request of this connection's in
    /// `holds`, for `ms` from now.
    fn hold(holds: &mut Vec<(u64, u64)>, key: u64, on: bool, until: u64) {
        holds.retain(|(k, _)| *k != key);
        if on {
            holds.push((key, until));
        }
    }
}

impl bluetooth::Server for Session<'_> {
    fn status(&mut self) -> BluetoothStatus {
        let s = self.b.status();
        if self.rights.inspect {
            return s;
        }
        match without_addresses(proto::bluetooth::BluetoothEvent::StatusChanged { status: s }) {
            proto::bluetooth::BluetoothEvent::StatusChanged { status } => status,
            _ => unreachable!("a status stays a status"),
        }
    }

    fn set_powered(&mut self, on: bool) -> Result<(), BluetoothError> {
        self.may_change()?;
        if self.b.controller.is_none() {
            return Err(BluetoothError::NoAdapter);
        }
        // Kept, and carried out by the loop (`apply_power`): the controller
        // takes a while to switch, which the caller does not wait for.
        if self.b.settings.powered != on {
            self.b.settings.powered = on;
            self.b.save();
        }
        self.b.dirty = true;
        Ok(())
    }

    fn devices(&mut self) -> Vec<DeviceInfo> {
        let mut list = self.b.device_list();
        if !self.rights.inspect {
            for d in &mut list {
                d.address = [0; 6];
            }
        }
        list
    }

    fn discover(&mut self, on: bool) -> Result<(), BluetoothError> {
        self.may_change()?;
        if on {
            self.ready()?;
        }
        Session::hold(&mut self.b.discovery, self.key, on, self.now + DISCOVERY_MS);
        self.b.dirty = true;
        Ok(())
    }

    fn pair(&mut self, device: u32) -> Result<(), BluetoothError> {
        self.may_change()?;
        self.ready()?;
        let address = self.device(device)?;
        if self.b.paired(&address).is_some() {
            return self.b.connect_device(address, true, self.now);
        }
        self.b.start_pairing(address, self.now)
    }

    fn answer(&mut self, device: u32, answer: PairingAnswer) -> Result<(), BluetoothError> {
        self.may_answer()?;
        let address = self.device(device)?;
        self.b.answer_prompt(address, answer, self.now)
    }

    fn connect(&mut self, device: u32) -> Result<(), BluetoothError> {
        self.may_change()?;
        self.ready()?;
        let address = self.device(device)?;
        self.b.connect_device(address, true, self.now)
    }

    fn disconnect(&mut self, device: u32) -> Result<(), BluetoothError> {
        self.may_change()?;
        let address = self.device(device)?;
        self.b.log(alloc::format!("disconnecting {} (asked)", self.b.device_name(&address)));
        self.b.disconnect_device(address, self.now)
    }

    fn forget(&mut self, device: u32) -> Result<(), BluetoothError> {
        self.may_change()?;
        let address = self.device(device)?;
        self.b.cancel_pairing(address, self.now);
        if self.b.paired(&address).is_none() {
            return Ok(());
        }
        let name = self.b.device_name(&address);
        self.b.drop_link(address, true);
        if let Some(c) = self.b.controller.as_mut() {
            let _ = c.unpair(address);
            let _ = c.allow(address, false);
        }
        self.b.settings.devices.retain(|d| d.address != address);
        self.b.devices.forget(&address);
        self.b.log(alloc::format!("forgot {name}"));
        self.b.dirty = true;
        if self.b.save() { Ok(()) } else { Err(BluetoothError::Storage) }
    }

    fn set_auto_connect(&mut self, device: u32, on: bool) -> Result<(), BluetoothError> {
        self.may_change()?;
        let address = self.device(device)?;
        let p = self.b.paired_mut(&address).ok_or(BluetoothError::NotPaired)?;
        p.auto_connect = on;
        self.b.dirty = true;
        if self.b.save() { Ok(()) } else { Err(BluetoothError::Storage) }
    }

    fn set_visible(&mut self, on: bool) -> Result<(), BluetoothError> {
        self.may_answer()?;
        if on {
            self.ready()?;
        }
        // Applied by the loop, as searches are.
        Session::hold(&mut self.b.visibility, self.key, on, self.now + VISIBILITY_MS);
        self.b.dirty = true;
        Ok(())
    }

    fn set_name(&mut self, name: String) -> Result<(), BluetoothError> {
        self.may_answer()?;
        let name = String::from(name.trim());
        if !valid_name(&name) {
            return Err(BluetoothError::BadName);
        }
        self.b.settings.name = Some(name.clone());
        let saved = self.b.save();
        self.b.log(alloc::format!("the computer is now called {name}"));
        let config = self.b.controller_config();
        if let Some(c) = self.b.controller.as_mut() {
            let _ = c.configure(config);
        }
        if saved { Ok(()) } else { Err(BluetoothError::Storage) }
    }

    fn watch(&mut self, events: Channel) -> Result<(), BluetoothError> {
        if self.b.add_watcher(events, self.owner, self.rights) { Ok(()) } else { Err(BluetoothError::LimitReached) }
    }

    fn diagnostics(&mut self) -> Result<BluetoothDiagnostics, BluetoothError> {
        if !self.rights.inspect {
            return Err(BluetoothError::Denied);
        }
        let mut counters = self.b.counters;
        if let Some(a) = &self.b.audio {
            counters.media_packets += a.sent;
            counters.media_dropped += a.dropped;
            counters.underruns += a.underrun_frames;
        }
        Ok(BluetoothDiagnostics {
            status: self.b.status(),
            counters,
            stream: link::stream_info(self.b),
            log: self.b.log_lines(),
            controller: self.b.controller.as_mut().and_then(|c| c.stats()),
        })
    }
}
