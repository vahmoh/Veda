// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! `compute` — the compute service: NVIDIA's cards, NVIDIA's driver, and
//! the programs that compute on them ([NVIDIA](../../../../documentation/NVIDIA.md)
//! describes the design; `compute` the library, beside this file, holds
//! what the service decides, tested on the host).
//!
//! * **The cards** are the device manager's to give: it says which there
//!   are and what each says it is, and whether a GPU VM can run on this
//!   computer (`proto::compute::gpuvm`). The service says of each whether
//!   NVIDIA's driver drives it (`nvidia::chip`).
//! * **The driver** is in two parts of one release. The kernel modules are
//!   in Veda's image. The rest is NVIDIA's own and is fetched from NVIDIA,
//!   when a person who may change the system asks and agrees to NVIDIA's
//!   licence, verified against the size and SHA-256 NVIDIA publishes, and
//!   kept where this service alone writes ([`store`]).
//! * **Programs** run in the GPU VM, which the service has started when
//!   the first is asked for and stopped when none has run for a while,
//!   its memory being its own while it runs. A program runs as the
//!   account of whoever asked, with the files that caller handed over and
//!   no others, and talks to its caller directly: neither its files nor
//!   what it reads and writes pass through here. The cards are one
//!   account's at a time.
//! * **Who may do what.** Anyone may ask for the status; a signed-in
//!   account's programs may run programs; only the Terminal and Settings
//!   of an administrator, and what the kernel command line asks for, fetch
//!   and remove the driver ([`compute::policy`]).
//! * **Answering in time.** Fetching takes minutes and starting the GPU
//!   VM seconds: the worker ([`worker`]) does both on a thread of its own,
//!   and the service answers those calls once it is done, and every other
//!   call meanwhile.
//! * **Bounds.** At most [`MAX_CLIENTS`] connections, [`MAX_CLIENTS_EACH`]
//!   of one process, and [`MAX_PROGRAMS`] programs at once.

mod store;
mod vm;
mod worker;

use std::collections::BTreeMap;

use abi::signals;
use compute::options::Options;
use compute::record::Record;
use compute::sizing::{Room, Short};
use compute::{policy, sizing};
use ipc::{Decode, Encode, WaitSet};
use nvidia::chip::{Chip, Firmware, Support as Drives};
use nvidia::release::RELEASE;
use proto::compute::compute as protocol;
use proto::compute::{
    Card, CardStatus, ComputeError, Device, Driver, Failure, PROGRAM_ENDED, Program, Status, Support, VmState,
};
use proto::fs::vfs;
use proto::init::ClientIdentity;
use runtime::object::{Channel, Message};
use runtime::println;
use runtime::time::Duration;

use crate::worker::{Done, Job, Worker};

/// Why nothing runs where the only cards the driver drives are ones the
/// GPU VM does not get.
const ON_THE_SCREEN: &str =
    "the screen is on the card, and Veda does not compute yet on the card that shows its picture";

/// Connections served at once, and of one process.
const MAX_CLIENTS: usize = 32;
const MAX_CLIENTS_EACH: usize = 8;
/// Programs on the cards at once.
const MAX_PROGRAMS: usize = 64;
/// How long what the GPU VM said of its cards' memory is good for
/// (nanoseconds): programs take and give memory as they go, and asking
/// runs a program of NVIDIA's there each time. It is asked at once when a
/// program on the cards has ended.
const MEASURE_AGE: u64 = 5_000_000_000;
/// How long the file system has to say how full `/home` is (nanoseconds).
const SPACE_TIME_NS: u64 = 10_000_000_000;

/// The methods answered once the worker is done.
const INSTALL: u32 = 3;
const REMOVE: u32 = 4;
const RUN: u32 = 5;
const STOP: u32 = 6;

const LISTENER_KEY: u64 = u64::MAX;
const WORKER_KEY: u64 = u64::MAX - 1;
const EVENTS_KEY: u64 = u64::MAX - 2;

struct Client {
    id: u64,
    channel: Channel,
    who: ClientIdentity,
}

/// The call a job of the worker's answers: whose, its transaction and
/// method.
struct Waiting {
    client: u64,
    txid: u32,
    ordinal: u32,
}

/// A program on the cards: whose, and whether the GPU VM has started it
/// (or is still to).
struct Running {
    uid: u32,
    started: bool,
}

/// What becomes of a call the worker answers.
enum Admitted {
    /// It is answered now.
    Now(Result<(), Failure>),
    /// The worker was given it.
    Later,
}

struct Service {
    options: Options,
    worker: Option<Worker>,
    listener: Option<Channel>,
    clients: Vec<Client>,
    next_client: u64,
    waiting: BTreeMap<u64, Waiting>,
    next_ticket: u64,
    /// The cards, once the device manager said; and whether it is being
    /// asked.
    cards: Option<Vec<Card>>,
    looking: bool,
    /// Why no GPU VM can run on this computer, if none can.
    cannot: Option<String>,
    /// What the store holds, if it is whole.
    record: Option<Record>,
    fetching: bool,
    /// The GPU VM, as far as the service knows: the cards as the driver
    /// names them, where its program says a program ended, and what it
    /// was given (MiB, processors).
    vm: VmState,
    devices: Vec<Device>,
    /// When the GPU VM last said its cards' memory, and whether it is
    /// being asked.
    measured: u64,
    measuring: bool,
    events: Option<Channel>,
    sized: Option<(u64, u32)>,
    programs: BTreeMap<u64, Running>,
    next_job: u64,
    /// When the GPU VM is stopped, nothing having run on it since.
    idle_at: Option<u64>,
    /// The last failure, in words, until something succeeds.
    problem: String,
}

/// Sends the answer to the call `txid` of method `ordinal`.
fn answer<T: Encode>(channel: &Channel, ordinal: u32, txid: u32, result: T) {
    let mut e = ipc::Encoder::with_header(ordinal, txid, ipc::FLAG_RESPONSE);
    result.encode(&mut e);
    let _ = e.send(channel);
}

fn failure(error: ComputeError, detail: impl Into<String>) -> Failure {
    Failure::new(error, detail)
}

impl Service {
    /// The families of the cards NVIDIA's driver drives; one, on a
    /// computer without any that a test has the service treat as if it
    /// had (`compute.without-card`).
    fn families(&self) -> Vec<Firmware> {
        let mut families = Vec::new();
        for card in self.cards.iter().flatten() {
            if let Some(Drives::Driven(family)) = Chip::new(card.chip).map(Chip::support)
                && !families.contains(&family)
            {
                families.push(family);
            }
        }
        if families.is_empty() && self.options.without_card && self.cards.is_some() {
            families.push(Firmware::Ga10x);
        }
        families
    }

    /// Whether the GPU VM starts the driver: not for a test without a
    /// card.
    fn drives(&self) -> bool {
        self.cards
            .iter()
            .flatten()
            .any(|card| card.given && matches!(Chip::new(card.chip).map(Chip::support), Some(Drives::Driven(_))))
    }

    /// Whether the driver is here for the cards this computer has.
    fn installed(&self) -> bool {
        let families = self.families();
        !families.is_empty() && self.record.as_ref().is_some_and(|r| r.missing(&families).is_none())
    }

    /// Has the worker ask the device manager for the cards, if it has not
    /// said yet.
    fn look(&mut self) {
        if self.cards.is_none()
            && !self.looking
            && let Some(worker) = &self.worker
        {
            self.looking = true;
            worker.give(Job::Look);
        }
    }

    /// Has the GPU VM asked anew for its cards' memory, where what it
    /// said is old, or `now` says that it has changed (a program on the
    /// cards has ended): whoever asks next is told.
    fn measure(&mut self, now: bool) {
        let old = now || runtime::time::now_ns().saturating_sub(self.measured) > MEASURE_AGE;
        if self.vm == VmState::Running
            && !self.devices.is_empty()
            && !self.measuring
            && old
            && let Some(worker) = &self.worker
        {
            self.measuring = true;
            worker.give(Job::Measure);
        }
    }

    fn status(&mut self) -> Status {
        self.look();
        self.measure(false);
        let cards = self
            .cards
            .iter()
            .flatten()
            .map(|card| {
                let chip = Chip::new(card.chip);
                let support = match chip.map(Chip::support) {
                    Some(Drives::Driven(_)) => Support::Driven,
                    Some(Drives::TooOld) => Support::TooOld,
                    Some(Drives::TooNew) => Support::TooNew,
                    None => Support::Unknown,
                };
                let device = self.devices.iter().find(|d| d.address == card.address);
                let name = match (device, chip) {
                    (Some(device), _) => device.name.clone(),
                    (None, Some(chip)) => chip.to_string(),
                    (None, None) => String::from("a card that does not say what it is"),
                };
                CardStatus {
                    card: card.clone(),
                    support,
                    name,
                    memory: device.map_or(0, |d| d.memory),
                    used: device.map_or(0, |d| d.used),
                }
            })
            .collect();
        let families = self.families();
        let lacks = self.record.as_ref().filter(|_| !families.is_empty()).and_then(|r| r.missing(&families));
        let driver = match (self.fetching, self.installed()) {
            (true, _) => Driver::Fetching,
            (false, true) => Driver::Installed,
            (false, false) => Driver::Absent,
        };
        let problem = match (&self.cannot, lacks) {
            (Some(why), _) => why.clone(),
            (None, Some(what)) if !self.fetching && self.problem.is_empty() => {
                format!("the driver that was fetched lacks {what}, which a card here needs: fetch it again")
            }
            _ => self.problem.clone(),
        };
        Status {
            cards,
            release: RELEASE.version.into(),
            driver,
            size: self.options.source.size,
            done: self.worker.as_ref().filter(|_| self.fetching).map_or(0, Worker::fetched),
            vm: if self.cannot.is_some() { VmState::Unavailable } else { self.vm },
            programs: self.programs.len() as u32,
            problem,
            usable: self.usable().is_ok(),
        }
    }

    /// What every call that needs the cards and a GPU VM is refused with
    /// where there are none.
    fn usable(&self) -> Result<(), Failure> {
        if self.cards.is_none() {
            return Err(failure(ComputeError::Unavailable, "the device manager has not said what cards there are"));
        }
        if self.families().is_empty() {
            return Err(failure(ComputeError::NoCard, ""));
        }
        // A card the driver drives, none of which the GPU VM gets: the
        // device manager keeps the card the screen is on.
        let kept = !self.drives()
            && self
                .cards
                .iter()
                .flatten()
                .any(|c| matches!(Chip::new(c.chip).map(Chip::support), Some(Drives::Driven(_))));
        match &self.cannot {
            Some(why) => Err(failure(ComputeError::Unavailable, why.clone())),
            None if kept => Err(failure(ComputeError::Unavailable, ON_THE_SCREEN)),
            None => Ok(()),
        }
    }

    /// Gives the worker `job` for the call of `ticket`.
    fn give(&mut self, job: Job) -> Admitted {
        match &self.worker {
            Some(worker) => {
                worker.give(job);
                Admitted::Later
            }
            None => Admitted::Now(Err(failure(ComputeError::Unavailable, "the service's worker did not start"))),
        }
    }

    fn install(&mut self, who: &ClientIdentity, agreed: bool, progress: Option<Channel>, ticket: u64) -> Admitted {
        let refused = |e| Admitted::Now(Err(e));
        if !policy::manages(who) {
            println!("{} may not fetch the driver", who.name);
            let why = if who.admin { "" } else { "Only an administrator fetches the driver." };
            return refused(failure(ComputeError::Denied, why));
        }
        if !agreed {
            return refused(failure(ComputeError::Licence, ""));
        }
        if self.fetching {
            return refused(failure(ComputeError::Busy, "the driver is being fetched"));
        }
        if !self.programs.is_empty() {
            return refused(failure(ComputeError::Busy, "programs are running on the card"));
        }
        if let Err(e) = self.usable() {
            return refused(e);
        }
        if self.installed() {
            return Admitted::Now(Ok(()));
        }
        // The files are kept in `/home`: a computer without the room for
        // them there, or without the memory to unpack them or for a GPU VM
        // to use them in, is told before they are fetched.
        if let Ok(info) = runtime::object::system_info()
            && let Err(short) =
                sizing::fetch(self.options.source.size, home_room(), info.total_memory, info.free_memory)
        {
            let why = match short {
                Short::Ever(needed) => format!(
                    "this computer has too little memory to compute on a card: {:.1} GiB, where it takes {} GiB",
                    info.total_memory as f64 / (1u64 << 30) as f64,
                    needed >> 30
                ),
                Short::Now(needed) => format!(
                    "too little memory is free to fetch NVIDIA's driver: {} MiB are free, and it takes {} MiB",
                    info.free_memory >> 20,
                    needed >> 20
                ),
                Short::Disk(needed) => format!(
                    "too little room is free on the home disk for NVIDIA's driver, which takes {} MiB there",
                    needed >> 20
                ),
            };
            println!("the driver is not fetched: {why}");
            return refused(failure(ComputeError::Storage, why));
        }
        let admitted = self.give(Job::Install {
            ticket,
            source: self.options.source.clone(),
            families: self.families(),
            who: format!("the account {} ({})", who.uid, who.home),
            progress,
        });
        if matches!(admitted, Admitted::Later) {
            println!("fetching NVIDIA's driver {} ({} MiB)", RELEASE.version, self.options.source.size >> 20);
            self.fetching = true;
            self.problem.clear();
            self.gone();
        }
        admitted
    }

    fn remove(&mut self, who: &ClientIdentity, ticket: u64) -> Admitted {
        if !policy::manages(who) {
            println!("{} may not remove the driver", who.name);
            let why = if who.admin { "" } else { "Only an administrator removes the driver." };
            return Admitted::Now(Err(failure(ComputeError::Denied, why)));
        }
        if self.fetching {
            return Admitted::Now(Err(failure(ComputeError::Busy, "the driver is being fetched")));
        }
        let admitted = self.give(Job::Remove { ticket });
        if matches!(admitted, Admitted::Later) {
            self.programs.clear();
            self.gone();
        }
        admitted
    }

    fn run(&mut self, who: &ClientIdentity, mut program: Program, ticket: u64) -> Admitted {
        let refused = |e| Admitted::Now(Err(e));
        // The models service's engine is no account's: it runs as a user
        // of its own, among the files that service shows it.
        let engine = policy::engine(who);
        if !engine && !policy::runs(who) {
            return refused(failure(ComputeError::Denied, "Programs run for an account that is signed in."));
        }
        let (uid, home) = match engine {
            true => (proto::compute::ENGINE_USER, proto::compute::ENGINE_HOME.to_string()),
            false => (who.uid, who.home.clone()),
        };
        if self.fetching {
            return refused(failure(ComputeError::Busy, "the driver is being fetched"));
        }
        if let Err(e) = self.usable() {
            return refused(e);
        }
        if !self.installed() {
            return refused(failure(ComputeError::NoDriver, ""));
        }
        // One account's programs at a time; the engine runs beside them.
        let other = |p: &Running| p.uid != uid && p.uid != proto::compute::ENGINE_USER;
        if !engine && self.programs.values().any(other) {
            return refused(failure(ComputeError::Busy, "another account's programs are running on the card"));
        }
        if self.programs.len() >= MAX_PROGRAMS {
            return refused(failure(ComputeError::Busy, "as many programs run on the card as may at once"));
        }
        if !policy::fits(&program.file, &program.arguments, &program.environment, &program.directory) {
            return refused(failure(ComputeError::Invalid, ""));
        }
        // What the GPU VM is given, if it has to be started: what it has
        // while it runs.
        let sized = self.sized.filter(|_| self.vm == VmState::Running).or_else(|| {
            let info = runtime::object::system_info().ok()?;
            Some((sizing::memory(info.total_memory, info.free_memory)?, sizing::processors(info.cpu_count)))
        });
        let Some((memory, processors)) = sized else {
            let need = sizing::LEAST >> 30;
            let why = format!("the computer has too little memory free for the GPU VM, which needs {need} GiB");
            return refused(failure(ComputeError::Unavailable, why));
        };
        // The program's home is its account's, whatever the caller says.
        program.home = home;
        let job = self.next_job;
        let driver = self.drives();
        let admitted = self.give(Job::Run { ticket, job, user: uid, program, memory, processors, driver });
        if matches!(admitted, Admitted::Later) {
            self.next_job += 1;
            self.sized = Some((memory, processors));
            self.programs.insert(job, Running { uid, started: false });
            self.idle_at = None;
        }
        admitted
    }

    fn stop(&mut self, who: &ClientIdentity, ticket: u64) -> Admitted {
        let others = self.programs.values().any(|p| p.uid != who.uid);
        if !policy::stops(who, others) {
            return Admitted::Now(Err(failure(ComputeError::Denied, "")));
        }
        let admitted = self.give(Job::Stop { ticket: Some(ticket) });
        if matches!(admitted, Admitted::Later) {
            self.programs.clear();
            self.gone();
        }
        admitted
    }

    /// The GPU VM is gone, or about to be: what was known of it is
    /// forgotten.
    fn gone(&mut self) {
        self.vm = VmState::Off;
        self.devices.clear();
        self.events = None;
        self.idle_at = None;
    }

    /// Sets the time the GPU VM is stopped at, if nothing runs on it.
    fn rest(&mut self) {
        if self.programs.is_empty() && self.vm == VmState::Running {
            self.idle_at = Some(runtime::time::deadline_after(Duration::from_secs(self.options.idle_seconds)));
        }
    }

    /// Stops the GPU VM if nothing has run on it for as long as it may
    /// stay.
    fn idle(&mut self) {
        let Some(at) = self.idle_at else { return };
        if runtime::time::now_ns() < at {
            return;
        }
        self.idle_at = None;
        if self.programs.is_empty()
            && self.vm == VmState::Running
            && let Some(worker) = &self.worker
        {
            println!("nothing has run on the GPU VM for {} s: it is stopped", self.options.idle_seconds);
            worker.give(Job::Stop { ticket: None });
            self.gone();
        }
    }

    /// Reads what the GPU VM's program says: the programs that ended. Its
    /// end of the channel closing is the GPU VM's end.
    fn events(&mut self, observed: u32) {
        let Some(events) = &self.events else { return };
        let mut ended = Vec::new();
        while let Ok(message) = events.read() {
            if let Ok((PROGRAM_ENDED, job)) = ipc::decode_event::<u64>(message) {
                ended.push(job);
            }
        }
        // What a program held of the cards' memory is free again.
        let any = !ended.is_empty();
        for job in ended {
            self.programs.remove(&job);
        }
        if any {
            self.measure(true);
        }
        if observed & signals::PEER_CLOSED != 0 {
            println!("the GPU VM ended, with {} programs on it", self.programs.values().filter(|p| p.started).count());
            self.problem = String::from("the GPU VM ended while programs ran on it");
            self.programs.retain(|_, p| !p.started);
            self.gone();
            // The device manager may start it again by itself: with
            // nothing to run, it is not to stay. A program waiting to be
            // started starts it anyway.
            if self.programs.is_empty()
                && let Some(worker) = &self.worker
            {
                worker.give(Job::Stop { ticket: None });
            }
        }
        self.rest();
    }

    /// Accepts connections, as many as allowed.
    fn accept(&mut self) {
        let Some(l) = &self.listener else { return };
        for (channel, who) in proto::accept_waiting(l) {
            let own = self.clients.iter().filter(|c| c.who.koid == who.koid).count();
            if self.clients.len() >= MAX_CLIENTS || own >= MAX_CLIENTS_EACH {
                println!("{} has too many connections; one refused", who.name);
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
        let alive = ipc::turn(|| client.channel.read().map(|msg| self.request(&client, msg)));
        if alive {
            self.clients.push(client);
        }
    }

    /// Answers one request.
    fn request(&mut self, client: &Client, mut msg: Message) {
        let Ok(header) = ipc::Header::of_request(&msg.bytes) else { return };
        if !matches!(header.ordinal, INSTALL | REMOVE | RUN | STOP) {
            match protocol::dispatch(&mut Call(self), msg) {
                Ok(reply) => {
                    let _ = reply.send(&client.channel);
                }
                Err(e) => println!("bad request: {e}"),
            }
            return;
        }
        let refused = || {
            let _ = ipc::refuse(&client.channel, header, ipc::Refusal::Malformed);
        };
        let Ok((_, mut d)) = ipc::open(&mut msg) else { return refused() };
        self.next_ticket += 1;
        let ticket = self.next_ticket;
        let admitted = match header.ordinal {
            INSTALL => (|| {
                let agreed = bool::decode(&mut d)?;
                let progress = Option::<Channel>::decode(&mut d)?;
                d.finish()?;
                Ok::<_, ipc::DecodeError>((agreed, progress))
            })()
            .map(|(agreed, progress)| self.install(&client.who, agreed, progress, ticket)),
            RUN => Program::decode(&mut d)
                .and_then(|program| d.finish().map(|()| program))
                .map(|program| self.run(&client.who, program, ticket)),
            REMOVE => d.finish().map(|()| self.remove(&client.who, ticket)),
            _ => d.finish().map(|()| self.stop(&client.who, ticket)),
        };
        match admitted {
            Err(_) => refused(),
            Ok(Admitted::Now(result)) => answer(&client.channel, header.ordinal, header.txid, result),
            Ok(Admitted::Later) => {
                self.waiting.insert(ticket, Waiting { client: client.id, txid: header.txid, ordinal: header.ordinal });
            }
        }
    }

    /// Answers the call of `ticket`, if its caller is still connected.
    fn answer(&mut self, ticket: u64, result: Result<(), Failure>) {
        let Some(waiting) = self.waiting.remove(&ticket) else { return };
        if let Some(client) = self.clients.iter().find(|c| c.id == waiting.client) {
            answer(&client.channel, waiting.ordinal, waiting.txid, result);
        }
    }

    /// Takes what the worker did, and answers the calls that asked for it.
    fn take_done(&mut self) {
        let Some(worker) = &self.worker else { return };
        for done in worker.take() {
            match done {
                Done::Looked(Ok((cards, state, why))) => {
                    self.looking = false;
                    for card in &cards {
                        let what = Chip::new(card.chip)
                            .map_or_else(|| String::from("it does not say what it is"), |c| c.to_string());
                        println!("a card of NVIDIA's at {}: {what}", card.address);
                    }
                    if cards.is_empty() {
                        println!("no card of NVIDIA's");
                    }
                    self.cannot = (state == VmState::Unavailable).then_some(why);
                    if let (Some(why), false) = (&self.cannot, cards.is_empty()) {
                        println!("no GPU VM runs on this computer: {why}");
                    }
                    self.cards = Some(cards);
                }
                Done::Looked(Err(e)) => {
                    self.looking = false;
                    println!("the cards are not known: {e}");
                }
                Done::Installed { ticket, result } => {
                    self.fetching = false;
                    match &result {
                        Ok(record) => {
                            self.record = Some(record.clone());
                            self.problem.clear();
                        }
                        Err(e) => self.problem = e.to_string(),
                    }
                    self.answer(ticket, result.map(|_| ()));
                }
                Done::Removed { ticket, result } => {
                    match &result {
                        Ok(()) => {
                            self.record = None;
                            self.problem.clear();
                        }
                        Err(e) => self.problem = e.to_string(),
                    }
                    self.answer(ticket, result);
                }
                Done::Ran { ticket, job, result, started } => {
                    if let Some(started) = started {
                        self.vm = VmState::Running;
                        self.devices = started.devices;
                        self.measured = runtime::time::now_ns();
                        self.events = Some(started.events);
                    }
                    match &result {
                        Ok(()) => {
                            if let Some(program) = self.programs.get_mut(&job) {
                                program.started = true;
                            }
                            self.problem.clear();
                        }
                        Err(e) => {
                            self.programs.remove(&job);
                            // A program that could not be started is its
                            // caller's matter; a GPU VM or a driver that
                            // did not start is everyone's.
                            if !matches!(e.error, ComputeError::Program | ComputeError::Invalid | ComputeError::Busy) {
                                self.problem = e.to_string();
                                if self.events.is_none() {
                                    self.vm = VmState::Failed;
                                }
                            }
                        }
                    }
                    self.rest();
                    self.answer(ticket, result);
                }
                Done::Measured(devices) => {
                    self.measuring = false;
                    self.measured = runtime::time::now_ns();
                    // A GPU VM that has gone since has no cards.
                    if let Some(devices) = devices
                        && self.vm == VmState::Running
                    {
                        self.devices = devices;
                    }
                }
                Done::Stopped { ticket } => {
                    // A program asked for since starts it again.
                    if self.programs.is_empty() {
                        self.gone();
                    }
                    if let Some(ticket) = ticket {
                        self.answer(ticket, Ok(()));
                    }
                }
            }
        }
    }

    fn serve_forever(&mut self) -> ! {
        let mut ws = WaitSet::new();
        loop {
            ws.clear();
            if let Some(l) = &self.listener {
                ws.add(l.raw(), signals::READABLE | signals::PEER_CLOSED, LISTENER_KEY);
            }
            if let Some(w) = &self.worker {
                ws.add(w.event_handle(), signals::SIGNALED, WORKER_KEY);
            }
            if let Some(e) = &self.events {
                ws.add(e.raw(), signals::READABLE | signals::PEER_CLOSED, EVENTS_KEY);
            }
            for c in &self.clients {
                ws.add(c.channel.raw(), signals::READABLE | signals::PEER_CLOSED, c.id);
            }
            let ready = match ws.wait(self.idle_at.unwrap_or(abi::DEADLINE_INFINITE)) {
                Ok(r) => r,
                Err(e) => {
                    println!("wait failed: {e}");
                    continue;
                }
            };
            for (key, observed) in ready {
                match key {
                    LISTENER_KEY => self.accept(),
                    WORKER_KEY => self.take_done(),
                    EVENTS_KEY => self.events(observed),
                    id => self.serve(id),
                }
            }
            self.idle();
        }
    }
}

/// Where the driver's files would be kept: on the home disk, with what it
/// has free, if that is where `/home` is; else in memory, as on a live
/// system. A file system that does not say is taken to keep them in memory,
/// which asks the most of the computer.
fn home_room() -> Room {
    let space = proto::connect(vfs::NAME).ok().and_then(|channel| {
        let files = vfs::Client::new(channel);
        files.set_timeout(SPACE_TIME_NS);
        files.space("/home".into()).ok()?.ok()
    });
    match space {
        Some(space) if space.persistent => Room::Disk(space.total.saturating_sub(space.used)),
        _ => Room::Memory,
    }
}

/// A request answered at once.
struct Call<'a>(&'a mut Service);

impl protocol::Server for Call<'_> {
    fn status(&mut self) -> Status {
        self.0.status()
    }

    fn licence(&mut self) -> String {
        RELEASE.licence.into()
    }

    /// Answered by the worker (`Service::install`), as are the three that
    /// follow.
    fn install(&mut self, _agreed: bool, _progress: Option<Channel>) -> Result<(), Failure> {
        Err(failure(ComputeError::Unavailable, ""))
    }

    fn remove(&mut self) -> Result<(), Failure> {
        Err(failure(ComputeError::Unavailable, ""))
    }

    fn run(&mut self, _program: Program) -> Result<(), Failure> {
        Err(failure(ComputeError::Unavailable, ""))
    }

    fn stop(&mut self) -> Result<(), Failure> {
        Err(failure(ComputeError::Unavailable, ""))
    }
}

fn main() {
    let arguments: Vec<String> = std::env::args().collect();
    let options = Options::read(arguments.iter().map(String::as_str)).unwrap_or_else(|e| {
        println!("{e}: the options are left aside");
        Options::default()
    });
    if !options.source.is_nvidias() {
        println!("the driver is fetched from {}, as the kernel command line says", options.source.url);
    }
    let record = store::load(&options.source);
    let worker = Worker::start();
    if worker.is_none() {
        println!("cannot start the worker: no driver is fetched and no program runs");
    }
    let listener = proto::register(protocol::NAME).ok();
    if listener.is_none() {
        println!("cannot register the compute service");
    }
    match &record {
        Some(r) => println!("ready (NVIDIA's driver {}: {} files, {} MiB)", r.release, r.files.len(), r.bytes() >> 20),
        None => println!("ready (NVIDIA's driver is not fetched)"),
    }
    let mut service = Service {
        options,
        worker,
        listener,
        clients: Vec::new(),
        next_client: 0,
        waiting: BTreeMap::new(),
        next_ticket: 0,
        cards: None,
        looking: false,
        cannot: None,
        record,
        fetching: false,
        vm: VmState::Off,
        devices: Vec::new(),
        measured: 0,
        measuring: false,
        events: None,
        sized: None,
        programs: BTreeMap::new(),
        next_job: 1,
        idle_at: None,
        problem: String::new(),
    };
    service.look();
    service.serve_forever()
}
