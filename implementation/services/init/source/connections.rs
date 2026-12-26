// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Connections: how many of them, and of services' names, programs may have
//! at `init`, and the ones that wait for their service.
//!
//! * **Bounds.** Each connection to `init` (a registry channel, one to the
//!   launcher), each that waits and each service registered is a handle of
//!   `init`'s, which has room for so many (a process's table for 65,536,
//!   its port for `abi::PORT_MAX_REGISTRATIONS`). So a program, with what
//!   it started, has a number of them at most, and all programs together
//!   another ([`Bounds`]): one that asks without end is refused, and the
//!   rest go on.
//! * **Waiting.** A connection waits, after those that came before it, until
//!   its service has registered, and until that has room for it
//!   ([`Waiting`]): its listener holds only so many that it has not taken.

use alloc::collections::{BTreeMap, VecDeque};
use alloc::string::{String, ToString};

use proto::init::ClientIdentity;

/// How many of something programs may have at `init`. What the system's
/// services have counts for none.
#[derive(Debug, Clone, Copy)]
pub struct Bounds {
    /// Each program may have so many, whatever the others have: they cannot
    /// keep it from the few it needs.
    pub few: usize,
    /// The most of one program.
    pub own: usize,
    /// The most of all programs, for what one has beyond its few.
    pub all: usize,
}

/// Connections to `init` that a program made: copies of its registry channel
/// (it makes one for each process it starts) and connections to the
/// launcher. The channel a process started with is not one of them.
pub const CONNECTIONS: Bounds = Bounds { few: 8, own: 1024, all: 4096 };

/// Connections that wait for their service.
pub const WAITING: Bounds = Bounds { few: 4, own: 64, all: 1024 };

/// The services a program registered: none is sure of one, as the answer to
/// `registry::list` holds the names of all.
pub const SERVICES: Bounds = Bounds { few: 0, own: 16, all: 256 };

/// The longest name of a service of a program's, in bytes.
pub const MAX_NAME: usize = 100;

/// The most services a registry channel can be confined to by name.
pub const MAX_CONFINED: usize = 64;

impl Bounds {
    /// Whether a program that has `own` may have one more, when all programs
    /// have `all`.
    pub fn admit(&self, own: usize, all: usize) -> bool {
        own < self.few || (own < self.own && all < self.all)
    }
}

/// The connections that wait for their service, each with who opened it.
#[derive(Debug)]
pub struct Waiting<C> {
    /// By service, in the order they came; none is empty.
    of: BTreeMap<String, VecDeque<(C, ClientIdentity)>>,
}

impl<C> Default for Waiting<C> {
    fn default() -> Waiting<C> {
        Waiting { of: BTreeMap::new() }
    }
}

impl<C> Waiting<C> {
    /// None yet.
    pub fn new() -> Waiting<C> {
        Waiting::default()
    }

    /// Has `connection` of `client` wait for `service`, after those that do
    /// already. Gives it back if `client` has as many waiting as it may
    /// ([`WAITING`]).
    pub fn add(&mut self, service: &str, connection: C, client: ClientIdentity) -> Result<(), (C, ClientIdentity)> {
        let (mut own, mut all) = (0, 0);
        for (_, who) in self.of.values().flatten() {
            own += usize::from(who.koid == client.koid);
            all += usize::from(!who.service);
        }
        // Programs do not take a system service's places, nor it theirs.
        if !WAITING.admit(own, if client.service { 0 } else { all }) {
            return Err((connection, client));
        }
        self.of.entry(service.to_string()).or_default().push_back((connection, client));
        Ok(())
    }

    /// Takes the connection that has waited the longest for `service`.
    pub fn next(&mut self, service: &str) -> Option<(C, ClientIdentity)> {
        let queue = self.of.get_mut(service)?;
        let next = queue.pop_front();
        if queue.is_empty() {
            self.of.remove(service);
        }
        next
    }

    /// Drops the connections that `is_wanted` says no one waits for any more.
    pub fn retain(&mut self, mut is_wanted: impl FnMut(&C) -> bool) {
        self.of.retain(|_, queue| {
            queue.retain(|(connection, _)| is_wanted(connection));
            !queue.is_empty()
        });
    }

    /// Whether a connection waits for `service`.
    pub fn has(&self, service: &str) -> bool {
        self.of.contains_key(service)
    }

    /// The services that connections wait for.
    pub fn services(&self) -> impl Iterator<Item = &str> {
        self.of.keys().map(String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use alloc::vec::Vec;

    use super::*;

    fn program(koid: u64) -> ClientIdentity {
        ClientIdentity { koid, app: true, ..Default::default() }
    }

    fn service(koid: u64) -> ClientIdentity {
        ClientIdentity { koid, service: true, ..Default::default() }
    }

    #[test]
    fn a_program_has_so_many_and_all_together_so_many() {
        let bounds = Bounds { few: 2, own: 5, all: 10 };
        assert!(bounds.admit(4, 4) && !bounds.admit(5, 5));
        // The others have what there is: a few it still has.
        assert!(bounds.admit(1, 10) && !bounds.admit(2, 10));
        // Every program the kernel lets `init` start may have its few, and
        // all together the rest, of the handles `init` has.
        for bounds in [CONNECTIONS, WAITING, SERVICES] {
            assert!(bounds.few < bounds.own && bounds.own < bounds.all);
        }
        let most = |b: Bounds| b.few * 1024 + b.all;
        assert!(most(CONNECTIONS) + most(WAITING) + most(SERVICES) < abi::PORT_MAX_REGISTRATIONS / 2);
        // The programs' services listed leave room for the system's.
        assert!(most(SERVICES) * (4 + MAX_NAME) < abi::CHANNEL_MAX_BYTES / 2);
    }

    #[test]
    fn connections_are_taken_in_the_order_they_came() {
        let mut waiting = Waiting::new();
        for (n, name) in [(1, "vfs"), (2, "audio"), (3, "vfs"), (4, "vfs")] {
            waiting.add(name, n, program(n)).unwrap();
        }
        assert_eq!(waiting.services().collect::<Vec<_>>(), ["audio", "vfs"]);
        let next = |waiting: &mut Waiting<u64>, name| waiting.next(name).map(|(n, who)| (n, who.koid));
        assert_eq!(next(&mut waiting, "vfs"), Some((1, 1)));
        // One that comes meanwhile is after those.
        waiting.add("vfs", 5, program(5)).unwrap();
        waiting.retain(|&n| n != 3);
        assert_eq!(next(&mut waiting, "vfs"), Some((4, 4)));
        assert_eq!(next(&mut waiting, "vfs"), Some((5, 5)));
        assert!(!waiting.has("vfs") && waiting.has("audio"));
        assert_eq!(next(&mut waiting, "vfs"), None);
        waiting.retain(|_| false);
        assert_eq!(waiting.services().count(), 0);
    }

    #[test]
    fn one_program_cannot_keep_the_others_from_waiting() {
        let mut waiting = Waiting::new();
        let mut had = 0;
        // Sixteen that connect without end have all the places.
        for koid in 1..=20 {
            had += (0..1000).take_while(|_| waiting.add("slow", (), program(koid)).is_ok()).count();
        }
        assert_eq!(had, WAITING.all + 4 * WAITING.few);
        // Another still has its few, a system service all of its own.
        let taken = |waiting: &mut Waiting<()>, who: &ClientIdentity| {
            (0..1000).take_while(|_| waiting.add("vfs", (), who.clone()).is_ok()).count()
        };
        assert_eq!(taken(&mut waiting, &program(99)), WAITING.few);
        assert_eq!(taken(&mut waiting, &service(100)), WAITING.own);
        // One refused is given back, for another attempt.
        assert_eq!(waiting.add("vfs", (), program(1)).unwrap_err().1.koid, 1);
    }
}
