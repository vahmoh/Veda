// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The controller a driver offered through `bluetoothdev`, and the calls
//! the service makes to it.
//!
//! Every call has a deadline: a driver that does not answer one in time,
//! or whose channel fails, is broken, and the service drops the controller
//! rather than wait (a driver of Linux's that hung must not freeze the
//! service); the driver offers it again once it works.

use alloc::vec::Vec;

use ipc::IpcError;
use proto::bluetooth::{
    Address, ChannelMode, ControllerConfig, ControllerError, ControllerInfo, ControllerStats, LinkInfo, LinkKey,
    PairingAnswer, Security, bluetoothdev_ctl,
};
use runtime::object::Channel;

/// How long a call to the driver may take: it waits up to six seconds for
/// Linux (switching off takes the links down first).
const CONTROL_TIMEOUT_NS: u64 = 8_000_000_000;

pub struct Controller {
    /// The `bluetoothdev` channel: the driver's events, and `PEER_CLOSED`
    /// when it goes.
    pub channel: Channel,
    ctl: bluetoothdev_ctl::Client,
    pub info: ControllerInfo,
    pub powered: bool,
    /// A call failed or timed out: the driver is not trusted to work any
    /// more, and the controller is dropped.
    pub broken: bool,
}

impl Controller {
    pub fn new(channel: Channel, control: Channel, info: ControllerInfo) -> Controller {
        let ctl = bluetoothdev_ctl::Client::new(control);
        ctl.set_timeout(CONTROL_TIMEOUT_NS);
        Controller { channel, ctl, info, powered: false, broken: false }
    }

    /// What a call did; one that failed or timed out breaks the controller.
    fn done<T>(&mut self, r: Result<Result<T, ControllerError>, IpcError>) -> Result<T, ControllerError> {
        match r {
            Ok(r) => r,
            Err(_) => {
                self.broken = true;
                Err(ControllerError::Failed)
            }
        }
    }

    pub fn set_powered(&mut self, on: bool) -> Result<(), ControllerError> {
        let r = self.ctl.set_powered(on);
        let r = self.done(r);
        if r.is_ok() {
            self.powered = on;
        }
        r
    }

    pub fn configure(&mut self, config: ControllerConfig) -> Result<(), ControllerError> {
        let r = self.ctl.configure(config);
        self.done(r)
    }

    pub fn set_visibility(
        &mut self,
        connectable: bool,
        discoverable: bool,
        bondable: bool,
    ) -> Result<(), ControllerError> {
        let r = self.ctl.set_visibility(connectable, discoverable, bondable);
        self.done(r)
    }

    pub fn discover(&mut self, on: bool) -> Result<(), ControllerError> {
        let r = self.ctl.discover(on);
        self.done(r)
    }

    pub fn load_keys(&mut self, keys: Vec<LinkKey>) -> Result<(), ControllerError> {
        let r = self.ctl.load_keys(keys);
        self.done(r)
    }

    pub fn allow(&mut self, peer: Address, allowed: bool) -> Result<(), ControllerError> {
        let r = self.ctl.allow(peer, allowed);
        self.done(r)
    }

    pub fn pair(&mut self, peer: Address) -> Result<(), ControllerError> {
        let r = self.ctl.pair(peer);
        self.done(r)
    }

    pub fn answer(&mut self, peer: Address, answer: PairingAnswer) -> Result<(), ControllerError> {
        let r = self.ctl.answer(peer, answer);
        self.done(r)
    }

    pub fn cancel_pairing(&mut self, peer: Address) -> Result<(), ControllerError> {
        let r = self.ctl.cancel_pairing(peer);
        self.done(r)
    }

    pub fn unpair(&mut self, peer: Address) -> Result<(), ControllerError> {
        let r = self.ctl.unpair(peer);
        self.done(r)
    }

    pub fn disconnect(&mut self, peer: Address) -> Result<(), ControllerError> {
        let r = self.ctl.disconnect(peer);
        self.done(r)
    }

    pub fn listen(&mut self, psm: u16, security: Security) -> Result<(), ControllerError> {
        let r = self.ctl.listen(psm, security);
        self.done(r)
    }

    pub fn open_channel(
        &mut self,
        id: u32,
        peer: Address,
        psm: u16,
        security: Security,
    ) -> Result<(), ControllerError> {
        let r = self.ctl.open_channel(id, peer, psm, security);
        self.done(r)
    }

    pub fn close_channel(&mut self, id: u32) {
        let r = self.ctl.close_channel(id);
        let _ = self.done(r);
    }

    pub fn set_mode(&mut self, id: u32, mode: ChannelMode) -> Result<(), ControllerError> {
        let r = self.ctl.set_mode(id, mode);
        self.done(r)
    }

    pub fn link_info(&mut self, peer: Address) -> Option<LinkInfo> {
        let r = self.ctl.link_info(peer);
        self.done(r).ok()
    }

    /// The driver's own counts (`None` if it does not answer; a call that
    /// fails like any other breaks the controller).
    pub fn stats(&mut self) -> Option<ControllerStats> {
        match self.ctl.stats() {
            Ok(s) => Some(s),
            Err(_) => {
                self.broken = true;
                None
            }
        }
    }
}
