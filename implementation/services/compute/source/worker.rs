// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The worker: does what takes time (fetching the driver, starting the
//! GPU VM and the driver in it, starting a program there, stopping it) on
//! a thread of its own, one job at a time, so that the service answers
//! its other callers meanwhile. It alone talks to the device manager and
//! to the GPU VM's program ([`crate::vm`]); the service takes what each
//! job found when it is done.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use abi::RawHandle;
use compute::options::Source;
use compute::record::Record;
use nvidia::chip::Firmware;
use proto::compute::{Card, Device, Failure, PROGRESS, Program, Progress, Stage, VmState};
use runtime::object::{Channel, Event};
use runtime::println;
use runtime::sync::{Condvar, Mutex};

use crate::store;
use crate::vm::{Machine, Started};

/// How many bytes arrive between two notes of progress to a caller.
const PROGRESS_STEP: u64 = 1 << 20;

/// Something to do. A `ticket` names the call the job answers.
pub enum Job {
    /// Ask the device manager for the cards and whether a GPU VM can run.
    Look,
    /// Fetch the driver for cards of `families`; `who` agreed to NVIDIA's
    /// licence.
    Install { ticket: u64, source: Source, families: Vec<Firmware>, who: String, progress: Option<Channel> },
    /// Stop the GPU VM and remove the store.
    Remove { ticket: u64 },
    /// Start `program` as `job` for the Linux user `user`, starting the
    /// GPU VM first if it does not run, with `memory` MiB and `processors`
    /// processors, and the driver in it unless `driver` says not to.
    Run { ticket: u64, job: u64, user: u32, program: Program, memory: u64, processors: u32, driver: bool },
    /// Stop the GPU VM.
    Stop { ticket: Option<u64> },
    /// Ask the GPU VM what its cards' memory is now.
    Measure,
}

/// A job done.
pub enum Done {
    Looked(Result<(Vec<Card>, VmState, String), Failure>),
    Installed {
        ticket: u64,
        result: Result<Record, Failure>,
    },
    Removed {
        ticket: u64,
        result: Result<(), Failure>,
    },
    /// `started`: the GPU VM was started for it.
    Ran {
        ticket: u64,
        job: u64,
        result: Result<(), Failure>,
        started: Option<Started>,
    },
    Stopped {
        ticket: Option<u64>,
    },
    /// The cards as the GPU VM has them now; `None` where none runs, or
    /// it did not say.
    Measured(Option<Vec<Device>>),
}

struct Shared {
    jobs: Mutex<VecDeque<Job>>,
    wake: Condvar,
    done: Mutex<Vec<Done>>,
    /// Bytes of the installer that have arrived, while it is fetched.
    fetched: AtomicU64,
}

/// The service's handle on the worker: [`Worker::event_handle`] is
/// signalled when a job is done ([`Worker::take`]).
pub struct Worker {
    shared: Arc<Shared>,
    event: Event,
}

impl Worker {
    pub fn start() -> Option<Worker> {
        let event = Event::create().ok()?;
        let theirs = Event::from_handle(event.0.duplicate(None).ok()?);
        let shared = Arc::new(Shared {
            jobs: Mutex::new(VecDeque::new()),
            wake: Condvar::new(),
            done: Mutex::new(Vec::new()),
            fetched: AtomicU64::new(0),
        });
        let worker = shared.clone();
        runtime::thread::Builder::new()
            .name("compute-worker")
            .stack_size(1 << 20)
            .spawn(move || work(&worker, &theirs))
            .ok()?;
        Some(Worker { shared, event })
    }

    pub fn give(&self, job: Job) {
        self.shared.jobs.lock().push_back(job);
        self.shared.wake.notify_one();
    }

    pub fn take(&self) -> Vec<Done> {
        let _ = self.event.clear();
        core::mem::take(&mut *self.shared.done.lock())
    }

    pub fn event_handle(&self) -> RawHandle {
        self.event.raw()
    }

    /// Bytes of the installer that have arrived, while it is fetched.
    pub fn fetched(&self) -> u64 {
        self.shared.fetched.load(Ordering::Relaxed)
    }
}

fn work(shared: &Shared, done: &Event) {
    let mut machine = Machine::default();
    loop {
        let job = {
            let mut q = shared.jobs.lock();
            loop {
                if let Some(j) = q.pop_front() {
                    break j;
                }
                q = shared.wake.wait(q);
            }
        };
        let result = match job {
            Job::Look => Done::Looked(machine.look()),
            Job::Install { ticket, source, families, who, progress } => {
                // The store changes under a GPU VM that has it open.
                machine.stop();
                let result = install(shared, &source, &families, &who, progress.as_ref());
                match &result {
                    Ok(record) => println!(
                        "NVIDIA's driver {} is fetched: {} files, {} MiB",
                        record.release,
                        record.files.len(),
                        record.bytes() >> 20
                    ),
                    Err(e) => println!("NVIDIA's driver was not fetched: {e}"),
                }
                Done::Installed { ticket, result }
            }
            Job::Remove { ticket } => {
                machine.stop();
                let result = store::remove(nvidia::release::RELEASE.version);
                match &result {
                    Ok(()) => println!("NVIDIA's driver is removed"),
                    Err(e) => println!("NVIDIA's driver was not removed: {e}"),
                }
                Done::Removed { ticket, result }
            }
            Job::Run { ticket, job, user, program, memory, processors, driver } => {
                let store = store::directory(nvidia::release::RELEASE.version);
                match machine.ensure(&store, memory, processors, driver) {
                    Ok(started) => {
                        if let Some(started) = &started {
                            for device in &started.devices {
                                println!("the driver started {} at {}", device.name, device.address);
                            }
                        }
                        Done::Ran { ticket, job, result: machine.run(job, user, program), started }
                    }
                    Err(e) => {
                        println!("the GPU VM did not start: {e}");
                        // What was started of it does not stay, holding
                        // memory for nothing.
                        machine.stop();
                        Done::Ran { ticket, job, result: Err(e), started: None }
                    }
                }
            }
            Job::Stop { ticket } => {
                machine.stop();
                Done::Stopped { ticket }
            }
            Job::Measure => Done::Measured(machine.devices()),
        };
        shared.done.lock().push(result);
        let _ = done.signal();
    }
}

/// Fetches the driver, telling the caller and the service how it goes; a
/// caller that falls behind misses some of it.
fn install(
    shared: &Shared,
    source: &Source,
    families: &[Firmware],
    who: &str,
    progress: Option<&Channel>,
) -> Result<Record, Failure> {
    shared.fetched.store(0, Ordering::Relaxed);
    let mut last = (Stage::Fetch, 0u64);
    let mut told = |stage: Stage, done: u64, total: u64| {
        if stage == Stage::Fetch {
            shared.fetched.store(done, Ordering::Relaxed);
        }
        let due = stage != last.0 || done >= last.1 + PROGRESS_STEP || done == total;
        if let (true, Some(channel)) = (due, progress) {
            last = (stage, done);
            let _ = ipc::send_event(channel, PROGRESS, Progress { stage, done, total });
        }
    };
    store::install(source, families, who, &mut told)
}
