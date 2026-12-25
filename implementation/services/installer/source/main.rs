// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! `installer` — the installer: puts the Veda that is running on a disk
//! of the computer, beside the systems already there or in their place
//! ([Installing](../../../../documentation/INSTALLING.md)). `init` starts
//! it only where the person chose to install, in the loader's menu; the
//! `installer` library (`lib.rs`) holds what it decides and writes, tested
//! on the host against disks in memory.
//!
//! * **What it installs** is the system it runs from: the kernel and the
//!   loader, which the system image carries (`/system/installer`), and the
//!   system image itself, which the kernel hands on as it was loaded.
//! * **Who may ask.** The application `install` alone, in an
//!   administrator's session, and the programs the kernel command line
//!   asks for (the tests): no other program reads what the disks hold, or
//!   has anything written to them.
//! * **Answering in time.** An installation takes minutes, so it runs on a
//!   thread of its own ([`work`]), one at a time; the service answers
//!   meanwhile how far it is (`progress`), and takes the word to stop.
//!   While one runs, the disks are not read for another.
//! * **A home that is encrypted**, if the person chose it, the installation
//!   makes with the password they typed. That and the key are wiped as soon
//!   as they are used, and in no log.
//! * **Nothing of the firmware's.** Veda runs no firmware code once it
//!   has started: that the computer starts Veda is the loader's to tell
//!   it, the next time it runs (`implementation/bootloader`), from what
//!   the installation leaves on the EFI system partition.

mod disk;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use abi::signals;
use encryption::password;
use installer::boot::{Carried, Names};
use installer::home::Encrypted;
use installer::install::{self, Order, Payload, Watch};
use installer::survey::{self, Needs, Survey};
use ipc::WaitSet;
use proto::init::{ClientIdentity, launcher, power};
use proto::installer::{Disk, Failure, InstallError, Outcome, Part, Progress, Request, Stage, installer as api};
use proto::password::Password;
use runtime::object::{Channel, Message, Vmo};
use runtime::println;
use runtime::sync::Mutex;
use zeroize::Zeroizing;

use crate::disk::BlockDisk;

/// Connections served at once.
const MAX_CLIENTS: usize = 8;

/// The application that installs.
const APPLICATION: &str = "install";

/// Where the system image carries the loader and the kernel it was
/// started by.
const LOADER: &str = "/system/installer/loader.efi";
const KERNEL: &str = "/system/installer/kernel.elf";

/// How long the launcher may take to answer.
const LAUNCHER_TIMEOUT_NS: u64 = 5_000_000_000;

const LISTENER_KEY: u64 = u64::MAX;

/// Whether `who` may install: the application for it in an
/// administrator's session, as the computer's disks are every account's,
/// and the programs the kernel command line asks for.
fn installs(who: &ClientIdentity) -> bool {
    who.requested || (who.app && !who.service && who.admin && who.name == APPLICATION)
}

fn failure(error: InstallError, detail: impl Into<String>) -> Failure {
    Failure::new(error, detail)
}

/// The system that installs: what it writes to a disk.
struct System {
    loader: Vec<u8>,
    kernel: Vec<u8>,
    image: &'static [u8],
}

impl System {
    /// Takes the system image the service was started with, and reads the
    /// loader and the kernel from it.
    fn load() -> Result<System, String> {
        let vmo = runtime::env::take_handle(proto::installer::IMAGE_ROLE).map(Vmo::from_handle);
        let vmo = vmo.ok_or("the installer was not given the system image")?;
        let size = vmo.size().map_err(|e| format!("the system image has no size: {e}"))?;
        let address =
            vmo.map(0, size, abi::map_flags::READ).map_err(|e| format!("cannot map the system image: {e}"))?;
        // SAFETY: a read-only mapping that lives as long as the process.
        let mapped: &'static [u8] = unsafe { core::slice::from_raw_parts(address as *const u8, size) };
        // The archive without what rounds it up to whole pages.
        let image = initrd::Archive::open(mapped).map_err(|_| "the system image is damaged")?.bytes();
        let read = |path: &str| std::fs::read(path).map_err(|e| format!("cannot read {path}: {e}"));
        let system = System { loader: read(LOADER)?, kernel: read(KERNEL)?, image };
        system.payload().check().map_err(|e| e.detail)?;
        Ok(system)
    }

    fn payload(&self) -> Payload<'_> {
        Payload { loader: &self.loader, kernel: &self.kernel, image: self.image }
    }
}

/// What the service and an installation under way both hold.
struct Shared {
    progress: Mutex<Progress>,
    /// The person asked to stop.
    stop: AtomicBool,
}

/// Tells the service how far an installation is.
struct Told<'a>(&'a Shared);

impl Watch for Told<'_> {
    fn stage(&mut self, stage: Stage, stoppable: bool) {
        let mut progress = self.0.progress.lock();
        progress.stage = stage;
        progress.stoppable = stoppable;
    }

    fn copied(&mut self, done: u64, total: u64) {
        let mut progress = self.0.progress.lock();
        progress.done = done;
        progress.total = total;
    }

    fn stop(&self) -> bool {
        self.0.stop.load(Ordering::Relaxed)
    }
}

/// An installation: on the disk served as `service`, as `order` says, with
/// a home encrypted with `password`, if there is one.
struct Job {
    id: String,
    service: String,
    order: Order,
    password: Option<Zeroizing<String>>,
    carried: Carried,
    system: Arc<System>,
    shared: Arc<Shared>,
}

/// Carries `job` out.
fn install(job: &mut Job) -> Result<Outcome, Failure> {
    let gone = || failure(InstallError::NotFound, "The disk is no longer there. Nothing on it was changed.");
    let mut disk = BlockDisk::connect(&job.service).ok_or_else(gone)?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    installer::fat::set_time(now.as_secs());
    let mut random = |bytes: &mut [u8]| runtime::object::random_bytes(bytes);
    let encrypted = job.password.take().map(|password| Encrypted::new(&password, now.as_nanos() as i64, &mut random));
    let encrypted = encrypted.transpose().map_err(|_| {
        let why = "There is too little memory to encrypt your files. Nothing on the disk was changed.";
        failure(InstallError::Unavailable, why)
    })?;
    install::install(
        &mut disk,
        &job.order,
        &job.system.payload(),
        &job.carried,
        &Names::here(),
        encrypted.as_ref(),
        &mut random,
        &mut Told(&job.shared),
    )
}

/// Carries `job` out, and leaves how it ended for the service to tell.
fn work(mut job: Job) {
    let result = install(&mut job);
    let mut progress = job.shared.progress.lock();
    progress.stoppable = false;
    match result {
        Ok(outcome) => {
            println!("Veda is installed on {}", job.id);
            *progress = Progress { stage: Stage::Done, outcome: Some(outcome), ..progress.clone() };
        }
        Err(failed) => {
            println!("the installation on {} did not finish: {failed}", job.id);
            *progress = Progress { stage: Stage::Failed, failure: Some(failed), ..progress.clone() };
        }
    }
}

struct Client {
    id: u64,
    channel: Channel,
    who: ClientIdentity,
}

struct Service {
    /// The system that installs, or why there is none to install.
    system: Result<Arc<System>, String>,
    needs: Needs,
    carried: Carried,
    shared: Arc<Shared>,
    listener: Option<Channel>,
    clients: Vec<Client>,
    next_client: u64,
}

impl Service {
    /// Whether an installation is under way.
    fn busy(&self) -> bool {
        !matches!(self.shared.progress.lock().stage, Stage::Idle | Stage::Done | Stage::Failed)
    }

    /// The system to install, if nothing stands in the way of reading the
    /// disks for it.
    fn ready(&self) -> Result<&Arc<System>, Failure> {
        let system = self.system.as_ref().map_err(|why| failure(InstallError::Unavailable, why.as_str()))?;
        if self.busy() {
            return Err(failure(InstallError::Busy, ""));
        }
        Ok(system)
    }

    /// The disk a request names, as it is now: its service, the disk, and
    /// what was read of it.
    fn read(&self, id: &str) -> Result<(String, BlockDisk, Survey), Failure> {
        let gone = || failure(InstallError::NotFound, "The disk is no longer there.");
        let (_, service) = disk::names().into_iter().find(|(known, _)| known == id).ok_or_else(gone)?;
        let mut disk = BlockDisk::connect(&service).ok_or_else(gone)?;
        let mut read = survey::survey(&mut disk, &self.needs);
        name(&mut read.disk, id, &disk);
        Ok((service, disk, read))
    }

    fn disks(&self) -> Result<Vec<Disk>, Failure> {
        self.ready()?;
        let mut disks = Vec::new();
        for (id, service) in disk::names() {
            let Some(mut disk) = BlockDisk::connect(&service) else { continue };
            let mut read = survey::survey(&mut disk, &self.needs).disk;
            name(&mut read, &id, &disk);
            disks.push(read);
        }
        Ok(disks)
    }

    fn preview(&self, request: &Request) -> Result<Vec<Part>, Failure> {
        self.ready()?;
        let (_, mut disk, read) = self.read(&request.disk)?;
        if read.disk.token != request.token {
            return Err(failure(InstallError::Changed, ""));
        }
        survey::preview(&mut disk, &read, request.mode, request.space, &self.needs)
    }

    fn start(&mut self, request: Request, password: Option<Zeroizing<String>>) -> Result<(), Failure> {
        let system = self.ready()?.clone();
        if self.shared.progress.lock().stage == Stage::Done {
            return Err(failure(InstallError::Busy, "Veda is installed: start the computer again."));
        }
        let (service, _, read) = self.read(&request.disk)?;
        if read.disk.token != request.token {
            return Err(failure(InstallError::Changed, ""));
        }
        let order = Order { mode: request.mode, space: request.space, first: request.first, token: request.token };
        self.shared.stop.store(false, Ordering::Relaxed);
        *self.shared.progress.lock() = Progress { stage: Stage::Preparing, stoppable: true, ..Progress::idle() };
        let home = if password.is_some() { ", its home encrypted" } else { "" };
        println!("installing on {} ({:?}{home})", request.disk, request.mode);
        let job = Job {
            id: request.disk,
            service,
            order,
            password,
            carried: self.carried.clone(),
            system,
            shared: self.shared.clone(),
        };
        let started =
            runtime::thread::Builder::new().name("installer-worker").stack_size(1 << 20).spawn(move || work(job));
        if started.is_err() {
            *self.shared.progress.lock() = Progress::idle();
            return Err(failure(InstallError::Unavailable, "The installer could not begin. Nothing was changed."));
        }
        Ok(())
    }

    fn restart(&mut self) -> Result<(), Failure> {
        if self.shared.progress.lock().stage != Stage::Done {
            return Err(failure(InstallError::Busy, "Veda is not installed yet."));
        }
        let unanswered = || failure(InstallError::Unavailable, "The computer could not be started again from here.");
        let launcher = launcher::Client::new(proto::connect(launcher::NAME).map_err(|_| unanswered())?);
        launcher.set_timeout(LAUNCHER_TIMEOUT_NS);
        println!("starting the computer again");
        launcher.power(power::REBOOT).map_err(|_| unanswered())?.map_err(|_| unanswered())
    }

    /// Accepts connections, as many as allowed.
    fn accept(&mut self) {
        let Some(listener) = &self.listener else { return };
        while let Some((channel, who)) = proto::accept_with_identity(listener) {
            if self.clients.len() >= MAX_CLIENTS {
                println!("too many connections; one of {} refused", who.name);
                continue;
            }
            self.next_client += 1;
            self.clients.push(Client { id: self.next_client, channel, who });
        }
    }

    /// Answers the requests waiting on connection `id`, and forgets it if
    /// it closed.
    fn serve(&mut self, id: u64) {
        let Some(i) = self.clients.iter().position(|c| c.id == id) else { return };
        let client = self.clients.swap_remove(i);
        let alive = loop {
            match client.channel.read() {
                Ok(message) => self.request(&client, message),
                Err(abi::Error::ShouldWait) => break true,
                Err(_) => break false,
            }
        };
        if alive {
            self.clients.push(client);
        }
    }

    fn request(&mut self, client: &Client, message: Message) {
        let allowed = installs(&client.who);
        if !allowed {
            println!("{} may not install Veda", client.who.name);
        }
        match api::dispatch(&mut Call { service: self, allowed }, message) {
            Ok(reply) => {
                let _ = reply.send(&client.channel);
            }
            Err(e) => println!("bad request: {e}"),
        }
    }

    fn run(&mut self) -> ! {
        let mut waits = WaitSet::new();
        loop {
            waits.clear();
            if let Some(listener) = &self.listener {
                waits.add(listener.raw(), signals::READABLE | signals::PEER_CLOSED, LISTENER_KEY);
            }
            for client in &self.clients {
                waits.add(client.channel.raw(), signals::READABLE | signals::PEER_CLOSED, client.id);
            }
            let ready = match waits.wait(abi::DEADLINE_INFINITE) {
                Ok(ready) => ready,
                Err(e) => {
                    println!("wait failed: {e}");
                    continue;
                }
            };
            for (key, _) in ready {
                match key {
                    LISTENER_KEY => self.accept(),
                    id => self.serve(id),
                }
            }
        }
    }
}

/// Names `read` for the people shown it: by the id a request carries
/// back, and by what the disk says it is.
fn name(read: &mut Disk, id: &str, disk: &BlockDisk) {
    read.id = id.to_string();
    read.model = if disk.info.model.is_empty() { disk.info.serial.clone() } else { disk.info.model.clone() };
}

/// The password that `sent` holds, if it may lock a home.
fn received(sent: Password) -> Result<Zeroizing<String>, Failure> {
    let refused = |why: &str| failure(InstallError::Password, why);
    let text = sent.take().ok_or_else(|| refused("It cannot be read."))?;
    password::check(&text).map_err(|why| refused(&why.to_string()))?;
    Ok(text)
}

/// A request, from a caller who may install or may not.
struct Call<'a> {
    service: &'a mut Service,
    allowed: bool,
}

impl Call<'_> {
    fn allowed(&self) -> Result<(), Failure> {
        if self.allowed { Ok(()) } else { Err(failure(InstallError::Denied, "")) }
    }
}

impl api::Server for Call<'_> {
    fn disks(&mut self) -> Result<Vec<Disk>, Failure> {
        self.allowed()?;
        self.service.disks()
    }

    fn preview(&mut self, request: Request) -> Result<Vec<Part>, Failure> {
        self.allowed()?;
        self.service.preview(&request)
    }

    fn start(&mut self, request: Request, password: Option<Password>) -> Result<(), Failure> {
        self.allowed()?;
        self.service.start(request, password.map(received).transpose()?)
    }

    fn progress(&mut self) -> Progress {
        if !self.allowed {
            return Progress::idle();
        }
        self.service.shared.progress.lock().clone()
    }

    fn cancel(&mut self) {
        if self.allowed {
            self.service.shared.stop.store(true, Ordering::Relaxed);
        }
    }

    fn restart(&mut self) -> Result<(), Failure> {
        self.allowed()?;
        self.service.restart()
    }
}

fn main() {
    let args = runtime::env::args();
    let carried = Carried::parse(args.iter().map(String::as_str));
    let system = System::load().map(Arc::new);
    let needs = match &system {
        Ok(system) => system.payload().needs(&Names::here()),
        Err(why) => {
            println!("nothing can be installed: {why}");
            Needs { system: 0, esp: 0 }
        }
    };
    let listener = proto::register(api::NAME).ok();
    if listener.is_none() {
        println!("cannot register the installer");
    }
    if let Ok(system) = &system {
        println!("ready (a system of {} MiB to install)", (system.image.len() + system.kernel.len()) >> 20);
    }
    let shared = Arc::new(Shared { progress: Mutex::new(Progress::idle()), stop: AtomicBool::new(false) });
    let mut service = Service { system, needs, carried, shared, listener, clients: Vec::new(), next_client: 0 };
    service.run()
}
