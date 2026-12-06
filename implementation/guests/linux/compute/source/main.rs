// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! `compute` — the GPU VM's own program (documentation/NVIDIA.md).
//!
//! It serves Veda's compute service, and no one else, with what only
//! Linux can do ([`proto::compute::computevm`]): mount the files the
//! service fetched from NVIDIA where the driver and programs look for
//! them ([`files`]); start NVIDIA's driver from the kernel modules in the
//! image and say which cards it started ([`driver`]); and run people's
//! programs on them, each as a Linux user of its own in its person's
//! home, with its input and output carried to whoever started it
//! ([`jobs`]).
//!
//! The GPU VM's Linux reaches nothing of Veda: this program provides its
//! one service and is handed what it needs on it. A connection is served
//! only if Veda's registry says the compute service made it.
//!
//! `compute job ...` and `compute job-first ...` are the two processes
//! that stand around a person's program ([`jobs`]), which this program
//! starts itself.

mod driver;
mod files;
mod jobs;

use std::sync::Arc;
use std::time::Duration;

use abi::signals;
use guest_sys::retry::Backoff;
use ipc::WaitSet;
use proto::compute::{ComputeError, Device, Failure, Program, computevm};
use runtime::object::Channel;

/// The service that is served, and no other.
const COMPUTE: &str = "compute";
/// How long programs that were ended are waited for before the cards are
/// stopped under them.
const ENDING: Duration = Duration::from_secs(5);

/// What is served: the driver's files once mounted, the driver once
/// started, the programs, and where their ends are told.
#[derive(Default)]
struct Service {
    /// The release whose files are mounted.
    mounted: Option<String>,
    /// The driver, once it was asked for.
    driver: Option<driver::Driver>,
    jobs: jobs::Jobs,
    events: Option<Arc<Channel>>,
}

/// A card's place on the computer's own PCI bus (`01:00.0`), from its
/// place on the guest's as Linux names it (`0000:00:02.0`): the kernel's
/// command line says it (`veda.host=00:02.0=01:00.0`).
fn host(guest: &str) -> Option<String> {
    let guest = guest.strip_prefix("0000:").unwrap_or(guest);
    let cmdline = std::fs::read_to_string("/proc/cmdline").ok()?;
    cmdline
        .split_whitespace()
        .filter_map(|option| option.strip_prefix("veda.host=")?.split_once('='))
        .find_map(|(there, here)| (there == guest).then(|| here.to_string()))
}

impl computevm::Server for Service {
    fn attach(
        &mut self,
        release: String,
        path: String,
        store: Channel,
        events: Channel,
        driver: bool,
    ) -> Result<Vec<Device>, Failure> {
        self.events = Some(Arc::new(events));
        match &self.mounted {
            None => {
                files::store(store, &path, &release)?;
                self.mounted = Some(release.clone());
            }
            Some(mounted) if *mounted == release => {}
            Some(mounted) => {
                // The files of one release are this run's: the service
                // starts the GPU VM anew for another's.
                return Err(Failure::new(
                    ComputeError::Storage,
                    format!("the files of release {mounted} are mounted, not {release}'s"),
                ));
            }
        }
        if !driver {
            println!("compute: ready for programs, with no driver, as asked");
            return Ok(Vec::new());
        }
        driver::start(&release)?;
        self.driver.get_or_insert_with(driver::Driver::default).devices(host)
    }

    fn devices(&mut self) -> Result<Vec<Device>, Failure> {
        match (&mut self.driver, &self.mounted) {
            (Some(driver), _) => driver.devices(host),
            // Attached without a driver: there are no cards.
            (None, Some(_)) => Ok(Vec::new()),
            (None, None) => Err(Failure::new(ComputeError::Driver, "the driver is not started")),
        }
    }

    fn run(&mut self, job: u64, user: u32, program: Program) -> Result<(), Failure> {
        let Some(events) = &self.events else {
            return Err(Failure::new(ComputeError::Driver, "the driver's files are not here yet"));
        };
        self.jobs.run(job, user, program, events)
    }

    fn clear(&mut self) {
        self.jobs.clear();
    }

    fn detach(&mut self) {
        self.jobs.clear();
        // The programs have the cards open too, and the driver stops a
        // card when the last has closed it: they are ended by now, or
        // within moments.
        let asked = std::time::Instant::now();
        while self.jobs.count() > 0 && asked.elapsed() < ENDING {
            std::thread::sleep(Duration::from_millis(20));
        }
        if self.driver.take().is_some() {
            println!("compute: the cards are stopped");
        }
    }
}

/// Serves the compute service's connections, one at a time (the newest is
/// the one served: the service connects again when it has been started
/// again).
fn serve() -> ! {
    let mut backoff = Backoff::new(Duration::from_secs(1), Duration::from_secs(30));
    let listener = loop {
        match proto::register(computevm::NAME) {
            Ok(listener) => break listener,
            Err(_) => std::thread::sleep(backoff.delay()),
        }
    };
    println!("compute: ready");
    let mut service = Service::default();
    let mut client: Option<Channel> = None;
    loop {
        let mut ws = WaitSet::new();
        ws.add(listener.raw(), signals::READABLE, 0);
        if let Some(client) = &client {
            ws.add(client.raw(), signals::READABLE | signals::PEER_CLOSED, 1);
        }
        let Ok(ready) = ws.wait(abi::DEADLINE_INFINITE) else {
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        for (key, observed) in ready {
            if key == 0 {
                while let Some((channel, who)) = proto::accept_with_identity(&listener) {
                    if who.service && who.name == COMPUTE {
                        client = Some(channel);
                    } else {
                        println!("compute: {} is not served", who.name);
                    }
                }
                continue;
            }
            let Some(channel) = &client else { continue };
            while let Ok(message) = channel.read() {
                if let Ok(reply) = computevm::dispatch(&mut service, message) {
                    let _ = reply.send(channel);
                }
            }
            if observed & signals::PEER_CLOSED != 0 {
                client = None;
            }
        }
    }
}

fn main() {
    let arguments: Vec<String> = std::env::args().collect();
    let rest = arguments.get(2..).unwrap_or(&[]);
    match arguments.get(1).map(String::as_str) {
        Some("job") => std::process::exit(jobs::supervise(rest)),
        Some("job-first") => std::process::exit(jobs::first(rest)),
        _ => {}
    }
    serve()
}
