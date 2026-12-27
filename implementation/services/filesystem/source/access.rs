// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Who may reach what, and how much of the VFS a program may hold.
//!
//! **Homes.** Each account's home, `/home/<name>`, is its own: a program
//! that runs as an account (as the registry identifies the client: what
//! the launcher started in its session, and what that started) reaches
//! that home and no other, and nothing else of `/home` but the installed
//! packages; listings of `/home` show it nothing more. Whatever else is or
//! comes to be in `/home` (another account's home, a home kept after its
//! account went) is out of its reach until it is its own: nothing is
//! shared by being put there. The system's processes (the services, and
//! what they start) reach every home, as they act for whoever is signed in.
//!
//! **Private directories.** `/home/.private/<service>` belongs to the
//! system service of that name: only it reaches what is inside, only
//! services reach `/home/.private` itself, and listings show a client no
//! private directory but its own. A service may give that up for a
//! connection (`vfs::renounce_private`), which is then treated as an
//! application's. `/tmp/.private/<service>` is the same service's in the
//! same way, for what it does not keep: like all of `/tmp` it is empty
//! after the next start. What can be had again belongs there (the compute
//! service's copy of NVIDIA's driver). And `/system/.private/<service>` is
//! the same service's in the system image, whose other files everyone
//! reads: what whoever built the system put in it for that service alone
//! (a development image's keys, which the agent asks language models
//! with). Nobody changes it, as nobody changes the image.
//!
//! **Installed packages.** `/home/packages` holds the files of the packages
//! installed: every program reads them (and runs the programs among them),
//! and only the package manager (`package-manager`, a system service that
//! has not renounced its private access) changes what is there, so that no
//! application can change what another runs, nor what the user installed.
//!
//! **The password of encrypted files** opens every account's home, so only
//! an administrator changes it, and only in Settings
//! ([`may_change_password`]).
//!
//! **Links.** A symbolic link leads an application no further than it could
//! go by itself. A system service could go further, and acts on what it
//! finds in people's homes and in `/tmp`. So a link leads it where whoever
//! may have made the link could go, and no further ([`Leader`]): one in a
//! home as that account's programs, one in `/tmp` to no home at all.
//!
//! **Places that stay.** The root, `/home`, `/tmp`, `/home/.private`,
//! `/tmp/.private` and `/home/packages` stay where they are: nothing
//! removes, moves or replaces them. Everything counts on them, and the
//! private directories are private only where the guard looks for them, so
//! moving `/home` would take them out from under it. Nor
//! does anything but the accounts service (`accounts`) remove, move or
//! replace a home, or anything else directly in `/home`: it makes them as
//! accounts are made, and takes them away as they go ([`Client::keeps`]).
//!
//! **Connections.** Every connection, a client's or an open file's, is a
//! handle in the VFS's one wait set; [`Connections`] keeps their number
//! small enough for the VFS to go through them all each time it waits, and
//! keeps any one program from taking most of them. A program is a client
//! as the registry knows it: what init started, with every process that
//! speaks for it through a copy of its registry channel, as a POSIX
//! program's children do, forked or started. Their connections are its
//! own, and so are the duplicates of the files it opened that they hold
//! (`fork` and `posix_spawn` give a child one of each file it has), or
//! that any other process holds: a file's connections count against the
//! program that opened it, as the VFS cannot tell who holds one.
//! Duplicates never take the last quarter of a program's connections:
//! whatever its children hold, it opens files still.

use alloc::collections::BTreeMap;
use alloc::string::{String, ToString};

use proto::accounts::SYSTEM_UID;
use proto::fs::FsError;
use proto::init::ClientIdentity;

use crate::{HOME, SYSTEM, TMP};

/// The directory in `/home`, the one in `/tmp`, and the one in the system
/// image, that holds the services' private directories.
pub const PRIVATE: &str = ".private";
/// The directory in `/home` that holds the installed packages' files.
pub const PACKAGES: &str = "packages";
/// The system service that alone changes what `/home/packages` holds.
pub const INSTALLER: &str = "package-manager";
/// The system service that alone makes, moves and removes homes.
pub const ACCOUNTS: &str = "accounts";
/// The application that alone changes the password of encrypted files.
pub const SETTINGS: &str = "settings";

/// Who a client is, as far as reaching homes and private directories goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Client<'a> {
    /// A system service that has not renounced its private directory.
    pub service: bool,
    /// Its name: a service's private directory has it.
    pub name: &'a str,
    /// The name in `/home` of the home of the account it runs as: the one
    /// home it reaches (an empty one reaches none). `None` for the system
    /// services, which reach every home.
    pub home: Option<&'a str>,
}

impl<'a> Client<'a> {
    /// The client a connection is, as the registry identifies it: of a
    /// system `service` or not, named `name`, whose account's home
    /// directory is `home`. A system service reaches every home; any other
    /// program its own (`/home/<name>`), and none if it has none there, as
    /// one whose program the registry no longer knows.
    pub fn new(service: bool, name: &'a str, home: &'a str) -> Client<'a> {
        let home = (!service).then(|| home.strip_prefix("/home/").filter(|n| !n.contains('/')).unwrap_or(""));
        Client { service, name, home }
    }

    /// The client once it has renounced its private directory: it reaches
    /// what an application does there, and the homes as it did (a service
    /// acts for whoever is signed in).
    pub fn renounced(self) -> Client<'a> {
        Client { service: false, ..self }
    }

    /// Whether `name`, in `/home`, is the client's: its own home, or any
    /// for a system service.
    fn owns(&self, name: &str) -> bool {
        self.home.is_none_or(|home| !home.is_empty() && home == name)
    }

    /// Whether the client may reach the path `comps`.
    pub fn may_reach(&self, comps: &[&str]) -> bool {
        match comps {
            [HOME | TMP | SYSTEM, PRIVATE] => self.service,
            [HOME | TMP | SYSTEM, PRIVATE, owner, ..] => self.service && *owner == self.name,
            [HOME, PACKAGES, ..] => true,
            [HOME, name, ..] => self.owns(name),
            _ => true,
        }
    }

    /// Whether the client may change `comps`, a path of the writable file
    /// system it reaches: anything but the installed packages, which only
    /// the package manager changes.
    pub fn may_change(&self, comps: &[&str]) -> bool {
        match comps {
            [HOME, PACKAGES, ..] => self.service && self.name == INSTALLER,
            _ => true,
        }
    }

    /// Whether a listing of directory `comps` shows the client the entry
    /// `name`.
    pub fn sees(&self, comps: &[&str], name: &str) -> bool {
        match comps {
            [HOME] => match name {
                PRIVATE => self.service,
                PACKAGES => true,
                home => self.owns(home),
            },
            [TMP | SYSTEM] => name != PRIVATE || self.service,
            [HOME | TMP | SYSTEM, PRIVATE] => self.service && name == self.name,
            _ => true,
        }
    }

    /// Whether `comps` (a path of the writable file system) stays where it
    /// is for the client: nothing removes, moves or replaces it. The places
    /// everything counts on stay for everyone; a home, and whatever else is
    /// directly in `/home`, for all but the accounts service.
    pub fn keeps(&self, comps: &[&str]) -> bool {
        match comps {
            [] | [HOME] | [HOME, PRIVATE] | [HOME, PACKAGES] | [TMP] | [TMP, PRIVATE] => true,
            [HOME, _] => !(self.service && self.name == ACCOUNTS),
            _ => false,
        }
    }
}

/// Who may have made the symbolic links that led on the way somewhere.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Leader {
    /// The service itself, in its private directory.
    Itself,
    /// The programs of the account whose home has this name.
    Account(String),
    /// Anyone.
    Anyone,
}

impl Leader {
    /// Who led there, once the link at `comps` was followed too.
    pub fn after(leader: Option<Leader>, comps: &[&str]) -> Leader {
        match (leader, comps) {
            (Some(Leader::Anyone), _) => Leader::Anyone,
            (leader, [HOME | TMP, PRIVATE, ..]) => leader.unwrap_or(Leader::Itself),
            (_, [HOME, name, ..]) if *name != PACKAGES => Leader::Account(name.to_string()),
            _ => Leader::Anyone,
        }
    }
}

impl<'a> Client<'a> {
    /// The client as far as links lead it that `leader` may have made.
    pub fn led_by(self, leader: &'a Leader) -> Client<'a> {
        let home = match leader {
            // An application goes where it could go by itself.
            _ if self.home.is_some() => return self,
            Leader::Itself => return self,
            Leader::Account(name) => name,
            Leader::Anyone => "",
        };
        Client { service: false, home: Some(home), ..self }
    }
}

/// Whether `who` may change the password that everyone's files are encrypted
/// with (`vfs::change_password`): Settings, as an administrator runs it.
pub fn may_change_password(who: &ClientIdentity) -> bool {
    who.app && !who.service && who.name == SETTINGS && who.uid != SYSTEM_UID && who.admin
}

/// Whether `comps` is a place no connection lends (`vfs::lend`): the root,
/// `/home`, anything directly in it (a home whole, the installed
/// packages, the private directories), or the private directories of
/// `/tmp` or of the system image.
pub fn unlendable(comps: &[&str]) -> bool {
    matches!(comps, [] | [HOME] | [HOME, _] | [TMP | SYSTEM, PRIVATE])
}

/// Connections the VFS serves at once, of all kinds (the listener for new
/// clients is one more). Each is a handle in its one wait set, which keeps
/// them registered with a port (that takes `abi::PORT_MAX_REGISTRATIONS`),
/// but goes through them all as it waits, to see what changed since the
/// last wait: with this many, some half a millisecond's work on a PC.
pub const MAX_CONNECTIONS: usize = 4096;
const _: () = assert!(MAX_CONNECTIONS < abi::PORT_MAX_REGISTRATIONS);

/// Connections of one program, its children's among them: its client
/// connections, the open files it opened and their duplicates, and its
/// requests waiting for locks. A quarter of all, so that no program can
/// take them all.
pub const MAX_PER_PROGRAM: usize = MAX_CONNECTIONS / 4;

/// The duplicates of open files among a program's connections, at most
/// (`file::duplicate`: one for each file a child has of its parent's,
/// forked or started, and for each descriptor sent with `SCM_RIGHTS`): all
/// but a quarter, which the program keeps for what it opens.
pub const MAX_DUPLICATES_PER_PROGRAM: usize = MAX_PER_PROGRAM - MAX_PER_PROGRAM / 4;

/// How many connections each program has, by process id.
#[derive(Debug, Default)]
pub struct Connections {
    per_program: BTreeMap<u64, Held>,
    total: usize,
}

/// A program's connections: all of them, and the duplicates among them.
#[derive(Debug, Default)]
struct Held {
    all: usize,
    duplicates: usize,
}

impl Connections {
    /// No connections yet.
    pub fn new() -> Connections {
        Connections::default()
    }

    /// Counts a new connection of program `koid` (a client's, an open
    /// file's first, a request's waiting for a lock), or refuses it with
    /// `TooMany` when the program, or the VFS, has as many as it may.
    pub fn admit(&mut self, koid: u64) -> Result<(), FsError> {
        self.count(koid, false)
    }

    /// Counts a duplicate of the connection of a file that program `koid`
    /// opened, or refuses it with `TooMany` when the program has as many
    /// duplicates or connections as it may, or the VFS as many connections.
    pub fn admit_duplicate(&mut self, koid: u64) -> Result<(), FsError> {
        self.count(koid, true)
    }

    fn count(&mut self, koid: u64, duplicate: bool) -> Result<(), FsError> {
        let mine = self.per_program.entry(koid).or_default();
        let room = mine.all < MAX_PER_PROGRAM && (!duplicate || mine.duplicates < MAX_DUPLICATES_PER_PROGRAM);
        if self.total >= MAX_CONNECTIONS || !room {
            if mine.all == 0 {
                self.per_program.remove(&koid);
            }
            return Err(FsError::TooMany);
        }
        mine.all += 1;
        mine.duplicates += usize::from(duplicate);
        self.total += 1;
        Ok(())
    }

    /// Forgets a connection of program `koid` that closed, which
    /// [`admit`](Self::admit) counted.
    pub fn release(&mut self, koid: u64) {
        self.forget(koid, false);
    }

    /// Forgets a duplicate of program `koid` that closed.
    pub fn release_duplicate(&mut self, koid: u64) {
        self.forget(koid, true);
    }

    fn forget(&mut self, koid: u64, duplicate: bool) {
        let Some(mine) = self.per_program.get_mut(&koid) else { return };
        // What was never counted changes nothing.
        let of_that_kind = if duplicate { mine.duplicates } else { mine.all - mine.duplicates };
        if of_that_kind == 0 {
            return;
        }
        mine.all -= 1;
        mine.duplicates -= usize::from(duplicate);
        if mine.all == 0 {
            self.per_program.remove(&koid);
        }
        self.total -= 1;
    }

    /// The connections open now.
    pub fn total(&self) -> usize {
        self.total
    }
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/filesystem/access/tests.rs"]
mod tests;
