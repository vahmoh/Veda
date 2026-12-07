// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The GPU VM, as the service's worker drives it: started by the device
//! manager when asked ([`proto::compute::gpuvm`]), then handed the
//! driver's store and told to start the driver, by the program its Linux
//! runs ([`proto::compute::computevm`]).
//!
//! Every call here waits (for Linux to start, for the driver to start a
//! card, which takes seconds), so all of it runs on the worker's thread.
//! A GPU VM that ended behind the service's back (Linux crashed, the
//! device manager restarted it) is found out when it is next needed, and
//! started and told again.

use nvidia::release::RELEASE;
use proto::compute::{Card, ComputeError, Device, Failure, Program, VmState, computevm, gpuvm};
use proto::fs::{Place, vfs};
use runtime::object::Channel;
use runtime::println;
use runtime::time::Duration;

/// How long the GPU VM's Linux is given to end the programs and have the
/// driver stop the cards, before the GPU VM is stopped whatever it does.
const DETACH_TIME_NS: u64 = 20_000_000_000;

/// How long the device manager has to answer, and how long it may take to
/// offer its service after the system started.
const MANAGER_TIME_NS: u64 = 10_000_000_000;
const MANAGER_TRIES: u32 = 60;
/// How long the GPU VM's Linux has to start and offer its service.
const BOOT_TIME: Duration = Duration::from_secs(90);
/// How long the driver has to start the cards: the modules are loaded and
/// each card's own processor is started with its firmware, read from the
/// store through the file system.
const ATTACH_TIME_NS: u64 = 300_000_000_000;
/// How long the other calls to the GPU VM's program may take.
const CALL_TIME_NS: u64 = 30_000_000_000;
/// How long a GPU VM told to stop has to be gone.
const STOP_TIME: Duration = Duration::from_secs(15);

const POLL: Duration = Duration::from_millis(200);

fn unavailable(why: impl Into<String>) -> Failure {
    Failure::new(ComputeError::Unavailable, why)
}

/// The GPU VM newly started: its cards as the driver names them, and the
/// channel its program tells the service of its programs' ends on.
pub struct Started {
    pub devices: Vec<Device>,
    pub events: Channel,
}

/// The worker's hold on the GPU VM.
#[derive(Default)]
pub struct Machine {
    manager: Option<gpuvm::Client>,
    session: Option<computevm::Client>,
}

impl Machine {
    /// The device manager, which is asked again if it stopped answering.
    fn manager(&mut self) -> Result<&gpuvm::Client, Failure> {
        if self.manager.is_none() {
            let channel = proto::connect(gpuvm::NAME).map_err(|_| unavailable("the device manager is not there"))?;
            let manager = gpuvm::Client::new(channel);
            manager.set_timeout(MANAGER_TIME_NS);
            self.manager = Some(manager);
        }
        self.manager.as_ref().ok_or_else(|| unavailable("the device manager is not there"))
    }

    /// One call to the device manager.
    fn ask<T>(&mut self, call: impl Fn(&gpuvm::Client) -> Result<T, ipc::IpcError>) -> Result<T, Failure> {
        let answer = call(self.manager()?);
        answer.map_err(|e| {
            self.manager = None;
            unavailable(format!("the device manager did not answer ({e})"))
        })
    }

    /// The cards, and whether a GPU VM can run here (why not, otherwise).
    /// The device manager may not be ready yet just after the system
    /// started: it is waited for.
    ///
    /// A GPU VM that runs already is one this service did not start: the
    /// service was started again, and no longer knows what runs there. It
    /// is stopped, as the service stops any it has no programs for.
    pub fn look(&mut self) -> Result<(Vec<Card>, VmState, String), Failure> {
        let mut tries = 0;
        loop {
            let looked = self.ask(|m| m.cards()).and_then(|cards| {
                let (mut state, why) = self.ask(|m| m.state())?;
                if state == VmState::Running && self.session.is_none() {
                    println!("a GPU VM runs that this service did not start: it is stopped");
                    self.stop();
                    state = VmState::Off;
                }
                Ok((cards, state, why))
            });
            match looked {
                Err(_) if tries < MANAGER_TRIES => {
                    tries += 1;
                    runtime::time::sleep(Duration::from_secs(1));
                }
                looked => return looked,
            }
        }
    }

    /// The cards as the GPU VM's program has them now, their memory and
    /// how much of it is in use among it; `None` where no GPU VM runs, or
    /// its program does not say.
    pub fn devices(&self) -> Option<Vec<Device>> {
        self.session.as_ref()?.devices().ok()?.ok()
    }

    /// Makes sure the GPU VM runs with the driver started from the store
    /// at `store` (a path of the file system): `Some` if this call started
    /// it, with `memory` MiB and `processors` processors. Without `driver`
    /// no driver is started (testing Veda on a computer with no card).
    pub fn ensure(
        &mut self,
        store: &str,
        memory: u64,
        processors: u32,
        driver: bool,
    ) -> Result<Option<Started>, Failure> {
        if let Some(session) = &self.session {
            match session.devices() {
                Ok(Ok(_)) => return Ok(None),
                Ok(Err(_)) if !driver => return Ok(None),
                // The driver is there and not well: starting the GPU VM
                // afresh is what there is to try.
                Ok(Err(e)) => println!("the driver in the GPU VM: {e}; the GPU VM is started again"),
                Err(e) => println!("the GPU VM does not answer ({e}): it is started again"),
            }
            self.stop();
        }
        let deadline = runtime::time::Instant::now();
        let mut last = String::from("its Linux did not start in time");
        while deadline.elapsed() < BOOT_TIME {
            // Asked for again each time round: it starts once it is gone
            // if it was still being stopped.
            match self.ask(|m| m.start(memory, processors))? {
                (VmState::Running, _) => {}
                (_, why) => return Err(unavailable(why)),
            }
            // Its Linux offers the service once it has started.
            let Ok(channel) = proto::connect(computevm::NAME) else {
                runtime::time::sleep(POLL);
                continue;
            };
            let session = computevm::Client::new(channel);
            session.set_timeout(ATTACH_TIME_NS);
            let (files, (ours, theirs)) = match (store_files(store), Channel::create()) {
                (Ok(files), Ok(ends)) => (files, ends),
                (Err(e), _) => return Err(e),
                (_, Err(e)) => return Err(unavailable(format!("no channel for the GPU VM ({e})"))),
            };
            match session.attach(RELEASE.version.into(), store.into(), files, theirs, driver) {
                Ok(Ok(devices)) => {
                    session.set_timeout(CALL_TIME_NS);
                    self.session = Some(session);
                    return Ok(Some(Started { devices, events: ours }));
                }
                // The driver said why it did not start the cards.
                Ok(Err(e)) => return Err(e),
                // A connection to a GPU VM that is gone (the one stopped
                // before this one started): the next is asked.
                Err(e) => {
                    last = format!("its program did not answer ({e})");
                    runtime::time::sleep(POLL);
                }
            }
        }
        Err(unavailable(format!("the GPU VM was started, but {last}")))
    }

    /// Starts `program` as `job` for the Linux user `user`. The GPU VM
    /// runs ([`Self::ensure`]).
    pub fn run(&mut self, job: u64, user: u32, program: Program) -> Result<(), Failure> {
        let Some(session) = &self.session else { return Err(unavailable("the GPU VM does not run")) };
        match session.run(job, user, program) {
            Ok(result) => result,
            Err(e) => {
                self.session = None;
                Err(unavailable(format!("the GPU VM did not answer ({e})")))
            }
        }
    }

    /// Stops the GPU VM, ending the programs on it, and waits until it is
    /// gone: its memory is Veda's again, and its cards are reset. The
    /// driver is asked to stop the cards first, which leaves them as its
    /// next start expects them where a card cannot be reset (the screen
    /// is on it); a GPU VM that does not answer is stopped all the same.
    pub fn stop(&mut self) {
        if let Some(session) = self.session.take() {
            session.set_timeout(DETACH_TIME_NS);
            if session.detach().is_err() {
                println!("the GPU VM did not stop its cards before it was stopped");
            }
        }
        if self.ask(|m| m.stop()).is_err() {
            return;
        }
        let asked = runtime::time::Instant::now();
        while asked.elapsed() < STOP_TIME {
            match self.ask(|m| m.state()) {
                Ok((VmState::Running, _)) => runtime::time::sleep(POLL),
                _ => return,
            }
        }
        println!("the GPU VM is still there {} s after it was stopped", STOP_TIME.as_secs());
    }
}

/// A connection to the file system that reaches the store at `store`, to
/// read, and nothing else: what the GPU VM's Linux is handed, and serves
/// the driver's files from.
fn store_files(store: &str) -> Result<Channel, Failure> {
    let storage = |why: String| Failure::new(ComputeError::Storage, why);
    let channel = proto::connect(vfs::NAME).map_err(|_| storage("the file system is not there".into()))?;
    let files = vfs::Client::new(channel);
    files.set_timeout(CALL_TIME_NS);
    match files.confine(vec![Place { path: store.into(), write: false }]) {
        Ok(Ok(())) => Ok(files.into_channel()),
        Ok(Err(e)) => Err(storage(format!("the file system did not narrow a connection to the store ({e})"))),
        Err(e) => Err(storage(format!("the file system did not answer ({e})"))),
    }
}
