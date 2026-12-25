// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Protocols of the Veda system services.
//!
//! Each submodule declares one service protocol with `ipc::protocol!`,
//! together with its wire types. Clients connect to a service by name through
//! the [`registry`], which `init` implements.

#![no_std]

extern crate alloc;

pub mod accounts;
pub mod agent;
pub mod audio;
pub mod block;
pub mod bluetooth;
pub mod compute;
pub mod display;
pub mod displaydev;
pub mod fs;
pub mod gpu;
pub mod init;
pub mod input;
pub mod installer;
pub mod instance;
pub mod lock;
pub mod media;
pub mod models;
pub mod net;
pub mod netring;
pub mod packages;
pub mod password;
pub mod pci;
pub mod screensaver;
pub mod shell;
pub mod startup;
pub mod tty;
pub mod wlan;

pub use fs::vfs;
pub use init::{launcher, registry};

use runtime::object::Channel;

/// Connects to a named service through the registry channel the process
/// received at startup. Returns the client end of a new connection.
pub fn connect(name: &str) -> Result<Channel, ServiceError> {
    let (client, server) = Channel::create().map_err(|_| ServiceError::Unavailable)?;
    match with_registry(|r| r.connect(name.into(), server))? {
        Ok(Ok(())) => Ok(client),
        Ok(Err(_)) => Err(ServiceError::NotFound),
        Err(_) => Err(ServiceError::Unavailable),
    }
}

/// Errors from [`connect`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServiceError {
    /// No registry channel or the registry is gone.
    Unavailable,
    /// No such service.
    NotFound,
}

static REGISTRY: runtime::sync::Mutex<Option<registry::Client>> = runtime::sync::Mutex::new(None);

/// Runs `f` with this process's registry client. Calls from several threads
/// are serialised so their replies cannot interleave.
pub fn with_registry<R>(f: impl FnOnce(&registry::Client) -> R) -> Result<R, ServiceError> {
    let mut slot = REGISTRY.lock();
    if slot.is_none() {
        let h = runtime::env::take_handle(abi::startup::role::REGISTRY).ok_or(ServiceError::Unavailable)?;
        *slot = Some(registry::Client::new(Channel::from_handle(h)));
    }
    Ok(f(slot.as_ref().unwrap()))
}

/// In a process `process_fork` made: `registry` is its registry channel (a
/// clone its original made for it), in place of the original's, which
/// reaches nothing there.
///
/// # Safety
/// As `runtime::sync::Mutex::reset_after_fork`: in the copy, before it has
/// another thread.
pub unsafe fn forked(registry: Channel) {
    // SAFETY: per the caller.
    unsafe { REGISTRY.reset_after_fork(Some(registry::Client::new(registry))) };
}

/// Registers this process as the provider of service `name`. Returns the
/// listener on which new connections arrive.
pub fn register(name: &str) -> Result<Channel, ServiceError> {
    let (listener, theirs) = Channel::create().map_err(|_| ServiceError::Unavailable)?;
    match with_registry(|r| r.register(name.into(), theirs))? {
        Ok(Ok(())) => Ok(listener),
        _ => Err(ServiceError::Unavailable),
    }
}

/// Reads one pending connection from a service listener.
pub fn accept(listener: &Channel) -> Option<Channel> {
    accept_with_identity(listener).map(|(ch, _)| ch)
}

/// Reads one pending connection and who opened it.
pub fn accept_with_identity(listener: &Channel) -> Option<(Channel, init::ClientIdentity)> {
    let msg = listener.read().ok()?;
    match ipc::decode_event::<(Channel, init::ClientIdentity)>(msg) {
        Ok((init::LISTENER_CONNECT, (ch, id))) => Some((ch, id)),
        _ => None,
    }
}
