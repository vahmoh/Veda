// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! One browser at a time: the first registers the service `browser`; one
//! started later hands it the addresses it was given (none: a new tab) and
//! ends. Two would share one set of files (cookies, storage, history),
//! which nothing would keep them from writing at once.

use abi::{RawHandle, signals};
use ipc::Channel;

/// The service's name: the browser's own.
const NAME: &str = "browser";
/// The ordinal of a request to open addresses.
const OPEN: u32 = 1;
/// The most browsers started later that are heard at a time.
const MAX_CLIENTS: usize = 16;

pub enum Claim {
    /// This is the browser: it serves the others.
    First(Instance),
    /// Another runs, which has the addresses.
    Running,
    /// No service could be had: this browser runs on its own.
    Alone,
}

/// Claims the browser for this process, or hands `urls` to the one that
/// has it.
pub fn claim(urls: &[String]) -> Claim {
    if let Ok(listener) = proto::register(NAME) {
        return Claim::First(Instance { listener, clients: Vec::new() });
    }
    match proto::connect(NAME) {
        Ok(channel) if ipc::send_event(&channel, OPEN, urls.to_vec()).is_ok() => Claim::Running,
        _ => Claim::Alone,
    }
}

/// The browser's service: the browsers started later, which say what to
/// open.
pub struct Instance {
    listener: Channel,
    clients: Vec<Channel>,
}

impl Instance {
    /// What to wait on.
    pub fn wait_handles(&self) -> Vec<(RawHandle, u32)> {
        let mut out = vec![(self.listener.raw(), signals::READABLE)];
        out.extend(self.clients.iter().map(|c| (c.raw(), signals::READABLE | signals::PEER_CLOSED)));
        out
    }

    /// The requests that came: each the addresses to open (none: a new
    /// tab).
    pub fn requests(&mut self) -> Vec<Vec<String>> {
        for (client, _) in proto::accept_waiting(&self.listener) {
            if self.clients.len() < MAX_CLIENTS {
                self.clients.push(client);
            }
        }
        let mut out = Vec::new();
        // Each says one thing, then goes.
        self.clients.retain(|client| {
            ipc::turn(|| {
                if let Ok((OPEN, urls)) = ipc::decode_event::<Vec<String>>(client.read()?) {
                    out.push(urls);
                }
                Ok(())
            })
        });
        out
    }
}
