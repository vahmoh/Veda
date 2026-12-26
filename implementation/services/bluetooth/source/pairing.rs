// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Pairing, one device at a time.
//!
//! This side pairs when the user asks: the controller makes the key, and
//! the prompts it brings go to the user (Settings, the Terminal), but for
//! those with nothing to compare (the user chose the device) and the usual
//! PIN of a legacy audio device. A device may ask to pair only while the
//! computer is visible, and then only if the user says yes, whatever kind
//! of pairing it is; asked at any other time, the answer is no, at once.
//! A pairing ends in a minute at most. Its key is kept (with the device's
//! name and class) once it ends well; the device is then allowed to connect
//! by itself, asked which services it has, and connected.

use proto::bluetooth::{
    Address, BluetoothError, BluetoothEvent, FailReason, LinkKey, LinkStatus, PairingAnswer, PairingPrompt,
};

use crate::Bluetooth;

/// How long a pairing may take, prompts included.
const PAIRING_MS: u64 = 60_000;

pub struct Pairing {
    pub address: Address,
    /// This side asked (else the device did, while the computer was
    /// visible).
    pub ours: bool,
    since_ms: u64,
    /// The prompt waiting for the user's answer.
    pub prompt: Option<PairingPrompt>,
    /// The usual PIN was tried.
    tried_pin: bool,
    /// The key it made, kept once the pairing ends well.
    key: Option<LinkKey>,
}

impl Pairing {
    pub fn deadline_ms(&self) -> u64 {
        self.since_ms + PAIRING_MS
    }
}

impl Bluetooth {
    /// Pairs with `address` (the user asked).
    pub fn start_pairing(&mut self, address: Address, now: u64) -> Result<(), BluetoothError> {
        if self.pairing.is_some() {
            return Err(BluetoothError::Busy);
        }
        if self.settings.devices.len() >= bluetooth::store::MAX_DEVICES {
            return Err(BluetoothError::LimitReached);
        }
        // A search slows pairing down: it waits.
        if self.discovering
            && let Some(c) = self.controller.as_mut()
        {
            let _ = c.discover(false);
            self.discovering = false;
        }
        let Some(c) = self.controller.as_mut() else { return Err(BluetoothError::NoAdapter) };
        if let Err(e) = c.pair(address) {
            self.log(alloc::format!("cannot pair with {}: {e:?}", self.device_name(&address)));
            return Err(BluetoothError::Busy);
        }
        self.log(alloc::format!("pairing with {}", self.device_name(&address)));
        self.pairing = Some(Pairing { address, ours: true, since_ms: now, prompt: None, tried_pin: false, key: None });
        self.dirty = true;
        Ok(())
    }

    /// Pairing asks something: the user, or this side answers.
    pub fn pairing_prompt(&mut self, peer: Address, prompt: PairingPrompt, now: u64) {
        // Another device, or one that asks unbidden: only while the computer
        // is visible, and then the user decides.
        if !self.pairing.as_ref().is_some_and(|p| p.address == peer) {
            if self.pairing.is_some() || !self.visible {
                self.log(alloc::format!("{} asked to pair; refused", self.device_name(&peer)));
                return self.refuse(peer);
            }
            let _ = self.id_of(&peer);
            self.log(alloc::format!("{} asks to pair", self.device_name(&peer)));
            self.pairing =
                Some(Pairing { address: peer, ours: false, since_ms: now, prompt: None, tried_pin: false, key: None });
        }
        let class = self.device_class(&peer);
        let Some(p) = self.pairing.as_mut() else { return };
        // What this side answers itself, for the pairing the user asked for.
        let automatic = match prompt {
            PairingPrompt::Confirm { just_works: true, .. } if p.ours => Some(PairingAnswer::Accept {}),
            PairingPrompt::Pin { secure: false } if p.ours && !p.tried_pin => {
                bluetooth::policy::automatic_pin(class).map(|pin| PairingAnswer::Pin { pin: pin.into() })
            }
            // A keyboard types it: nothing to answer.
            _ => None,
        };
        if let Some(answer) = automatic {
            if matches!(answer, PairingAnswer::Pin { .. }) {
                p.tried_pin = true;
            }
            if let Some(c) = self.controller.as_mut()
                && c.answer(peer, answer).is_err()
            {
                return self.pairing_failed(FailReason::AdapterFailure, now);
            }
            return;
        }
        p.prompt = Some(prompt);
        let name = self.device_name(&peer);
        if let Some(device) = self.known_id(&peer) {
            self.notify(BluetoothEvent::PairingPrompt { device, name, prompt });
        }
        self.dirty = true;
    }

    fn refuse(&mut self, peer: Address) {
        if let Some(c) = self.controller.as_mut() {
            let _ = c.answer(peer, PairingAnswer::Reject {});
        }
    }

    /// The user's answer to the prompt of the pairing with `address`.
    pub fn answer_prompt(&mut self, address: Address, answer: PairingAnswer, now: u64) -> Result<(), BluetoothError> {
        let Some(p) = self.pairing.as_mut().filter(|p| p.address == address) else {
            return Err(BluetoothError::NoPrompt);
        };
        let Some(prompt) = p.prompt else { return Err(BluetoothError::NoPrompt) };
        let fits = match (&answer, prompt) {
            (PairingAnswer::Reject {}, _) => true,
            (PairingAnswer::Accept {}, PairingPrompt::Confirm { .. }) => true,
            (PairingAnswer::Pin { pin }, PairingPrompt::Pin { secure }) => proto::bluetooth::valid_pin(pin, secure),
            (PairingAnswer::Passkey { passkey }, PairingPrompt::Passkey {}) => *passkey <= 999_999,
            _ => false,
        };
        if !fits {
            return Err(BluetoothError::BadAnswer);
        }
        p.prompt = None;
        let rejected = matches!(answer, PairingAnswer::Reject {});
        let result = match self.controller.as_mut() {
            Some(c) => c.answer(address, answer),
            None => return Err(BluetoothError::NoAdapter),
        };
        if rejected {
            self.pairing_failed(FailReason::Cancelled, now);
        } else if result.is_err() {
            self.pairing_failed(FailReason::AdapterFailure, now);
        }
        self.dirty = true;
        Ok(())
    }

    /// Stops pairing with `address` (the user asked).
    pub fn cancel_pairing(&mut self, address: Address, now: u64) {
        if self.pairing.as_ref().is_some_and(|p| p.address == address) {
            if let Some(c) = self.controller.as_mut() {
                let _ = c.cancel_pairing(address);
            }
            self.pairing_failed(FailReason::Cancelled, now);
        }
    }

    /// The controller made a key: kept with the pairing it is of; a device
    /// that asked to pair is paired by it (no other end is told).
    pub fn pairing_key(&mut self, key: LinkKey, store: bool, now: u64) {
        let Some(p) = self.pairing.as_mut().filter(|p| p.address == key.peer) else {
            // While the computer is visible Linux pairs by itself with a
            // device that asks for no confirmation (one without buttons or
            // a display may not). No one said yes to it: it goes, with its
            // key.
            if self.paired(&key.peer).is_none() {
                self.log(alloc::format!("{} paired unasked; refused", self.device_name(&key.peer)));
                self.load_keys();
                if let Some(c) = self.controller.as_mut() {
                    let _ = c.disconnect(key.peer);
                }
            }
            return;
        };
        if !store {
            // A pairing without a bond (the device asked for none): nothing
            // to keep, and this computer bonds always.
            self.log(alloc::format!("{} paired without bonding; not kept", self.device_name(&key.peer)));
            return;
        }
        p.key = Some(key);
        if !p.ours {
            self.pairing_succeeded(now);
        }
    }

    /// The pairing this side asked for ended.
    pub fn pairing_ended(&mut self, peer: Address, status: LinkStatus, now: u64) {
        if !self.pairing.as_ref().is_some_and(|p| p.address == peer) {
            return;
        }
        match status {
            LinkStatus::Success | LinkStatus::AlreadyPaired => self.pairing_succeeded(now),
            LinkStatus::Timeout => self.pairing_failed(FailReason::NoAnswer, now),
            LinkStatus::AuthenticationFailed => self.pairing_failed(FailReason::AuthenticationFailed, now),
            LinkStatus::Rejected => self.pairing_failed(FailReason::Rejected, now),
            LinkStatus::Cancelled => self.pairing_failed(FailReason::Cancelled, now),
            LinkStatus::NotPaired | LinkStatus::Failed => self.pairing_failed(FailReason::Rejected, now),
        }
    }

    pub fn pairing_tick(&mut self, now: u64) {
        let Some(p) = &self.pairing else { return };
        if now >= p.deadline_ms() {
            let address = p.address;
            if let Some(c) = self.controller.as_mut() {
                let _ = c.cancel_pairing(address);
            }
            self.pairing_failed(FailReason::NoAnswer, now);
        }
    }

    fn pairing_succeeded(&mut self, now: u64) {
        let Some(p) = self.pairing.take() else { return };
        let address = p.address;
        let name = self.device_name(&address);
        let Some(key) = p.key else {
            // Linux says it paired, but made no key to keep (a device
            // already paired with a key this side lost, which goes, so that
            // pairing again makes one).
            self.log(alloc::format!("{name} paired, but without a key to keep"));
            self.load_keys();
            if let Some(device) = self.known_id(&address) {
                self.notify(BluetoothEvent::PairingDone {
                    device,
                    name,
                    failure: Some(FailReason::AuthenticationFailed),
                });
            }
            self.counters.pairing_failures += 1;
            self.dirty = true;
            return;
        };
        let found = self.devices.found(&address).cloned();
        let class = self.device_class(&address);
        self.settings.devices.retain(|d| d.address != address);
        self.settings.devices.push(bluetooth::store::Paired {
            address,
            name: name.clone(),
            class: class.0,
            key: bluetooth::store::Key(key.value),
            key_type: key.kind,
            pin_length: key.pin_length,
            audio: found.as_ref().is_some_and(|f| f.audio()) || class.plays_audio(),
            avdtp: None,
            auto_connect: true,
            last_connected: 0,
        });
        self.save();
        // Linux lost it if the keys were loaded while it was not the
        // service's yet (another device paired unasked, or was forgotten).
        self.load_keys();
        if let Some(c) = self.controller.as_mut() {
            let _ = c.allow(address, true);
        }
        self.counters.pairings += 1;
        self.log(alloc::format!("paired with {name}"));
        if let Some(device) = self.known_id(&address) {
            self.notify(BluetoothEvent::PairingDone { device, name, failure: None });
        }
        self.dirty = true;
        // What it is for, then: connected, if it may play audio (its
        // services say).
        if p.ours || class.plays_audio() {
            let _ = self.connect_device(address, p.ours, now);
        }
    }

    pub fn pairing_failed(&mut self, reason: FailReason, _now: u64) {
        let Some(p) = self.pairing.take() else { return };
        let name = self.device_name(&p.address);
        self.log(alloc::format!("pairing with {name} failed: {reason}"));
        if p.key.is_some() {
            // It went as far as making a key, which is no paired device's.
            self.load_keys();
        }
        self.counters.pairing_failures += 1;
        if let Some(device) = self.known_id(&p.address) {
            self.notify(BluetoothEvent::PairingDone { device, name, failure: Some(reason) });
        }
        self.dirty = true;
    }
}
