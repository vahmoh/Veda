// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Computing on graphics processors: NVIDIA's cards, NVIDIA's driver, and
//! the programs that compute on them (CUDA's).
//!
//! NVIDIA's driver runs in Linux, in a virtual machine of its own (the GPU
//! VM, documentation/NVIDIA.md), and so do the programs that use it: they
//! are Linux programs, which share their memory with the card through the
//! driver. Three protocols carry that, one for each pair that talks:
//!
//! - [`compute`], which the compute service (`compute`) serves to Veda's
//!   programs: which cards there are and whether the driver drives them,
//!   fetching the driver from NVIDIA and removing it, and running a
//!   program on a card.
//! - [`gpuvm`], which the device manager serves to the compute service
//!   alone: the cards, which are the device manager's to give, and the GPU
//!   VM, which it starts and stops.
//! - [`computevm`], which the GPU VM's Linux serves (its `compute`
//!   program) to the compute service alone: the driver, started with the
//!   files it was fetched as, and the programs.
//!
//! A program that runs on a card talks with whoever started it over one
//! channel, the two ends of which the compute service only hands on
//! ([`stream`]): what it reads and writes never passes through the
//! service. Its files are those of whoever started it, and no others: the
//! caller gives a connection to the file system of its own, narrowed to
//! what the program may reach ([`crate::fs::vfs::Client::confine`]), and
//! Linux serves the program's files from that connection.
//!
//! The driver is in two parts ([`Status::release`] names the one release
//! both are of). The kernel modules are part of Veda. The rest (the card's
//! firmware, and the libraries programs use the card through) is NVIDIA's
//! own, under NVIDIA's licence, and no part of Veda: the service fetches
//! it from NVIDIA when a person who may change the system asks and agrees
//! to that licence ([`compute::Client::install`]), and keeps it where it
//! alone writes.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use ipc::{enumeration, message, protocol};
use runtime::object::Channel;

/// The most arguments, and the most environment variables, a program is
/// started with.
pub const MAX_ARGUMENTS: usize = 1024;
/// The most bytes a program's name, arguments and environment take
/// together: they travel in one message.
pub const MAX_ARGUMENT_BYTES: usize = 32 * 1024;
/// The most bytes one [`stream`] event carries.
pub const STREAM_BYTES: usize = 32 * 1024;

/// The one service that runs a program on the cards: the models service,
/// whose engine answers for every account
/// (documentation/MODELS.md). Its program is no account's: it runs as a
/// Linux user of its own ([`ENGINE_USER`], above every account's), and
/// the files it sees are those the service shows it, at [`ENGINE_HOME`],
/// beside whichever account's home is there.
pub const ENGINE_SERVICE: &str = "models";
pub const ENGINE_USER: u32 = crate::accounts::LAST_UID + 1000;
pub const ENGINE_HOME: &str = "/run/models";

enumeration! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ComputeError {
        /// The caller may not do this.
        Denied = 1,
        /// The service is fetching or removing the driver, or the card is
        /// another account's for now.
        Busy = 2,
        /// The computer has no card NVIDIA's driver drives.
        NoCard = 3,
        /// The driver has not been fetched.
        NoDriver = 4,
        /// NVIDIA's licence was not agreed to.
        Licence = 5,
        /// The driver could not be fetched, or what arrived is not what
        /// NVIDIA published.
        Download = 6,
        /// The driver could not be kept or read where it is kept.
        Storage = 7,
        /// The GPU VM cannot run on this computer, or did not start.
        Unavailable = 8,
        /// The driver did not start the card.
        Driver = 9,
        /// The program could not be started.
        Program = 10,
        /// The request is not one the service can read (too long, or
        /// missing a part).
        Invalid = 11,
    }
}

impl fmt::Display for ComputeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ComputeError::Denied => "not allowed",
            ComputeError::Busy => "busy",
            ComputeError::NoCard => "no graphics card that NVIDIA's driver drives",
            ComputeError::NoDriver => "NVIDIA's driver is not here (`gpu install` fetches it)",
            ComputeError::Licence => "NVIDIA's licence was not agreed to",
            ComputeError::Download => "the driver could not be fetched",
            ComputeError::Storage => "the driver could not be stored",
            ComputeError::Unavailable => "the GPU VM is not available",
            ComputeError::Driver => "the driver did not start the card",
            ComputeError::Program => "the program could not be started",
            ComputeError::Invalid => "not a valid request",
        })
    }
}

message! {
    /// Why a call failed: the kind, and in words, for people.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Failure {
        pub error: ComputeError,
        pub detail: String,
    }
}

impl Failure {
    pub fn new(error: ComputeError, detail: impl Into<String>) -> Failure {
        Failure { error, detail: detail.into() }
    }
}

/// `the driver could not be fetched: download.nvidia.com did not answer`.
impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.detail.is_empty() { write!(f, "{}", self.error) } else { write!(f, "{}: {}", self.error, self.detail) }
    }
}

message! {
    /// One of NVIDIA's graphics processors, as the device manager finds it
    /// on the PCI bus.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Card {
        /// Where it is: `01:00.0` (bus, device, function).
        pub address: String,
        /// Its PCI device number (its vendor is NVIDIA).
        pub device: u16,
        /// What the card says it is: its `NV_PMC_BOOT_42` register
        /// (the `nvidia` library reads it: which chip, and whether the
        /// driver drives it); 0 where the card could not be read.
        pub chip: u32,
        /// The firmware's picture is on it: the screen the computer started
        /// with is plugged into this card.
        pub screen: bool,
        /// The GPU VM gets it. Not the card the screen is on, which stays
        /// as it is for the picture (unless the boot options give it), and
        /// no card where no GPU VM can run.
        pub given: bool,
    }
}

enumeration! {
    /// The GPU VM, as the device manager has it.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum VmState {
        /// It does not run.
        Off = 1,
        /// It runs, or is being started again after it ended.
        Running = 2,
        /// It ended too often too soon: it stays off until asked for again.
        Failed = 3,
        /// It cannot run here: the processors run no virtual machines, no
        /// IOMMU confines the cards, or the system has no Linux for it.
        Unavailable = 4,
    }
}

protocol! {
    /// The cards and the GPU VM, which the device manager serves to the
    /// compute service alone (any other caller's calls are refused).
    pub mod gpuvm = "gpuvm" {
        /// NVIDIA's graphics processors in the computer.
        1 => fn cards() -> Vec<Card>;
        /// The GPU VM's state, and why in words where it is
        /// [`VmState::Unavailable`] or [`VmState::Failed`].
        2 => fn state() -> (VmState, String);
        /// Starts the GPU VM with the cards, `memory` MiB and `processors`
        /// processors, unless it runs. It is started again when it ends,
        /// until [`gpuvm::Client::stop`].
        3 => fn start(memory: u64, processors: u32) -> (VmState, String);
        /// Stops the GPU VM: its memory is Veda's again, and its cards are
        /// reset.
        4 => fn stop() -> ();
    }
}

message! {
    /// A card the driver has started, as the driver names it.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Device {
        /// Where it is on the computer's PCI bus, as [`Card::address`].
        pub address: String,
        /// The name NVIDIA gives it: `NVIDIA GeForce RTX 3060`.
        pub name: String,
        /// Its memory, and how much of it is in use (MiB).
        pub memory: u64,
        pub used: u64,
    }
}

message! {
    /// A program to run on a card.
    #[derive(Debug)]
    pub struct Program {
        /// The file to run, a Linux program: a path in Veda's files, or a
        /// name looked for in `PATH`.
        pub file: String,
        /// Its arguments, the first of which is its name.
        pub arguments: Vec<String>,
        pub environment: Vec<(String, String)>,
        /// The directory it starts in, a path in Veda's files.
        pub directory: String,
        /// The directory of Veda's files it sees, at the same path in
        /// Linux: the home of whoever starts it. Its other files are
        /// Linux's own and the driver's.
        pub home: String,
        /// A connection to the file system narrowed to [`Self::home`],
        /// through which Linux reads and writes its files.
        pub files: Channel,
        /// Its input, output and end ([`stream`]).
        pub stream: Channel,
    }
}

/// What a program that runs on a card and whoever started it say to each
/// other on the program's channel, as events
/// (`ipc::send_event`, `ipc::decode_event`). The channel closing ends the
/// program, if it still runs.
pub mod stream {
    use ipc::{enumeration, message};

    /// To the program: bytes for its standard input ([`ipc::Bytes`], at
    /// most [`super::STREAM_BYTES`]).
    pub const INPUT: u32 = 1;
    /// To the program: its standard input has ended.
    pub const INPUT_END: u32 = 2;
    /// To the program: a [`Signal`].
    pub const SIGNAL: u32 = 3;
    /// From the program: bytes it wrote to its standard output.
    pub const OUTPUT: u32 = 16;
    /// From the program: bytes it wrote to its standard error.
    pub const ERRORS: u32 = 17;
    /// From the program: it has ended ([`Ended`]). Nothing follows.
    pub const ENDED: u32 = 18;

    enumeration! {
        /// What may be asked of a running program.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Signal {
            /// To stop what it is doing, as Control-C asks (Linux's
            /// `SIGINT`).
            Interrupt = 1,
            /// To end (`SIGTERM`).
            Terminate = 2,
            /// It is ended, whatever it does (`SIGKILL`).
            Kill = 3,
        }
    }

    message! {
        /// How a program ended.
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub struct Ended {
            /// Its exit status, where it ended itself.
            pub status: i32,
            /// The Linux signal that ended it, where one did; else 0.
            pub signal: i32,
            /// Why it never ran, where it did not; else empty.
            pub problem: alloc::string::String,
        }
    }
}

protocol! {
    /// The driver and the programs in the GPU VM, which its Linux serves
    /// to the compute service alone.
    pub mod computevm = "computevm" {
        /// Starts the driver of release `release`, whose firmware and
        /// libraries are in the directory `path` of Veda's files, which
        /// `store` reaches (a connection to the file system narrowed to
        /// it, read-only), unless it has; then the cards it started.
        /// `events` is told of each program's end ([`PROGRAM_ENDED`]).
        /// Without `driver` (testing Veda on a computer with no card)
        /// the files are put where programs find them and no driver is
        /// started: there are no cards then.
        1 => fn attach(release: String, path: String, store: Channel, events: Channel, driver: bool) -> Result<Vec<Device>, Failure>;
        /// The cards the driver has started, as they are now.
        2 => fn devices() -> Result<Vec<Device>, Failure>;
        /// Starts a program, which is `job` in [`PROGRAM_ENDED`] and runs
        /// as the Linux user `user`.
        3 => fn run(job: u64, user: u32, program: Program) -> Result<(), Failure>;
        /// Ends every program still running, and lets go of their files.
        4 => fn clear() -> ();
        /// The same, and then has the driver stop the cards, as it does
        /// when the last program has closed them: asked before the GPU
        /// VM is stopped, so that a card is left as the driver's next
        /// start expects it, and not in the middle of its work.
        5 => fn detach() -> ();
    }
}

/// The event the GPU VM sends when a program has ended: its `job` (`u64`).
pub const PROGRAM_ENDED: u32 = 1;

enumeration! {
    /// Whether NVIDIA's driver drives a card.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Support {
        /// It does.
        Driven = 1,
        /// The card is older than the driver's kernel modules drive (older
        /// than the GeForce 16 and RTX 20 series).
        TooOld = 2,
        /// The card is newer than the driver this release of Veda has.
        TooNew = 3,
        /// The card did not say what it is (asleep, or not answering).
        Unknown = 4,
    }
}

enumeration! {
    /// The part of the driver that is fetched from NVIDIA.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Driver {
        /// It has not been fetched.
        Absent = 1,
        /// It is being fetched ([`Status::done`] of [`Status::size`]) and
        /// unpacked.
        Fetching = 2,
        /// It is here.
        Installed = 3,
    }
}

message! {
    /// A card, for people: what it is, whether the driver drives it, and
    /// what the driver says of it once it has started it.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct CardStatus {
        pub card: Card,
        pub support: Support,
        /// What the card is, in words: `chip 176 (Ampere), revision A1`,
        /// or the driver's name for it once started.
        pub name: String,
        /// Its memory and how much is in use (MiB), once started; else 0.
        pub memory: u64,
        pub used: u64,
    }
}

message! {
    /// The cards, the driver and the GPU VM.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Status {
        pub cards: Vec<CardStatus>,
        /// The driver's release this release of Veda uses: `620.73.04`.
        pub release: String,
        pub driver: Driver,
        /// What fetching takes from NVIDIA (bytes), and how much has
        /// arrived while it is under way.
        pub size: u64,
        pub done: u64,
        pub vm: VmState,
        /// Programs running.
        pub programs: u32,
        /// What is wrong, in words, where something is (the last failure
        /// to fetch, to start the GPU VM or the driver); else empty.
        pub problem: String,
        /// The driver has something to drive here: a card it drives, and
        /// a GPU VM that gets the card. Where not, fetching it is refused,
        /// and so not offered.
        pub usable: bool,
    }
}

/// The event [`compute::Client::install`] sends as it goes: a
/// [`Progress`]. A caller that falls behind misses some.
pub const PROGRESS: u32 = 1;

enumeration! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Stage {
        /// Fetching from NVIDIA.
        Fetch = 1,
        /// Checking that what arrived is what NVIDIA published.
        Verify = 2,
        /// Unpacking the firmware and the libraries.
        Unpack = 3,
    }
}

message! {
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Progress {
        pub stage: Stage,
        /// Bytes done, of how many.
        pub done: u64,
        pub total: u64,
    }
}

protocol! {
    /// The compute service. Anyone may ask for [`compute::Client::status`];
    /// a person's programs may run programs on the cards
    /// ([`compute::Client::run`]); only those who may change the system
    /// (an administrator, from Settings or the Terminal) may fetch and
    /// remove the driver and stop the GPU VM.
    pub mod compute = "compute" {
        1 => fn status() -> Status;
        /// Where NVIDIA publishes the licence the fetched part of the
        /// driver is under, for people to read before they agree.
        2 => fn licence() -> String;
        /// Fetches the driver from NVIDIA, checks it and unpacks it, which
        /// takes minutes: the answer comes when it is done, other calls
        /// are answered meanwhile, and `progress` is told how it goes
        /// ([`PROGRESS`]). `agreed` says the person has read NVIDIA's
        /// licence and agrees to it; nothing is fetched otherwise
        /// ([`ComputeError::Licence`]).
        3 => fn install(agreed: bool, progress: Option<Channel>) -> Result<(), Failure>;
        /// Removes what was fetched, and stops the GPU VM.
        4 => fn remove() -> Result<(), Failure>;
        /// Runs a program on a card: starts the GPU VM and the driver if
        /// they do not run (which takes seconds; the answer comes once the
        /// program has been started, or could not be).
        5 => fn run(program: Program) -> Result<(), Failure>;
        /// Stops the GPU VM, ending the programs on it: its memory is
        /// Veda's again.
        6 => fn stop() -> Result<(), Failure>;
    }
}

// The largest stream event, and the largest request to run a program, fit
// a message.
const _: () = assert!(STREAM_BYTES + 64 + ipc::HEADER_LEN < abi::CHANNEL_MAX_BYTES);
const _: () = assert!(MAX_ARGUMENT_BYTES + 16 * MAX_ARGUMENTS + 8192 + ipc::HEADER_LEN < abi::CHANNEL_MAX_BYTES);

#[cfg(test)]
mod tests {
    use alloc::string::ToString;
    use alloc::vec;

    use ipc::{Decode, Decoder, Encode, Encoder};

    use super::*;

    fn round_trip<T: Encode + Decode + Clone + PartialEq + fmt::Debug>(value: T) {
        let mut e = Encoder::new();
        value.clone().encode(&mut e);
        let mut d = Decoder::new(&e.bytes, Vec::new());
        assert_eq!(T::decode(&mut d).ok(), Some(value));
        assert!(d.finish().is_ok());
    }

    fn card() -> Card {
        Card { address: "01:00.0".to_string(), device: 0x2520, chip: 0x1760_A100, screen: false, given: true }
    }

    #[test]
    fn what_is_said_of_cards_travels_whole() {
        round_trip(card());
        round_trip((VmState::Failed, "it keeps ending".to_string()));
        round_trip(Device {
            address: "01:00.0".to_string(),
            name: "NVIDIA GeForce RTX 3060".into(),
            memory: 12288,
            used: 1,
        });
        round_trip(Status {
            cards: vec![CardStatus {
                card: card(),
                support: Support::Driven,
                name: "chip 176".into(),
                memory: 0,
                used: 0,
            }],
            release: "620.73.04".into(),
            driver: Driver::Fetching,
            size: 412_406_429,
            done: 1 << 20,
            vm: VmState::Off,
            programs: 0,
            problem: String::new(),
            usable: true,
        });
        round_trip(Progress { stage: Stage::Unpack, done: 1, total: 2 });
        round_trip(stream::Ended { status: 1, signal: 0, problem: String::new() });
        round_trip(Failure::new(ComputeError::Download, "download.nvidia.com did not answer"));
    }

    #[test]
    fn a_failure_reads_as_a_sentence() {
        assert_eq!(Failure::new(ComputeError::NoCard, "").to_string(), "no graphics card that NVIDIA's driver drives");
        assert_eq!(
            Failure::new(ComputeError::Download, "the file is not NVIDIA's").to_string(),
            "the driver could not be fetched: the file is not NVIDIA's"
        );
    }
}
