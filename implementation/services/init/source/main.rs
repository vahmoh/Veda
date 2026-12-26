// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! `init` — the first user-space process.
//!
//! * Starts the system services and the desktop shell from the initrd, giving
//!   each only the capabilities it needs (narrow hardware resources).
//! * Implements the service **registry**: every process gets a registry
//!   channel; services register by name and clients connect by name.
//!   Connections to a service that has not registered yet, or has as many
//!   to take as its listener holds, wait. How many a program may have
//!   waiting, and at init, is bounded ([`init::connections`]). Each
//!   connection carries the client's identity (its process, which init
//!   knows from the registry channel it came through). System services may
//!   register any name, and the names they register stay theirs; other
//!   programs only names of their own. A registry channel can be confined
//!   to a few services, for good (`registry::confine`), as are the channels
//!   cloned from it.
//! * Implements the **launcher** service: starting programs of the system
//!   image and installed applications, the system image's and the
//!   installed packages' (read through the VFS, never waiting for it: see
//!   [`apps`]), listing and ending tasks, and power control, each as far
//!   as the caller's identity allows (see [`Init::end`]). What it starts
//!   runs its threads at [`APPLICATION_PRIORITY`] at most, and, like the
//!   programs the kernel command line asks for, is an application's memory
//!   class (`abi::memory_class`): when memory runs out, the kernel ends one
//!   of them before any system service.
//! * Holds the **session** at the computer's screen, which the accounts
//!   service begins and ends (`init::sessions`): what the launcher starts
//!   runs as its account, which every connection's identity carries, and
//!   ends with it. What an application started and left running as it
//!   ended (a job in the background) is the application's still: init
//!   keeps who that was for as long.

#![no_std]
#![no_main]

extern crate alloc;

mod apps;
#[cfg(target_arch = "x86_64")]
#[path = "architectures/amd64/mod.rs"]
mod architecture;
#[cfg(target_arch = "aarch64")]
#[path = "architectures/arm64/mod.rs"]
mod architecture;
mod boot;

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use abi::startup::role;
use abi::{resource_kind, signals};
use init::connections::{self, Waiting};
use init::sessions::{self, Sessions};
use ipc::WaitSet;
use proto::fs::vfs;
use proto::init::{
    AppInfo, ClientIdentity, LISTENER_CONNECT, LaunchError, RegistryError, SessionUser, TASK_EVENT, TaskEvent,
    TaskInfo, launcher, registry,
};
use runtime::object::{Channel, Handle, Process, Resource, Vmo};
use runtime::println;

runtime::entry!(main);

/// What a channel served by init speaks.
enum ConnKind {
    /// A process's registry channel (the koid of the process, if known),
    /// and the services it is confined to, if it is
    /// (`registry::confine`).
    Registry { owner: u64, confined: Option<BTreeSet<String>> },
    /// A launcher connection, and who opened it.
    Launcher { who: ClientIdentity },
}

struct Conn {
    channel: Channel,
    kind: ConnKind,
    /// The program that made it, of whose connections it is one
    /// ([`connections::CONNECTIONS`]): none for a system service's, and for
    /// the registry channel a process started with.
    counts_for: Option<u64>,
}

/// A service, as a process registered it.
struct Service {
    /// Its number among the wait keys ([`SERVICE_KEY`]).
    number: u64,
    /// Where it hears of new connections.
    listener: Channel,
    /// The process that registered it, as identities name it.
    owner: u64,
}

/// Why init started a process, which decides what the process may ask of
/// init, and how high its threads may run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// A system service (restarted if it exits and is restartable).
    Service,
    /// A program the kernel command line asked for (`run=`, `systest`):
    /// chosen by the machine's owner, as the services are, so it may manage
    /// the system's processes (systest ends the window system to see it
    /// restarted) and run as high as they may.
    Requested,
    /// An application or program started through the launcher, whose
    /// threads run at [`APPLICATION_PRIORITY`] at most.
    Launched,
}

/// The highest priority the threads of what the launcher starts may run at,
/// and of the processes they start in turn: the system services' own. The
/// scheduler runs the highest-priority threads ready, so an application's
/// thread above it that never waited would keep the services (the window
/// system, input, this launcher) from its processor; at it, they take
/// turns. The system's processes may go up to `REALTIME` (the sound mixer
/// runs at `HIGH`).
const APPLICATION_PRIORITY: usize = abi::priority::NORMAL;

/// The account a process runs as, and the session it runs in: none (0),
/// and no account, for the system's processes.
#[derive(Debug, Clone, Default)]
pub struct RunsAs {
    pub session: u64,
    pub user: SessionUser,
}

impl RunsAs {
    /// What the system's processes run as.
    pub fn system() -> RunsAs {
        RunsAs::default()
    }
}

/// A process started by init.
struct Child {
    name: String,
    process: Process,
    origin: Origin,
    runs: RunsAs,
    /// It has ended, but something it started runs on, which speaks for it,
    /// as its registry channel is the application's, and ends with its
    /// session.
    has_ended: bool,
}

/// The applications through which an administrator manages the system,
/// which may end its processes as well as applications: Task Manager, and
/// the Terminal's `kill -f` (the programs the Terminal starts speak for
/// it).
const MANAGERS: [&str; 2] = ["task-manager", "terminal"];

/// How far up its parents init looks for whether a process is an
/// application's (process trees are shallow; an unknown lineage counts as
/// the system's).
const MAX_ANCESTORS: usize = 64;

pub struct Init {
    /// Init's own process id: no one may end init.
    koid: u64,
    root: Resource,
    initrd: initrd::Archive<'static>,
    initrd_vmo: Vmo,
    framebuffer: Option<Vmo>,
    boot_info: Option<Vmo>,
    /// The firmware's variables (only the device manager's, which gives
    /// them to the driver VM).
    firmware_variables: Option<Vmo>,
    /// The key to the person's files, until the file system service starts:
    /// it is that service's alone.
    home_key: Option<Handle>,
    services: BTreeMap<String, Service>,
    /// Names registered by system services: only system services may
    /// register them again (after a restart).
    reserved: BTreeSet<String>,
    /// The connections that wait for their service: the services' ends.
    waiting: Waiting<Channel>,
    conns: BTreeMap<u64, Conn>,
    children: BTreeMap<u64, Child>,
    /// The system image's applications, and every application: those and
    /// the installed packages'.
    system_apps: Vec<AppInfo>,
    apps: Vec<AppInfo>,
    /// What init reads of the installed packages through the VFS.
    installed: apps::Installed,
    next_key: u64,
    /// Recent restart times of each supervised service.
    restarts: BTreeMap<String, Vec<u64>>,
    /// Channels that receive [`TaskEvent`]s (from `launcher::watch`).
    watchers: Vec<Channel>,
    /// The session at the computer's screen.
    sessions: Sessions,
    /// The programs the kernel command line asks for wait for the first
    /// session, to start in it.
    requested_waiting: bool,
}

const CHILD_KEY: u64 = 1 << 48;
/// The wait key of init's connection to the VFS.
const VFS_KEY: u64 = 1 << 47;
/// The wait keys of the services that connections wait for.
const SERVICE_KEY: u64 = 1 << 46;

/// Whether the other end of `channel` has closed.
fn is_closed(channel: &Channel) -> bool {
    channel.wait(signals::PEER_CLOSED, 0).is_ok_and(|s| s & signals::PEER_CLOSED != 0)
}

/// Every process the kernel lists, however many there are (some that have
/// ended among them).
fn processes() -> Vec<abi::ProcessInfo> {
    // With room for more than were there, if they were more than the room
    // it had.
    let mut infos = alloc::vec![abi::ProcessInfo::default(); 256];
    loop {
        let n = runtime::object::process_list(&mut infos).unwrap_or(0);
        if n <= infos.len() {
            infos.truncate(n);
            return infos;
        }
        infos = alloc::vec![abi::ProcessInfo::default(); n + 32];
    }
}

/// A program to start: a file of the system image, or one read whole
/// through the VFS (into a VMO of its own, and its size).
pub enum Image<'a> {
    System(initrd::File<'static>),
    Read(&'a Vmo, usize),
}

impl Init {
    /// Makes a connection to init: the other end.
    fn add_conn(&mut self, kind: ConnKind, counts_for: Option<u64>) -> Result<Channel, abi::Error> {
        let (ours, theirs) = Channel::create()?;
        self.next_key += 1;
        self.conns.insert(self.next_key, Conn { channel: ours, kind, counts_for });
        Ok(theirs)
    }

    /// Makes a connection to init for `client`, which asked for it, if it
    /// may have one more ([`connections::CONNECTIONS`]).
    fn add_conn_for(&mut self, client: &ClientIdentity, kind: ConnKind) -> Result<Channel, RegistryError> {
        let counts_for = (!client.service).then_some(client.koid);
        if counts_for.is_some() {
            let counted = self.conns.values().filter_map(|c| c.counts_for);
            let (own, all) = counted.fold((0, 0), |(own, all), k| (own + usize::from(k == client.koid), all + 1));
            if !connections::CONNECTIONS.admit(own, all) {
                println!("{} (process {}) has too many connections to init; refused one", client.name, client.koid);
                return Err(RegistryError::Denied);
            }
        }
        self.add_conn(kind, counts_for).map_err(|_| RegistryError::Denied)
    }

    /// The services registry connection `key` is confined to, if it is.
    fn confinement(&self, key: u64) -> Option<&BTreeSet<String>> {
        match self.conns.get(&key) {
            Some(Conn { kind: ConnKind::Registry { confined, .. }, .. }) => confined.as_ref(),
            _ => None,
        }
    }

    /// Whether registry connection `key` may reach service `name`.
    fn reaches(&self, key: u64, name: &str) -> bool {
        self.confinement(key).is_none_or(|names| names.contains(name))
    }

    /// The identity of the process that owns registry connection `key`.
    fn identity(&self, key: u64) -> ClientIdentity {
        let owner = match self.conns.get(&key) {
            Some(Conn { kind: ConnKind::Registry { owner, .. }, .. }) => *owner,
            _ => 0,
        };
        match self.children.get(&owner) {
            Some(c) => ClientIdentity {
                koid: owner,
                name: c.name.clone(),
                service: c.origin == Origin::Service,
                app: c.origin != Origin::Service,
                requested: c.origin == Origin::Requested,
                uid: c.runs.user.uid,
                home: c.runs.user.home.clone(),
                admin: c.runs.user.admin,
            },
            None => ClientIdentity { koid: owner, ..Default::default() },
        }
    }

    /// The program at `path` in the system image, and its path in the file
    /// system (`/system/...`), which it is told it was started from.
    fn program(&self, path: &str) -> Option<(initrd::File<'static>, String)> {
        let p = path.trim_start_matches('/').trim_start_matches("system/");
        self.initrd.find(p).map(|f| (f, alloc::format!("/system/{p}")))
    }

    /// Starts `path` from the system image with a registry channel plus
    /// `extra` handles, as `runs`.
    pub fn spawn(
        &mut self,
        name: &str,
        path: &str,
        args: &[String],
        extra: Vec<(u32, Handle)>,
        origin: Origin,
        runs: RunsAs,
    ) -> Result<u64, LaunchError> {
        let (file, file_path) = self.program(path).ok_or(LaunchError::NotFound)?;
        self.spawn_image(name, &file_path, args, extra, origin, runs, Image::System(file))
    }

    /// Starts the program `image`, which is the file at `path`, with a
    /// registry channel plus `extra` handles, as `runs`: an account's
    /// program with its `HOME`, `USER` and `LOGNAME`, the system's without.
    pub fn spawn_image(
        &mut self,
        name: &str,
        path: &str,
        args: &[String],
        extra: Vec<(u32, Handle)>,
        origin: Origin,
        runs: RunsAs,
        image: Image,
    ) -> Result<u64, LaunchError> {
        // Whose it is follows once the process has an id.
        let unknown = ConnKind::Registry { owner: 0, confined: None };
        let registry = self.add_conn(unknown, None).map_err(|_| LaunchError::NoMemory)?;
        let environment = (runs.session != 0).then(|| sessions::environment(&runs.user));
        let mut spawn = runtime::process::Spawn::new(name).path(path).handle(role::REGISTRY, registry.into_handle());
        for a in args {
            spawn = spawn.arg(a);
        }
        for var in environment.iter().flatten() {
            spawn = spawn.env(var);
        }
        for (r, h) in extra {
            spawn = spawn.handle(r, h);
        }
        if origin == Origin::Launched {
            spawn = spawn.max_priority(APPLICATION_PRIORITY);
        }
        // What is not a system service is ended before any of them when
        // memory runs out, and what it starts in turn.
        if origin != Origin::Service {
            spawn = spawn.memory_class(abi::memory_class::APPLICATION);
        }
        // A program linked dynamically (a package's, say) starts with the
        // system's dynamic linker, from the system image's pages.
        let linker = |path: &str| {
            let (file, _) = self.program(path)?;
            Some((self.initrd_vmo.slice(file.offset as usize, file.data.len()).ok()?, file.data.len()))
        };
        spawn = spawn.dynamic_linker(&linker);
        // A Linux program (a package's) runs on Veda's Linux compatibility,
        // a program of the system image too.
        spawn = spawn.linux_compatibility(&linker);
        let started = match image {
            // It runs from the image's pages, which every process running
            // it shares (from a copy of them if they cannot be had).
            Image::System(file) => match self.initrd_vmo.slice(file.offset as usize, file.data.len()) {
                Ok(pages) => spawn.start_file(&pages, file.data.len()),
                Err(_) => spawn.start(file.data),
            },
            // From the copy of the file that the VFS made for init, which
            // nothing else changes.
            Image::Read(vmo, len) => spawn.start_file(vmo, len),
        };
        let process = started.map_err(|e| {
            println!("failed to start {}: {}", path, e);
            match e {
                runtime::process::SpawnError::NotExecutable
                | runtime::process::SpawnError::BadElf(_)
                | runtime::process::SpawnError::Incompatible
                | runtime::process::SpawnError::OtherDynamicLinker
                | runtime::process::SpawnError::NoDynamicLinker
                | runtime::process::SpawnError::NoLinuxCompatibility => LaunchError::BadImage,
                runtime::process::SpawnError::Kernel(abi::Error::NoMemory) => LaunchError::NoMemory,
                _ => LaunchError::Failed,
            }
        })?;
        let koid = process.0.koid();
        println!("started {} (process {})", name, koid);
        // Attribute the registry channel we just created to this process.
        if let Some(c) = self.conns.get_mut(&self.next_key) {
            c.kind = ConnKind::Registry { owner: koid, confined: None };
        }
        self.children.insert(koid, Child { name: name.to_string(), process, origin, runs, has_ended: false });
        Ok(koid)
    }

    /// What a program the launcher starts for `who` runs as
    /// (`init::sessions`): an application's own account and session, or
    /// for the system's processes the session on now. Whoever init does not
    /// know (what a system service that ended left running) is neither, and
    /// starts nothing.
    pub fn runs_for(&self, who: &ClientIdentity) -> Result<RunsAs, LaunchError> {
        let caller = &self.children.get(&who.koid).ok_or(LaunchError::Denied)?.runs;
        let of_application = (caller.session != 0).then_some((caller.session, &caller.user));
        let (session, user) = self.sessions.runs_for(of_application)?;
        Ok(RunsAs { session, user })
    }

    /// `launcher::begin_session`, for `who`: the accounts service alone.
    fn begin_session(&mut self, who: &ClientIdentity, user: SessionUser) -> Result<u64, LaunchError> {
        if !sessions::may_change(who) {
            println!("{} may not begin a session", who.name);
            return Err(LaunchError::Denied);
        }
        let (uid, name) = (user.uid, user.name.clone());
        let id = self.sessions.begin(user)?;
        println!("session {id} began: {name} (user {uid})");
        // The programs the kernel command line asks for start in the first.
        if core::mem::take(&mut self.requested_waiting) {
            boot::start_requested(self);
        }
        Ok(id)
    }

    /// `launcher::end_session`, for `who`: the accounts service alone. Every
    /// process that runs in the session ends, with what it started, and what
    /// those that ended before have left.
    fn end_session(&mut self, who: &ClientIdentity, id: u64) -> Result<(), LaunchError> {
        if !sessions::may_change(who) {
            println!("{} may not end a session", who.name);
            return Err(LaunchError::Denied);
        }
        let user = self.sessions.end(id)?;
        let mut ended = 0;
        for child in self.children.values().filter(|c| c.runs.session == id) {
            if child.process.kill_tree().is_ok() && !child.has_ended {
                ended += 1;
            }
        }
        println!("session {id} of {} ended, and {ended} program(s) of it", user.name);
        Ok(())
    }

    /// Ends process `koid` for `who`, with every process it started (and
    /// those they started): its job, so that nothing it ran (a decoder, a
    /// program in a terminal) outlives it. An application may end its own
    /// account's applications and the processes they started; the system's
    /// processes (its services, and what they started: drivers, the driver
    /// VM) and other accounts' only the system services, an
    /// administrator's tools for managing the system ([`MANAGERS`]) and the
    /// programs the kernel command line asked for. No one ends init.
    fn end(&self, who: &ClientIdentity, koid: u64) -> Result<(), LaunchError> {
        if koid == self.koid {
            return Err(LaunchError::Denied);
        }
        let manages = who.service || who.requested || (who.app && who.admin && MANAGERS.contains(&who.name.as_str()));
        let processes = self.root.create(resource_kind::PROCESS, 0, 0).map_err(|_| LaunchError::Failed)?;
        let opened;
        let process = match self.children.get(&koid) {
            Some(child) => &child.process,
            None => {
                opened = runtime::object::process_open(&processes, koid).map_err(|_| LaunchError::NotFound)?;
                &opened
            }
        };
        if !manages {
            match self.application_of(&processes, koid) {
                Some(uid) if uid == who.uid => {}
                Some(_) => {
                    println!("{} may not end process {}, which is another account's", who.name, koid);
                    return Err(LaunchError::Denied);
                }
                None => {
                    println!("{} may not end process {}, which is the system's", who.name, koid);
                    return Err(LaunchError::Denied);
                }
            }
        }
        process.kill_tree().map_err(|_| LaunchError::Failed)
    }

    /// The account process `koid` runs as, if it is an application or
    /// descends from one: if the first of its ancestors (itself included)
    /// that init started was started as an application. One whose lineage
    /// is lost (what a system service that ended left running) counts as
    /// the system's (`None`).
    fn application_of(&self, processes: &Resource, mut koid: u64) -> Option<u32> {
        for _ in 0..MAX_ANCESTORS {
            if let Some(child) = self.children.get(&koid) {
                return (child.origin != Origin::Service).then_some(child.runs.user.uid);
            }
            if koid == 0 || koid == self.koid {
                return None;
            }
            koid = runtime::object::process_open(processes, koid).and_then(|p| p.info()).ok()?.parent_koid;
        }
        None
    }

    /// Whether the program `koid` may register one more service
    /// ([`connections::SERVICES`]).
    fn may_register(&self, koid: u64) -> bool {
        // The others are the system's, whose names are theirs.
        let of_programs = self.services.iter().filter(|(name, _)| !self.reserved.contains(*name));
        let (own, all) = of_programs.fold((0, 0), |(own, all), (_, s)| (own + usize::from(s.owner == koid), all + 1));
        connections::SERVICES.admit(own, all)
    }

    /// Forgets service `name` if the process that registered it is gone (its
    /// listener's other end closed): the name is free to register again, and
    /// connections to it wait for whoever does (a driver started again).
    fn forget_if_gone(&mut self, name: &str) {
        if self.services.get(name).is_some_and(|service| is_closed(&service.listener)) {
            println!("service '{}' is gone", name);
            self.services.remove(name);
        }
    }

    /// Connects `client` to the service `name`: its end of the connection,
    /// which waits until the service takes it. `Denied` if as many of
    /// `client`'s wait as may.
    fn connect(&mut self, name: &str, client: ClientIdentity) -> Result<Channel, RegistryError> {
        let (ours, theirs) = Channel::create().map_err(|_| RegistryError::Denied)?;
        if let Err((ours, client)) = self.waiting.add(name, ours, client) {
            // Those whose clients have gone wait no more.
            self.waiting.retain(|end| !is_closed(end));
            if let Err((_, client)) = self.waiting.add(name, ours, client) {
                println!("{} has too many connections waiting; refused one to '{}'", client.name, name);
                return Err(RegistryError::Denied);
            }
        }
        self.hand_over(name);
        Ok(theirs)
    }

    /// Hands the connections that wait for service `name` over to it, in
    /// the order they came, as many as its listener has room for. The rest
    /// wait on: until it has taken those, or for whoever registers next if
    /// it is gone.
    fn hand_over(&mut self, name: &str) {
        while self.waiting.has(name) {
            let Some(service) = self.services.get(name) else { return };
            match service.listener.wait(signals::WRITABLE | signals::PEER_CLOSED, 0) {
                Ok(s) if s & signals::PEER_CLOSED != 0 => return self.forget_if_gone(name),
                Ok(_) => {}
                Err(_) => return,
            }
            if let Some(connection) = self.waiting.next(name) {
                // One that cannot be sent closes, as its client sees.
                let _ = ipc::send_event(&service.listener, LISTENER_CONNECT, connection);
            }
        }
    }

    fn handle_registry(&mut self, key: u64, msg: runtime::Message) {
        struct Reg<'a> {
            init: &'a mut Init,
            key: u64,
        }
        impl registry::Server for Reg<'_> {
            fn connect(&mut self, name: String) -> Result<Channel, RegistryError> {
                let client = self.init.identity(self.key);
                // No service of this name is there, nor will be.
                if name.len() > connections::MAX_NAME && !self.init.services.contains_key(&name) {
                    return Err(RegistryError::NotFound);
                }
                if !self.init.reaches(self.key, &name) {
                    println!(
                        "{} (process {}), confined, may not reach the service '{}'",
                        client.name, client.koid, name
                    );
                    return Err(RegistryError::Denied);
                }
                if name == launcher::NAME {
                    return self.init.add_conn_for(&client, ConnKind::Launcher { who: client.clone() });
                }
                self.init.connect(&name, client)
            }

            fn register(&mut self, name: String, listener: Channel) -> Result<(), RegistryError> {
                if self.init.confinement(self.key).is_some() {
                    return Err(RegistryError::Denied);
                }
                self.init.forget_if_gone(&name);
                if self.init.services.contains_key(&name) || name == launcher::NAME || name == registry::NAME {
                    return Err(RegistryError::AlreadyRegistered);
                }
                // A system service may register any name, which then stays
                // the system's. Another program registers only names of its
                // own (`music`, `music/...`), so that it cannot stand in for
                // a service that has not registered yet.
                let client = self.init.identity(self.key);
                let own = |n: &str| {
                    !client.name.is_empty()
                        && n.strip_prefix(client.name.as_str())
                            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
                };
                if client.service {
                    self.init.reserved.insert(name.clone());
                } else if self.init.reserved.contains(&name) || !own(&name) || name.len() > connections::MAX_NAME {
                    println!("{} may not register the service name '{}'", client.name, name);
                    return Err(RegistryError::Denied);
                } else if !self.init.may_register(client.koid) {
                    println!("{} has registered too many services; refused '{}'", client.name, name);
                    return Err(RegistryError::Denied);
                }
                println!("service '{}' registered", name);
                self.init.next_key += 1;
                let service = Service { number: self.init.next_key, listener, owner: client.koid };
                self.init.services.insert(name.clone(), service);
                self.init.hand_over(&name);
                // What packages installed is read from the moment the file
                // system is there.
                if client.service && name == vfs::NAME {
                    self.init.read_installed_apps();
                }
                Ok(())
            }

            fn list(&mut self) -> Vec<String> {
                let names: Vec<String> = self.init.services.keys().cloned().collect();
                for name in &names {
                    self.init.forget_if_gone(name);
                }
                let names = self.init.services.keys().filter(|n| self.init.reaches(self.key, n));
                names.cloned().collect()
            }

            fn clone_registry(&mut self) -> Result<Channel, RegistryError> {
                // Whoever receives the copy speaks for the same process, and
                // reaches what this channel does.
                let client = self.init.identity(self.key);
                let confined = self.init.confinement(self.key).cloned();
                self.init.add_conn_for(&client, ConnKind::Registry { owner: client.koid, confined })
            }

            fn confine(&mut self, names: Vec<String>) -> Result<(), RegistryError> {
                // Each copy of the channel holds the names too.
                if names.len() > connections::MAX_CONFINED || names.iter().any(|n| n.len() > connections::MAX_NAME) {
                    return Err(RegistryError::Denied);
                }
                let narrowed: BTreeSet<String> = names.into_iter().filter(|n| self.init.reaches(self.key, n)).collect();
                match self.init.conns.get_mut(&self.key) {
                    Some(Conn { kind: ConnKind::Registry { confined, .. }, .. }) => {
                        *confined = Some(narrowed);
                        Ok(())
                    }
                    _ => Err(RegistryError::Denied),
                }
            }
        }
        let mut reg = Reg { init: self, key };
        let reply = registry::dispatch(&mut reg, msg);
        if let (Ok(reply), Some(conn)) = (reply, self.conns.get(&key)) {
            let _ = reply.send(&conn.channel);
        }
    }

    fn handle_launcher(&mut self, key: u64, msg: runtime::Message) {
        let Some(Conn { kind: ConnKind::Launcher { who }, .. }) = self.conns.get(&key) else { return };
        let who = who.clone();
        // Starting an application is answered apart: an installed
        // package's once its program is read.
        if ipc::Header::of_request(&msg.bytes)
            .is_ok_and(|h| matches!(h.ordinal, apps::LAUNCH_APP | apps::LAUNCH_HEADLESS))
        {
            return self.launch_app_call(key, &who, msg);
        }
        struct Launch<'a> {
            init: &'a mut Init,
            who: ClientIdentity,
        }
        impl launcher::Server for Launch<'_> {
            fn launch(&mut self, path: String, args: Vec<String>) -> Result<u64, LaunchError> {
                let name = path.rsplit('/').next().unwrap_or(&path).to_string();
                let runs = self.init.runs_for(&self.who)?;
                self.init.spawn(&name, &path, &args, Vec::new(), Origin::Launched, runs)
            }

            /// Not reached: `Init::launch_app_call` answers these.
            fn launch_app(&mut self, _id: String, _args: Vec<String>) -> Result<u64, LaunchError> {
                Err(LaunchError::Failed)
            }

            /// Not reached: `Init::launch_app_call` answers these too.
            fn launch_headless(
                &mut self,
                _id: String,
                _args: Vec<String>,
                _token: runtime::object::Event,
            ) -> Result<u64, LaunchError> {
                Err(LaunchError::Failed)
            }

            fn apps(&mut self) -> Vec<AppInfo> {
                self.init.apps.clone()
            }

            fn tasks(&mut self) -> Vec<TaskInfo> {
                let is_app = |p: &abi::ProcessInfo| {
                    let started = self.init.children.get(&p.koid);
                    let left = self.init.children.get(&p.parent_koid).filter(|parent| parent.has_ended);
                    started.or(left).is_some_and(|c| c.origin != Origin::Service)
                };
                processes()
                    .iter()
                    .filter(|p| p.state == abi::process_state::RUNNING)
                    .map(|p| TaskInfo {
                        koid: p.koid,
                        name: p.name().to_string(),
                        state: p.state,
                        threads: p.threads,
                        memory: p.memory_bytes,
                        cpu_ns: p.cpu_time_ns,
                        is_app: is_app(p),
                    })
                    .collect()
            }

            fn kill(&mut self, koid: u64) -> Result<(), LaunchError> {
                self.init.end(&self.who, koid)
            }

            /// For system services alone (the shell's power menu, the agent).
            fn power(&mut self, action: u32) -> Result<(), LaunchError> {
                if !self.who.service {
                    println!("{} may not shut down or restart the machine", self.who.name);
                    return Err(LaunchError::Denied);
                }
                println!("power action {} for {}", action, self.who.name);
                let res = self.init.root.create(resource_kind::POWER, 0, 0).map_err(|_| LaunchError::Denied)?;
                runtime::object::power(&res, action as usize).map_err(|_| LaunchError::Failed)
            }

            /// For system services (the shell tells the user of crashes) and
            /// the programs the kernel command line asked for (systest).
            fn watch(&mut self) -> Result<Channel, LaunchError> {
                const MAX_WATCHERS: usize = 16;
                if !self.who.service && !self.who.requested {
                    return Err(LaunchError::Denied);
                }
                // Watchers that went away make room.
                self.init.watchers.retain(|w| !is_closed(w));
                if self.init.watchers.len() >= MAX_WATCHERS {
                    return Err(LaunchError::Denied);
                }
                let (ours, theirs) = Channel::create().map_err(|_| LaunchError::NoMemory)?;
                self.init.watchers.push(ours);
                Ok(theirs)
            }

            /// For the package manager alone.
            fn refresh_apps(&mut self) -> Result<(), LaunchError> {
                self.init.refresh_apps(&self.who)
            }

            /// For the accounts service alone.
            fn begin_session(&mut self, user: SessionUser) -> Result<u64, LaunchError> {
                self.init.begin_session(&self.who, user)
            }

            /// For the accounts service alone.
            fn end_session(&mut self, id: u64) -> Result<(), LaunchError> {
                self.init.end_session(&self.who, id)
            }

            /// For system services.
            fn session(&mut self) -> Result<Option<(u64, SessionUser)>, LaunchError> {
                if !self.who.service {
                    return Err(LaunchError::Denied);
                }
                Ok(self.init.sessions.current().map(|(id, user)| (id, user.clone())))
            }
        }
        let reply = launcher::dispatch(&mut Launch { init: self, who }, msg);
        if let (Ok(reply), Some(conn)) = (reply, self.conns.get(&key)) {
            let _ = reply.send(&conn.channel);
        }
    }

    fn on_child_exit(&mut self, koid: u64) {
        let Some(child) = self.children.get_mut(&koid).filter(|c| !c.has_ended) else { return };
        child.has_ended = true;
        let (name, origin) = (child.name.clone(), child.origin);
        let code = child.process.info().map(|i| i.exit_code).unwrap_or(0);
        match code {
            abi::EXIT_CODE_CRASHED => println!("{} crashed", name),
            abi::EXIT_CODE_PANICKED => println!("{} panicked", name),
            abi::EXIT_CODE_OUT_OF_MEMORY => println!("{} was ended: memory ran out", name),
            // A POSIX program's fault: a program on the standard library
            // that panics aborts.
            c if abi::crashed(c) => println!("{} crashed (signal {})", name, abi::exit_signal(c).unwrap_or(0)),
            _ => println!("{} exited with code {}", name, code),
        }
        if origin != Origin::Service && abi::crashed(code) {
            // The shell shows a notification.
            self.tell(TaskEvent::Crashed { koid, name: name.clone() });
        }
        // The services it provided are gone, but for those that something it
        // left running has the listener of.
        let provided = self.services.iter().filter(|(_, service)| service.owner == koid);
        for service in provided.map(|(name, _)| name.clone()).collect::<Vec<_>>() {
            self.forget_if_gone(&service);
        }
        self.forget_ended();
        if origin == Origin::Service {
            self.supervise(&name);
        }
    }

    /// Forgets the processes that have ended, but for the applications that
    /// left something running: its parent, for the kernel, is the process
    /// init started, whoever between them has ended too. The services of
    /// those forgotten go with them, their listeners' other ends closed or
    /// not: init may have one itself, of a connection of the program's own.
    fn forget_ended(&mut self) {
        let running = processes().into_iter().filter(|p| p.state == abi::process_state::RUNNING);
        let parents: BTreeSet<u64> = running.map(|p| p.parent_koid).collect();
        let runs = |koid: &u64, c: &Child| !c.has_ended || (c.origin != Origin::Service && parents.contains(koid));
        for (koid, _) in self.children.extract_if(.., |koid, child| !runs(koid, child)) {
            for (name, _) in self.services.extract_if(.., |_, service| service.owner == koid) {
                println!("service '{name}' is gone");
            }
        }
    }

    /// Tells the watchers `event`. Watchers that went away are dropped; a
    /// full channel just misses it.
    fn tell(&mut self, event: TaskEvent) {
        self.watchers
            .retain(|w| !matches!(ipc::send_event(w, TASK_EVENT, event.clone()), Err(ipc::IpcError::PeerClosed)));
    }

    /// Restarts a system service that exited, unless it is not restartable
    /// or keeps failing.
    fn supervise(&mut self, name: &str) {
        const WINDOW_NS: u64 = 60_000_000_000;
        const MAX_RESTARTS: usize = 3;
        if !boot::RESTARTABLE.contains(&name) {
            println!("warning: system service {} is no longer running", name);
            return;
        }
        let now = runtime::time::now_ns();
        let history = self.restarts.entry(name.to_string()).or_default();
        history.retain(|&t| now - t < WINDOW_NS);
        if history.len() >= MAX_RESTARTS {
            println!("{} failed {} times within a minute; giving up on it", name, MAX_RESTARTS + 1);
            return;
        }
        history.push(now);
        println!("restarting {}", name);
        boot::start_service(self, name, false);
    }

    fn run(&mut self) -> ! {
        // Kept from one wait to the next: its handles (a registry channel
        // for every process) stay registered with the kernel.
        let mut ws = WaitSet::new();
        loop {
            ws.clear();
            for (&k, c) in &self.conns {
                ws.add(c.channel.raw(), signals::READABLE | signals::PEER_CLOSED, k);
            }
            for (&koid, c) in self.children.iter().filter(|(_, c)| !c.has_ended) {
                ws.add(c.process.raw(), signals::TERMINATED, CHILD_KEY | koid);
            }
            for service in self.waiting.services().filter_map(|name| self.services.get(name)) {
                let room = signals::WRITABLE | signals::PEER_CLOSED;
                ws.add(service.listener.raw(), room, SERVICE_KEY | service.number);
            }
            if let Some(vfs) = &self.installed.vfs {
                ws.add(vfs.raw(), signals::READABLE | signals::PEER_CLOSED, VFS_KEY);
            }
            let ready = match ws.wait(abi::DEADLINE_INFINITE) {
                Ok(r) => r,
                Err(e) => {
                    println!("wait failed: {}", e);
                    runtime::time::sleep(runtime::time::Duration::from_millis(10));
                    continue;
                }
            };
            for (key, observed) in ready {
                if key & CHILD_KEY != 0 {
                    self.on_child_exit(key & !CHILD_KEY);
                    continue;
                }
                if key == VFS_KEY {
                    self.take_vfs_answers(observed);
                    continue;
                }
                if key & SERVICE_KEY != 0 {
                    let number = key & !SERVICE_KEY;
                    let name = self.services.iter().find(|(_, s)| s.number == number).map(|(name, _)| name.clone());
                    if let Some(name) = name {
                        self.hand_over(&name);
                    }
                    continue;
                }
                let is_open = ipc::turn(|| {
                    let conn = self.conns.get(&key).ok_or(abi::Error::PeerClosed)?;
                    let msg = conn.channel.read()?;
                    match conn.kind {
                        ConnKind::Registry { .. } => self.handle_registry(key, msg),
                        ConnKind::Launcher { .. } => self.handle_launcher(key, msg),
                    }
                    Ok(())
                });
                if !is_open {
                    self.conns.remove(&key);
                }
            }
        }
    }
}

fn main() -> i32 {
    println!("starting Veda {}", env!("CARGO_PKG_VERSION"));
    let root = Resource::from_handle(runtime::env::take_handle(role::ROOT_RESOURCE).expect("init: no root resource"));
    let initrd_vmo = Vmo::from_handle(runtime::env::take_handle(role::INITRD).expect("init: no initrd"));
    let size = initrd_vmo.size().expect("init: initrd size");
    let addr = initrd_vmo.map(0, size, abi::map_flags::READ).expect("init: cannot map the initrd");
    // SAFETY: the read-only mapping lives for the rest of init's life.
    let bytes: &'static [u8] = unsafe { core::slice::from_raw_parts(addr as *const u8, size) };
    let archive = initrd::Archive::open(bytes).expect("init: the initrd is corrupt");

    let mut init = Init {
        koid: runtime::object::process_self_info().map_or(0, |i| i.koid),
        root,
        initrd: archive,
        initrd_vmo,
        framebuffer: runtime::env::take_handle(role::FRAMEBUFFER).map(Vmo::from_handle),
        boot_info: runtime::env::take_handle(role::BOOT_INFO).map(Vmo::from_handle),
        firmware_variables: runtime::env::take_handle(role::FIRMWARE_VARIABLES).map(Vmo::from_handle),
        home_key: runtime::env::take_handle(role::HOME_KEY),
        services: BTreeMap::new(),
        reserved: BTreeSet::new(),
        waiting: Waiting::new(),
        conns: BTreeMap::new(),
        children: BTreeMap::new(),
        system_apps: Vec::new(),
        apps: Vec::new(),
        installed: apps::Installed::default(),
        next_key: 0,
        restarts: BTreeMap::new(),
        watchers: Vec::new(),
        sessions: Sessions::new(),
        requested_waiting: false,
    };
    init.system_apps = apps::load(&init.initrd);
    let lists_install = boot::lists_install(&init);
    init.system_apps.retain(|app| app.id != boot::INSTALL || lists_install);
    init.apps = init.system_apps.clone();
    println!("{} application(s) installed", init.apps.len());
    boot::start_system(&mut init);
    // The programs the kernel command line asks for start in the first
    // session: the accounts service begins it as someone signs in, or
    // without one, init itself, as the account Veda had before it had
    // accounts.
    if init.initrd.find(&alloc::format!("bin/{}", sessions::ACCOUNTS)).is_some() {
        init.requested_waiting = true;
    } else {
        let _ = init.sessions.begin(sessions::legacy());
        boot::start_requested(&mut init);
    }
    init.run()
}
