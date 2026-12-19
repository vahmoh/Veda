// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! A bounded in-memory cache of sessions for resumption: TLS 1.3 tickets,
//! TLS 1.2 sessions and key exchange hints, keyed by server name.
//!
//! rustls' own `ClientSessionMemoryCache` needs `std` (or `hashbrown`); this
//! crate has neither on Veda, so the cache is its own. It is bounded in
//! server names and in tickets per server: a TLS 1.3 server chooses how many
//! tickets to send, and without a limit could grow the cache without end.
//!
//! Sessions hold key material for the resumed connection. rustls keeps the
//! secrets in `Zeroizing`, so forgetting an entry wipes them, and `Debug`
//! shows only the limits.

use alloc::collections::VecDeque;
use core::fmt;

use runtime::sync::Mutex;
use rustls::NamedGroup;
use rustls::client::{ClientSessionStore, Tls12ClientSessionValue, Tls13ClientSessionValue};
use rustls::pki_types::ServerName;

/// Server names the cache keeps by default.
pub(crate) const DEFAULT_SERVERS: usize = 32;

/// TLS 1.3 tickets kept per server name. Servers send at least two by
/// default; keeping a few lets consecutive connections resume.
const MAX_TLS13_TICKETS: usize = 4;

/// One server's session data.
struct ServerSessions {
    name: ServerName<'static>,
    /// The key exchange group last used with the server, so that a resumed
    /// handshake starts with a share for it.
    kx_hint: Option<NamedGroup>,
    /// The latest TLS 1.2 session (session id or ticket).
    tls12: Option<Tls12ClientSessionValue>,
    /// TLS 1.3 tickets, newest last: the newest is taken first for the next
    /// connection, and the oldest is dropped when full.
    tls13: VecDeque<Tls13ClientSessionValue>,
}

/// A bounded cache of sessions, one entry per server name.
pub(crate) struct SessionCache {
    /// Most server names kept (`0` keeps nothing).
    max_servers: usize,
    /// Server entries, oldest first: when full, the oldest is forgotten.
    servers: Mutex<VecDeque<ServerSessions>>,
}

impl SessionCache {
    pub(crate) fn new(max_servers: usize) -> SessionCache {
        SessionCache { max_servers, servers: Mutex::new(VecDeque::new()) }
    }

    /// Applies `edit` to the server's entry, adding one if there is room
    /// (forgetting the oldest when full). With no room at all (`0`), nothing
    /// is stored.
    fn edit(&self, name: &ServerName<'static>, edit: impl FnOnce(&mut ServerSessions)) {
        let mut servers = self.servers.lock();
        if let Some(entry) = servers.iter_mut().find(|entry| same(&entry.name, name)) {
            edit(entry);
            return;
        }
        if self.max_servers == 0 {
            return;
        }
        if servers.len() == self.max_servers {
            servers.pop_front();
        }
        let mut entry = ServerSessions {
            name: name.clone(),
            kx_hint: None,
            tls12: None,
            tls13: VecDeque::with_capacity(MAX_TLS13_TICKETS),
        };
        edit(&mut entry);
        servers.push_back(entry);
    }
}

/// Compares two server names, whatever lifetime they borrow their DNS names
/// from.
fn same<'a>(a: &ServerName<'a>, b: &ServerName<'a>) -> bool {
    a == b
}

impl ClientSessionStore for SessionCache {
    fn set_kx_hint(&self, server_name: ServerName<'static>, group: NamedGroup) {
        self.edit(&server_name, |entry| entry.kx_hint = Some(group));
    }

    fn kx_hint(&self, server_name: &ServerName<'_>) -> Option<NamedGroup> {
        let servers = self.servers.lock();
        servers.iter().find(|entry| same(&entry.name, server_name)).and_then(|entry| entry.kx_hint)
    }

    fn set_tls12_session(&self, server_name: ServerName<'static>, value: Tls12ClientSessionValue) {
        self.edit(&server_name, |entry| entry.tls12 = Some(value));
    }

    fn tls12_session(&self, server_name: &ServerName<'_>) -> Option<Tls12ClientSessionValue> {
        let servers = self.servers.lock();
        servers.iter().find(|entry| same(&entry.name, server_name)).and_then(|entry| entry.tls12.clone())
    }

    fn remove_tls12_session(&self, server_name: &ServerName<'static>) {
        let mut servers = self.servers.lock();
        if let Some(entry) = servers.iter_mut().find(|entry| same(&entry.name, server_name)) {
            entry.tls12 = None;
        }
    }

    fn insert_tls13_ticket(&self, server_name: ServerName<'static>, value: Tls13ClientSessionValue) {
        self.edit(&server_name, |entry| {
            if entry.tls13.len() == MAX_TLS13_TICKETS {
                entry.tls13.pop_front();
            }
            entry.tls13.push_back(value);
        });
    }

    fn take_tls13_ticket(&self, server_name: &ServerName<'static>) -> Option<Tls13ClientSessionValue> {
        let mut servers = self.servers.lock();
        servers.iter_mut().find(|entry| same(&entry.name, server_name)).and_then(|entry| entry.tls13.pop_back())
    }
}

impl fmt::Debug for SessionCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The entries hold key material; only the limit is shown.
        f.debug_struct("SessionCache").field("max_servers", &self.max_servers).finish()
    }
}
