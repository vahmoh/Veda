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
//! service's copy of NVIDIA's driver).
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

use crate::{HOME, TMP};

/// The directory in `/home`, and the one in `/tmp`, that holds the
/// services' private directories.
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

    /// Whether the client may reach `comps`, a path of the writable file
    /// system.
    pub fn may_reach(&self, comps: &[&str]) -> bool {
        match comps {
            [HOME | TMP, PRIVATE] => self.service,
            [HOME | TMP, PRIVATE, owner, ..] => self.service && *owner == self.name,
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

    /// Whether a listing of directory `comps` (of the writable file system)
    /// shows the client the entry `name`.
    pub fn sees(&self, comps: &[&str], name: &str) -> bool {
        match comps {
            [HOME] => match name {
                PRIVATE => self.service,
                PACKAGES => true,
                home => self.owns(home),
            },
            [TMP] => name != PRIVATE || self.service,
            [HOME | TMP, PRIVATE] => self.service && name == self.name,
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
/// `/tmp`.
pub fn unlendable(comps: &[&str]) -> bool {
    matches!(comps, [] | [HOME] | [HOME, _] | [TMP, PRIVATE])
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
mod tests {
    use super::*;
    use crate::USER;

    const AGENT: Client = Client { service: true, name: "agent", home: None };
    const SHELL: Client = Client { service: true, name: "shell", home: None };
    const APP: Client = Client { service: false, name: "agent", home: Some(USER) };
    const ALICE: Client = Client { service: false, name: "files", home: Some("alice") };

    #[test]
    fn private_directories_are_their_services_alone() {
        let key = [HOME, PRIVATE, "agent", "key"];
        assert!(AGENT.may_reach(&key) && AGENT.may_reach(&[HOME, PRIVATE]));
        assert!(!SHELL.may_reach(&key) && SHELL.may_reach(&[HOME, PRIVATE]));
        // An application named like the service, or the service once it
        // has renounced its access, is an application there.
        let renounced = AGENT.renounced();
        for c in [APP, renounced] {
            assert!(!c.may_reach(&key) && !c.may_reach(&[HOME, PRIVATE, "agent"]) && !c.may_reach(&[HOME, PRIVATE]));
            assert!(c.may_reach(&[HOME, USER, PRIVATE]) && c.may_reach(&[HOME]) && c.may_reach(&[]));
        }
        // Listings show each its own.
        assert!(AGENT.sees(&[HOME], PRIVATE) && !APP.sees(&[HOME], PRIVATE) && APP.sees(&[HOME], USER));
        assert!(AGENT.sees(&[HOME, PRIVATE], "agent") && !AGENT.sees(&[HOME, PRIVATE], "shell"));
        assert!(!APP.sees(&[HOME, PRIVATE], "agent"));
        assert!(APP.sees(&[HOME, USER], PRIVATE));
    }

    /// Links lead a service as far as whoever may have made them could go,
    /// and an application as far as it could go by itself.
    #[test]
    fn links_lead_no_one_too_far() {
        let led = |client: Client<'static>, links: &[&[&str]], to: &[&str]| {
            let leader = links.iter().fold(None, |leader, link| Some(Leader::after(leader, link))).unwrap();
            client.led_by(&leader).may_reach(to)
        };
        let (mine, tmp, packages) = ([HOME, "alice", "link"], [TMP, "link"], [HOME, PACKAGES, "link"]);
        let secret = [HOME, PRIVATE, "agent", "key"];
        let bobs = [HOME, "bob", "diary"];
        // From a home: what that account's programs reach.
        assert!(led(AGENT, &[&mine], &[HOME, "alice", "notes"]));
        assert!(led(AGENT, &[&mine], &[TMP, "x"]) && led(AGENT, &[&mine], &packages));
        assert!(!led(AGENT, &[&mine], &bobs) && !led(AGENT, &[&mine], &secret));
        // From where anyone may have made it: no home.
        for link in [&tmp[..], &packages, &["link"]] {
            assert!(!led(AGENT, &[link], &bobs) && !led(AGENT, &[link], &secret));
            assert!(led(AGENT, &[link], &[TMP, "x"]));
            // Nor does one that follows lead on from there.
            assert!(!led(AGENT, &[link, &mine], &[HOME, "alice", "notes"]));
        }
        assert!(!led(AGENT, &[&mine, &tmp], &[HOME, "alice", "notes"]));
        // Its own lead it anywhere, and take nothing back.
        assert!(led(AGENT, &[&secret], &bobs) && led(AGENT, &[&secret], &secret));
        assert!(!led(AGENT, &[&mine, &secret], &bobs));
        // What only one service changes, no link changes for it.
        const PACKAGER: Client = Client { service: true, name: INSTALLER, home: None };
        let leader = Leader::after(None, &tmp);
        assert!(PACKAGER.may_change(&packages) && !PACKAGER.led_by(&leader).may_change(&packages));
        // An application.
        for link in [&mine[..], &tmp, &packages] {
            assert!(led(ALICE, &[link], &[HOME, "alice", "notes"]) && !led(ALICE, &[link], &bobs));
        }
    }

    /// What a service does not keep is its own as what it keeps is.
    #[test]
    fn private_directories_in_tmp_are_their_services_alone() {
        const COMPUTE: Client = Client { service: true, name: "compute", home: None };
        let file = [TMP, PRIVATE, "compute", "driver", "620.73.04", "lib", "libcuda.so.620.73.04"];
        assert!(COMPUTE.may_reach(&file) && COMPUTE.may_reach(&[TMP, PRIVATE]) && COMPUTE.may_change(&file));
        assert!(
            !AGENT.may_reach(&file) && !AGENT.may_reach(&[TMP, PRIVATE, "compute"]) && AGENT.may_reach(&[TMP, PRIVATE])
        );
        // An application, one named like the service, and the service once
        // it has renounced its access reach none of it, and are not shown it.
        let named = Client { service: false, name: "compute", home: Some(USER) };
        for c in [APP, ALICE, named, COMPUTE.renounced()] {
            assert!(!c.may_reach(&file) && !c.may_reach(&[TMP, PRIVATE, "compute"]) && !c.may_reach(&[TMP, PRIVATE]));
            assert!(!c.sees(&[TMP], PRIVATE) && !c.sees(&[TMP, PRIVATE], "compute"));
            // The rest of /tmp is everyone's, a `.private` deeper in it too.
            assert!(c.may_reach(&[TMP]) && c.may_reach(&[TMP, "x", PRIVATE]) && c.sees(&[TMP], "x"));
        }
        assert!(COMPUTE.sees(&[TMP], PRIVATE) && COMPUTE.sees(&[TMP, PRIVATE], "compute"));
        assert!(AGENT.sees(&[TMP], PRIVATE) && !AGENT.sees(&[TMP, PRIVATE], "compute"));
        // It stays where the guard looks for it, and is lent to no one.
        for c in [COMPUTE, APP, Client { service: true, name: ACCOUNTS, home: None }] {
            assert!(c.keeps(&[TMP, PRIVATE]) && !c.keeps(&[TMP, PRIVATE, "compute"]) && !c.keeps(&[TMP, "x"]));
        }
        assert!(unlendable(&[TMP, PRIVATE]) && !unlendable(&[TMP, PRIVATE, "compute"]) && !unlendable(&[TMP]));
        assert!(unlendable(&[HOME, PRIVATE]) && unlendable(&[HOME, USER]) && !unlendable(&[HOME, USER, "x"]));
    }

    #[test]
    fn each_accounts_home_is_its_own() {
        let mine = [HOME, "alice", "Documents", "notes.txt"];
        let theirs = [HOME, USER, "Documents", "notes.txt"];
        assert!(ALICE.may_reach(&mine) && ALICE.may_reach(&[HOME, "alice"]));
        assert!(!ALICE.may_reach(&theirs) && !ALICE.may_reach(&[HOME, USER]));
        assert!(APP.may_reach(&theirs) && !APP.may_reach(&mine));
        // Nor anything else of /home but the packages: a Linux root left
        // there, a home kept after its account went, one to come.
        for elsewhere in ["linux", "bob", "alice2", "alicex", ".", ""] {
            assert!(!ALICE.may_reach(&[HOME, elsewhere, "x"]), "{elsewhere}");
            assert!(!ALICE.sees(&[HOME], elsewhere), "{elsewhere}");
        }
        assert!(ALICE.may_reach(&[HOME, PACKAGES, "bin", "hello"]) && ALICE.sees(&[HOME], PACKAGES));
        // Listings of /home show an account its own home alone.
        assert!(ALICE.sees(&[HOME], "alice") && !ALICE.sees(&[HOME], USER) && !ALICE.sees(&[HOME], PRIVATE));
        // What is not in /home is everyone's still.
        assert!(ALICE.may_reach(&[TMP, "x"]) && ALICE.may_reach(&[HOME]) && ALICE.may_reach(&[]));
        // The system services reach every home, and see each, a service that
        // renounced its private directory too.
        for c in [AGENT, SHELL, AGENT.renounced()] {
            assert!(c.may_reach(&mine) && c.may_reach(&theirs) && c.sees(&[HOME], "alice") && c.sees(&[HOME], USER));
        }
    }

    #[test]
    fn homes_come_from_the_identity() {
        assert_eq!(Client::new(false, "files", "/home/alice"), ALICE);
        assert_eq!(Client::new(false, "agent", "/home/user").home, Some(USER));
        // A system service reaches every home, whatever its identity says.
        assert_eq!(Client::new(true, "shell", ""), SHELL);
        assert_eq!(Client::new(true, "shell", "/home/alice").home, None);
        // Any other program without a home of /home (one whose program the
        // registry no longer knows) reaches none.
        for odd in ["", "/home/", "/home/a/b", "/elsewhere/alice", "home/alice", "/home"] {
            let c = Client::new(false, "x", odd);
            assert_eq!(c.home, Some(""), "{odd:?}");
            assert!(!c.may_reach(&[HOME, "a"]) && !c.may_reach(&[HOME, USER]) && !c.sees(&[HOME], "alice"), "{odd}");
            assert!(c.may_reach(&[HOME, PACKAGES]) && c.may_reach(&[TMP]), "{odd}");
        }
    }

    #[test]
    fn only_the_packages_service_changes_the_installed_packages() {
        const PACKAGES_SERVICE: Client = Client { service: true, name: INSTALLER, home: None };
        let program = [HOME, PACKAGES, "bin", "hello"];
        assert!(PACKAGES_SERVICE.may_change(&program) && PACKAGES_SERVICE.may_change(&[HOME, PACKAGES]));
        // Everyone else reads and runs them, and changes the rest.
        let renounced = PACKAGES_SERVICE.renounced();
        let app = Client { service: false, name: INSTALLER, home: Some(USER) };
        for c in [AGENT, SHELL, APP, renounced, app] {
            assert!(!c.may_change(&program) && !c.may_change(&[HOME, PACKAGES]), "{c:?}");
            assert!(c.may_reach(&program) && c.sees(&[HOME], PACKAGES));
            assert!(c.may_change(&[HOME, USER, PACKAGES]) && c.may_change(&[HOME, "packages-old"]));
            assert!(c.may_change(&[TMP, PACKAGES, "x"]) && c.may_change(&[HOME]));
        }
    }

    #[test]
    fn the_namespace_stays_put() {
        const ACCOUNTS_SERVICE: Client = Client { service: true, name: ACCOUNTS, home: None };
        for c in [AGENT, SHELL, APP, ALICE, ACCOUNTS_SERVICE] {
            for fixed_place in [&[][..], &[HOME], &[HOME, PRIVATE], &[HOME, PACKAGES], &[TMP]] {
                assert!(c.keeps(fixed_place), "{fixed_place:?} for {c:?}");
            }
            for free in [
                &[HOME, USER, "Documents"][..],
                &[HOME, PRIVATE, "agent"],
                &[HOME, PACKAGES, "bin"],
                &[TMP, "x"],
                &["elsewhere"],
            ] {
                assert!(!c.keeps(free), "{free:?} for {c:?}");
            }
        }
        // Homes, and all else directly in /home, are the accounts service's
        // to take away.
        for home in [USER, "alice", "linux"] {
            assert!(!ACCOUNTS_SERVICE.keeps(&[HOME, home]));
            for c in [AGENT, SHELL, APP, ALICE] {
                assert!(c.keeps(&[HOME, home]), "{home} for {c:?}");
            }
        }
        // An application named like it is not it.
        assert!(Client { service: false, name: ACCOUNTS, home: Some("alice") }.keeps(&[HOME, "alice"]));
    }

    #[test]
    fn an_administrator_changes_the_password_of_the_files_in_settings() {
        let settings = ClientIdentity {
            koid: 7,
            name: SETTINGS.into(),
            app: true,
            uid: proto::accounts::FIRST_UID,
            home: "/home/alice".into(),
            admin: true,
            ..ClientIdentity::default()
        };
        assert!(may_change_password(&settings));
        // Neither a standard account, nor another program of an
        // administrator's, one that the command line asks for among them.
        assert!(!may_change_password(&ClientIdentity { admin: false, ..settings.clone() }));
        for name in ["terminal", "install", "Settings", ""] {
            let other = ClientIdentity { name: name.into(), requested: true, ..settings.clone() };
            assert!(!may_change_password(&other), "{name:?}");
        }
        // Nor a service that calls itself Settings, or one that no account
        // runs, or that the registry does not know.
        assert!(!may_change_password(&ClientIdentity { service: true, ..settings.clone() }));
        assert!(!may_change_password(&ClientIdentity { uid: SYSTEM_UID, ..settings.clone() }));
        assert!(!may_change_password(&ClientIdentity { app: false, ..settings }));
        assert!(!may_change_password(&ClientIdentity::default()));
    }

    #[test]
    fn no_home_is_lent_whole() {
        for whole in [&[][..], &[HOME], &[HOME, USER], &[HOME, "alice"], &[HOME, PACKAGES]] {
            assert!(unlendable(whole), "{whole:?}");
        }
        for part in [&[HOME, USER, "Documents"][..], &[TMP], &[TMP, "x"], &["system"]] {
            assert!(!unlendable(part), "{part:?}");
        }
    }

    #[test]
    fn connections_are_bounded_per_program_and_in_all() {
        let mut c = Connections::new();
        for _ in 0..MAX_PER_PROGRAM {
            c.admit(1).unwrap();
        }
        assert_eq!(c.admit(1), Err(FsError::TooMany));
        // Others still get theirs, until there are no more.
        let mut koid = 2;
        while c.total() < MAX_CONNECTIONS {
            if c.admit(koid).is_err() {
                koid += 1;
            }
        }
        assert_eq!(c.admit(koid + 1), Err(FsError::TooMany));
        // A connection closing makes room.
        c.release(1);
        assert_eq!(c.admit(1), Ok(()));
        assert_eq!(c.admit(koid + 1), Err(FsError::TooMany));
        c.release(koid);
        assert_eq!(c.admit(koid + 1), Ok(()));
        // Releasing what was never admitted changes nothing.
        let total = c.total();
        c.release(9_999);
        assert_eq!(c.total(), total);
    }

    #[test]
    fn duplicates_leave_a_program_room_to_open_files() {
        let mut c = Connections::new();
        // Its children hold as many duplicates of its files as they may...
        for _ in 0..MAX_DUPLICATES_PER_PROGRAM {
            c.admit_duplicate(1).unwrap();
        }
        assert_eq!(c.admit_duplicate(1), Err(FsError::TooMany));
        // ...and it opens files still, up to its share.
        for _ in MAX_DUPLICATES_PER_PROGRAM..MAX_PER_PROGRAM {
            c.admit(1).unwrap();
        }
        assert_eq!(c.admit(1), Err(FsError::TooMany));
        // A file closing makes room for a file, not a duplicate; a duplicate
        // closing, for a duplicate.
        c.release(1);
        assert_eq!(c.admit_duplicate(1), Err(FsError::TooMany));
        assert_eq!(c.admit(1), Ok(()));
        c.release_duplicate(1);
        assert_eq!(c.admit_duplicate(1), Ok(()));
        // Another program's are its own; one that opened all it may has no
        // room for duplicates.
        for _ in 0..MAX_PER_PROGRAM {
            c.admit(2).unwrap();
        }
        assert_eq!(c.admit_duplicate(2), Err(FsError::TooMany));
        // Releasing what was never admitted, of either kind, changes
        // nothing.
        c.admit_duplicate(3).unwrap();
        let total = c.total();
        c.release(3);
        c.release_duplicate(2);
        c.release_duplicate(9_999);
        assert_eq!(c.total(), total);
    }
}
