// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! NVIDIA's driver in the GPU VM: started from the kernel modules Veda's
//! image has and the firmware the compute service fetched, which Linux
//! sees where it looks for firmware ([`crate::files::store`]).
//!
//! The order matters. The driver asks Linux for a card's firmware when it
//! starts the card, so the fetched files are there before anything is
//! loaded. `nvidia` is loaded first; `nvidia-uvm`, which shares a
//! program's memory with a card and CUDA does not work without, after it.
//! The driver makes no device files itself: they are made here, for
//! everyone, as NVIDIA's own tools make them.
//!
//! A card is started when its device file is first opened: the driver
//! gives the card's own processor its firmware then, and the open fails
//! if the card does not come up. So a card is one the driver has started
//! exactly if its device file opens, and it stays started for as long as
//! the file stays open: [`Driver`] keeps each card's open, so that a
//! program does not wait for the card to start, nor the card lose what it
//! was told between two programs.
//!
//! How much memory a card has, and how much is in use, NVIDIA's own tool
//! says ([`cards::memory`]): it is run for it, as a user that is no one's
//! and for no longer than [`MEASURE_TIME`], when what it last said is
//! older than [`MEASURE_AGE`]. A card whose memory the tool does not say
//! is a card all the same, of a size that is not known.

use std::collections::BTreeMap;
use std::ffi::CString;
use std::fs::File;
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use guest_compute::cards::{self, Information, Memory};
use guest_compute::start::{FILES, LIBRARIES};
use proto::compute::{ComputeError, Device, Failure};

/// Where Linux looks for NVIDIA's firmware: `nvidia/RELEASE/NAME.bin`.
const FIRMWARE: &str = "/lib/firmware/nvidia";
/// The modules, in the order they are loaded.
const MODULES: [&str; 2] = ["nvidia", "nvidia-uvm"];
/// The driver's major device number, which NVIDIA fixed, and the minor of
/// its control file; a card's file has the card's own minor.
const MAJOR: u32 = 195;
const CONTROL_MINOR: u32 = 255;
/// Where the driver says what cards it has.
const CARDS: &str = "/proc/driver/nvidia/gpus";
/// The Linux user NVIDIA's tool is run as: no one's, and not the
/// administrator (the driver's device files are open to everyone).
const NOBODY: u32 = 65534;
/// How long what the tool said of the cards' memory is good for: a
/// program that is starting takes memory by the second.
const MEASURE_AGE: Duration = Duration::from_secs(2);
/// How long the tool may take before it is ended.
const MEASURE_TIME: Duration = Duration::from_secs(15);

fn failure(what: &str, e: impl std::fmt::Display) -> Failure {
    Failure::new(ComputeError::Driver, format!("{what}: {e}"))
}

/// Whether the driver's modules are loaded.
pub fn loaded() -> bool {
    Path::new("/proc/driver/nvidia/version").exists()
}

/// The driver, once started: the cards it has started, each by the
/// number of its device file, which is kept open. Dropping it closes
/// them, and with the last close of a card the driver stops the card: its
/// processor is taken out of the firmware it runs, as a later start (this
/// GPU VM's or the next one's) needs to find it.
#[derive(Default)]
pub struct Driver {
    started: BTreeMap<u32, File>,
    /// What NVIDIA's tool last said of the cards' memory, when it was
    /// last asked, and whether it said nothing then.
    memory: Vec<Memory>,
    measured: Option<Instant>,
    unsaid: bool,
}

/// Asks NVIDIA's tool for the cards' memory.
fn measure() -> Result<Vec<Memory>, String> {
    let tool = format!("{FILES}/bin/nvidia-smi");
    let mut command = Command::new(&tool);
    command
        .args(["--query-gpu=pci.bus_id,memory.total,memory.used", "--format=csv,noheader,nounits"])
        .env_clear()
        .env("LD_LIBRARY_PATH", LIBRARIES)
        .current_dir("/")
        .uid(NOBODY)
        .gid(NOBODY)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    // SAFETY: between `fork` and `exec` the closure makes one system
    // call, on numbers.
    unsafe {
        command.pre_exec(|| {
            // No way to more rights, through anything it starts.
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0 {
                Ok(())
            } else {
                Err(std::io::Error::last_os_error())
            }
        });
    }
    let mut child = command.spawn().map_err(|e| format!("{tool}: {e}"))?;
    // Its answer is a line a card: it fits the pipe, and is read when the
    // tool has ended.
    let asked = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if asked.elapsed() < MEASURE_TIME => std::thread::sleep(Duration::from_millis(10)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{tool} did not answer in {} s", MEASURE_TIME.as_secs()));
            }
            Err(e) => return Err(format!("{tool}: {e}")),
        }
    };
    let mut answer = String::new();
    if let Some(mut said) = child.stdout.take() {
        let _ = said.read_to_string(&mut answer);
    }
    let memory = cards::memory(&answer);
    if memory.is_empty() {
        let said = answer.lines().next().unwrap_or("nothing");
        return Err(format!("{tool} ended with {status} and said: {}", said.chars().take(120).collect::<String>()));
    }
    Ok(memory)
}

/// Starts the driver of `release`, whose firmware Linux has been shown:
/// loads the modules and makes the device files. Loaded modules stay
/// loaded: a second start only makes sure of the device files.
pub fn start(release: &str) -> Result<(), Failure> {
    if release != nvidia::release::RELEASE.version {
        return Err(Failure::new(
            ComputeError::Driver,
            format!(
                "the fetched files are of release {release}, the kernel modules of {}",
                nvidia::release::RELEASE.version
            ),
        ));
    }
    if !loaded() {
        if !Path::new(FIRMWARE).join(release).is_dir() {
            return Err(Failure::new(ComputeError::Storage, "the fetched files have no firmware"));
        }
        for module in MODULES {
            load(module)?;
        }
    }
    nodes()
}

/// Loads `/lib/modules/NAME.ko`, with no parameters: the driver's own
/// defaults are what it is tested with.
fn load(module: &str) -> Result<(), Failure> {
    let path = format!("/lib/modules/{module}.ko");
    let file = File::open(&path).map_err(|e| failure(&path, e))?;
    let none = CString::default();
    // SAFETY: the call reads the module from the open file and the
    // parameters from a string that lives through it.
    let loaded = unsafe { libc::syscall(libc::SYS_finit_module, file.as_raw_fd(), none.as_ptr(), 0) };
    if loaded != 0 {
        let e = std::io::Error::last_os_error();
        // No card of NVIDIA's, or none it drives: Linux says "no such
        // device" for a module that found nothing to drive.
        let error = if e.raw_os_error() == Some(libc::ENODEV) { ComputeError::NoCard } else { ComputeError::Driver };
        return Err(Failure::new(error, format!("the module {module} did not load: {e}")));
    }
    println!("compute: loaded {module}");
    Ok(())
}

/// Makes a character device file open to everyone, unless it is there.
fn node(path: &str, major: u32, minor: u32) -> Result<(), Failure> {
    if Path::new(path).exists() {
        return Ok(());
    }
    let name = CString::new(path).map_err(|e| failure(path, e))?;
    // SAFETY: the call reads the path from a string that lives through it.
    let made = unsafe { libc::mknod(name.as_ptr(), libc::S_IFCHR | 0o666, libc::makedev(major, minor)) };
    if made != 0 {
        return Err(failure(path, std::io::Error::last_os_error()));
    }
    // The mode asked for, whatever this process's mask.
    // SAFETY: as above.
    unsafe { libc::chmod(name.as_ptr(), 0o666) };
    Ok(())
}

/// The driver's device files: its control file, one for each card, and
/// those of `nvidia-uvm`, whose major device number Linux chose.
fn nodes() -> Result<(), Failure> {
    node("/dev/nvidiactl", MAJOR, CONTROL_MINOR)?;
    for (_, card) in listed() {
        node(&format!("/dev/nvidia{}", card.minor), MAJOR, card.minor)?;
    }
    let devices = std::fs::read_to_string("/proc/devices").map_err(|e| failure("/proc/devices", e))?;
    let major = cards::major(&devices, "nvidia-uvm")
        .ok_or_else(|| Failure::new(ComputeError::Driver, "Linux lists no nvidia-uvm device"))?;
    node("/dev/nvidia-uvm", major, 0)?;
    node("/dev/nvidia-uvm-tools", major, 1)
}

/// The cards the driver lists, each with its place on the guest's PCI bus
/// (the directory's name: `0000:00:02.0`).
fn listed() -> Vec<(String, Information)> {
    let Ok(directory) = std::fs::read_dir(CARDS) else { return Vec::new() };
    let mut cards: Vec<(String, Information)> = directory
        .flatten()
        .filter_map(|entry| {
            let text = std::fs::read_to_string(entry.path().join("information")).ok()?;
            Some((entry.file_name().to_string_lossy().into_owned(), cards::information(&text)?))
        })
        .collect();
    cards.sort_by_key(|(_, card)| card.minor);
    cards
}

impl Driver {
    /// The cards the driver has started, as the compute service is told
    /// of them, having started those that were not: this is where a card
    /// that cannot work is found out, and why. `host` gives a card's
    /// place on the computer's PCI bus from its place on the guest's,
    /// where Linux was told it.
    pub fn devices(&mut self, host: impl Fn(&str) -> Option<String>) -> Result<Vec<Device>, Failure> {
        if !loaded() {
            return Err(Failure::new(ComputeError::Driver, "the driver is not started"));
        }
        let mut problems = Vec::new();
        for (address, card) in listed() {
            if self.started.contains_key(&card.minor) {
                continue;
            }
            // Read and write, and waiting: an open that does not wait is
            // answered before the card has started.
            match File::options().read(true).write(true).open(format!("/dev/nvidia{}", card.minor)) {
                Ok(file) => {
                    self.started.insert(card.minor, file);
                }
                Err(e) => {
                    println!("compute: the card at {address} did not start: {e}");
                    problems.push(format!("{} did not start ({e})", host(&address).unwrap_or(address)));
                }
            }
        }
        let started: Vec<(String, Information)> =
            listed().into_iter().filter(|(_, card)| self.started.contains_key(&card.minor)).collect();
        if started.is_empty() {
            let why = if problems.is_empty() { "the driver lists no card".to_string() } else { problems.join("; ") };
            return Err(Failure::new(ComputeError::Driver, why));
        }
        // The first time, and when a card's memory has changed, the log
        // says what was found: this is asked often.
        let before = (self.measured.is_some(), self.memory.clone());
        self.measure();
        let news = before != (true, self.memory.clone());
        // What the driver says of a card once it has started it: its
        // firmware's release among it.
        let devices = started
            .into_iter()
            .map(|(address, card)| {
                let memory = cards::place(&address).and_then(|place| self.memory.iter().find(|m| m.place == place));
                if news {
                    let firmware = card.firmware.as_deref().unwrap_or("none it names");
                    let size = match memory {
                        Some(m) => format!("{} MiB of memory, {} in use", m.total, m.used),
                        None => "memory of a size that is not known".to_string(),
                    };
                    println!("compute: {} at {address} is started, on firmware {firmware}: {size}", card.model);
                }
                Device {
                    address: host(&address).unwrap_or(address),
                    name: card.model,
                    memory: memory.map_or(0, |m| m.total),
                    used: memory.map_or(0, |m| m.used),
                }
            })
            .collect();
        Ok(devices)
    }

    /// Asks NVIDIA's tool for the cards' memory, unless it was asked
    /// moments ago. Where it does not say, what it last said stays (a
    /// card's size does not change), and the log says so once.
    fn measure(&mut self) {
        if self.measured.is_some_and(|when| when.elapsed() < MEASURE_AGE) {
            return;
        }
        match measure() {
            Ok(memory) => {
                self.memory = memory;
                self.unsaid = false;
            }
            Err(why) => {
                if !self.unsaid {
                    println!("compute: the cards' memory is not known: {why}");
                }
                self.unsaid = true;
            }
        }
        self.measured = Some(Instant::now());
    }
}
