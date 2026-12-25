// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The installer (`installer`): puts Veda on one of the computer's disks,
//! beside the systems already there or in their place.
//!
//! The service runs only where Veda was started to be installed (the boot
//! menu's *Install Veda*, documentation/INSTALLING.md), and alone may
//! write a disk whole (`block::INSTALLER`). Only the *Install Veda*
//! application and the programs the kernel command line asks for may call
//! it ([`InstallError::Denied`] for the rest), as what it does cannot be
//! undone.
//!
//! An installation goes in three steps. [`installer::Client::disks`] says
//! what each disk holds and the ways Veda can go on it, with the reason
//! for each way it cannot. [`installer::Client::preview`] says what a
//! disk would hold after a [`Request`], which the person is shown.
//! [`installer::Client::start`] carries the request out, if the disk is
//! still as [`Disk::token`] saw it (else [`InstallError::Changed`]); it
//! answers at once, and [`installer::Client::progress`] tells how far the
//! installation is, and how it ended. Veda's home is encrypted if it is
//! given a [`Password`] for it.
//!
//! Sizes and places are in bytes.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt;

use abi::map_flags::{READ, WRITE};
use ipc::{Decode, DecodeError, Decoder, Encode, Encoder, enumeration, message, protocol};
use runtime::Vmo;
use runtime::vm::Mapping;
use zeroize::{Zeroize, Zeroizing};

/// The role of the handle the installer is started with: a VMO of the
/// system image Veda started from, which is what it installs.
pub const IMAGE_ROLE: u32 = abi::startup::role::USER;

enumeration! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum InstallError {
        /// The caller may not install Veda.
        Denied = 1,
        /// An installation is under way, or one is done.
        Busy = 2,
        /// The computer has no disk of the name given.
        NotFound = 3,
        /// The disk cannot take Veda the way asked (the detail says why).
        Unsuitable = 4,
        /// The disk is not as it was when the request was made: show it
        /// again.
        Changed = 5,
        /// The disk failed to read or to write.
        Disk = 6,
        /// The installation was stopped before it changed the disk.
        Cancelled = 7,
        /// The installer lacks what it installs.
        Unavailable = 8,
        /// What was written did not read back as it was written.
        Verify = 9,
        /// The home cannot be encrypted with the password given (the
        /// detail says why).
        Password = 10,
    }
}

impl fmt::Display for InstallError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            InstallError::Denied => "only the Install Veda application installs Veda",
            InstallError::Busy => "an installation is under way already",
            InstallError::NotFound => "the computer has no such disk",
            InstallError::Unsuitable => "the disk cannot take Veda this way",
            InstallError::Changed => "the disk has changed since it was shown",
            InstallError::Disk => "the disk failed",
            InstallError::Cancelled => "the installation was stopped",
            InstallError::Unavailable => "the installer cannot install from here",
            InstallError::Verify => "what was written to the disk did not read back right",
            InstallError::Password => "the files cannot be encrypted with this password",
        })
    }
}

message! {
    /// Why a call failed: the kind, and in words, for people.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Failure {
        pub error: InstallError,
        pub detail: String,
    }
}

impl Failure {
    pub fn new(error: InstallError, detail: impl Into<String>) -> Failure {
        Failure { error, detail: detail.into() }
    }
}

/// `the disk cannot take Veda this way: it has 3 GiB free of the 7 needed`.
impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.detail.is_empty() { write!(f, "{}", self.error) } else { write!(f, "{}: {}", self.error, self.detail) }
    }
}

enumeration! {
    /// How a disk is divided.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Table {
        /// Not divided: a new disk, or one used whole by something Veda
        /// does not know.
        None = 1,
        /// A GUID partition table, which Veda can add its partitions to.
        Gpt = 2,
        /// A GUID partition table with faults: read, but not changed.
        Faulty = 3,
        /// The older table of BIOS computers (MBR), which Veda replaces
        /// with the disk, or leaves.
        Mbr = 4,
    }
}

enumeration! {
    /// Whose a part of a disk is: what its picture is coloured by.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Owner {
        /// No one's: free space.
        Free = 1,
        /// The firmware's: the EFI system partition the systems start
        /// from.
        Firmware = 2,
        Windows = 3,
        Linux = 4,
        Apple = 5,
        Veda = 6,
        Other = 7,
    }
}

message! {
    /// A part of a disk: a partition, or free space.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Part {
        pub owner: Owner,
        /// What it is, in words: `Windows`, `Free space`, `Veda's home`.
        pub label: String,
        /// The name its partition table gives it ("" if none).
        pub name: String,
        /// Where it starts on the disk, and its size.
        pub start: u64,
        pub size: u64,
        /// Whether a [`Request`] would make it: of a preview only.
        pub new: bool,
    }
}

message! {
    /// The room Veda may take beside what a disk holds.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Room {
        /// The least Veda needs, and the most there is: the size of the
        /// largest free space.
        pub least: u64,
        pub most: u64,
    }
}

message! {
    /// A disk, and the ways Veda can go on it.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Disk {
        /// What [`Request::disk`] names it by.
        pub id: String,
        /// What it says it is ("" if it says nothing).
        pub model: String,
        pub size: u64,
        pub table: Table,
        /// What it holds, in the order it lies on the disk.
        pub parts: Vec<Part>,
        /// The systems found on it, in words: `Windows`, `Linux`.
        pub systems: Vec<String>,
        /// Whether a Windows on it is encrypted with BitLocker, which asks
        /// for its recovery key when the way the computer starts changes.
        pub bitlocker: bool,
        /// The room for Veda beside what is there, or why there is none
        /// (`beside_why`, in words).
        pub beside: Option<Room>,
        pub beside_why: String,
        /// Whether Veda can take the disk whole, or why not.
        pub whole: bool,
        pub whole_why: String,
        /// Whether a Veda on it can be installed anew, keeping its home
        /// and its language models, or why not ("" if no Veda is there).
        pub renew: bool,
        pub renew_why: String,
        /// Stands for the disk as it was read: a request carries it back.
        pub token: u64,
    }
}

enumeration! {
    /// The way Veda goes on a disk.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Mode {
        /// In free space, beside what is there: nothing there is changed.
        Beside = 1,
        /// On the whole disk: everything on it is lost.
        Whole = 2,
        /// Over the system of a Veda already there: its home and its
        /// language models are kept.
        Renew = 3,
    }
}

message! {
    /// What to install where.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Request {
        pub disk: String,
        pub mode: Mode,
        /// The room Veda takes of the free space ([`Mode::Beside`] only;
        /// between [`Room::least`] and [`Room::most`]).
        pub space: u64,
        /// Whether the computer starts Veda first, with a menu of the
        /// other systems, or goes on starting what it starts now.
        pub first: bool,
        /// [`Disk::token`] of the disk as the person was shown it.
        pub token: u64,
    }
}

/// The password a home is encrypted with, on its way to the installer. It
/// is in memory that both sides map: a message leaves copies behind, in
/// both of them and in the kernel.
pub struct Password(Vmo);

impl Password {
    pub fn new(text: &str) -> Result<Password, abi::Error> {
        let page = Mapping::anonymous(abi::PAGE_SIZE)?;
        // SAFETY: new memory, which nothing else has.
        let bytes = unsafe { page.as_mut_slice() };
        bytes.get_mut(..text.len()).ok_or(abi::Error::InvalidArgs)?.copy_from_slice(text.as_bytes());
        page.vmo().0.duplicate(None).map(|handle| Password(Vmo::from_handle(handle)))
    }

    /// The password, wiped from the memory it came in; `None` if that holds
    /// no text.
    pub fn take(self) -> Option<Zeroizing<String>> {
        let page = Mapping::new(self.0, abi::PAGE_SIZE, READ | WRITE).ok()?;
        // SAFETY: whoever sent it has written it, and keeps nothing of it.
        let bytes = unsafe { page.as_mut_slice() };
        // What is looked at is a copy, which nobody else can still change.
        let mut text = Zeroizing::new(bytes.to_vec());
        bytes.zeroize();
        let end = text.iter().position(|&byte| byte == 0).unwrap_or(text.len());
        text.truncate(end);
        core::str::from_utf8(&text).ok().map(|text| Zeroizing::new(String::from(text)))
    }
}

impl Encode for Password {
    fn encode(self, e: &mut Encoder) {
        self.0.encode(e);
    }
}

impl Decode for Password {
    fn decode(d: &mut Decoder) -> Result<Password, DecodeError> {
        Vmo::decode(d).map(Password)
    }
}

enumeration! {
    /// How far an installation is.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Stage {
        /// None was started.
        Idle = 1,
        /// Checking the disk and making ready: nothing is changed yet.
        Preparing = 2,
        /// Writing Veda to the disk ([`Progress::done`] of
        /// [`Progress::total`] bytes).
        Copying = 3,
        /// Reading back what was written.
        Checking = 4,
        /// Writing what makes the computer start Veda, and the partition
        /// table: it cannot be stopped from here on.
        Finishing = 5,
        /// Veda is installed ([`Progress::outcome`]).
        Done = 6,
        /// It failed ([`Progress::failure`] says how, and what state the
        /// disk is in).
        Failed = 7,
    }
}

message! {
    /// An installation that is done.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Outcome {
        /// The other systems on the disk, which go on starting as before.
        pub systems: Vec<String>,
        /// Whether the computer starts Veda first.
        pub first: bool,
        /// Whether a Linux is among them, whose GRUB menu can be given an
        /// entry for Veda (documentation/INSTALLING.md).
        pub grub: bool,
        /// The room of Veda's home and of its language models (0 if it
        /// has no partition for them).
        pub home: u64,
        pub models: u64,
        /// Whether the home was encrypted: Veda asks for the password each
        /// time it starts.
        pub encrypted: bool,
    }
}

message! {
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Progress {
        pub stage: Stage,
        /// Whether [`installer::cancel`] still stops it, leaving the disk
        /// as it was.
        pub stoppable: bool,
        pub done: u64,
        pub total: u64,
        pub failure: Option<Failure>,
        pub outcome: Option<Outcome>,
    }
}

impl Progress {
    /// No installation was started.
    pub fn idle() -> Progress {
        Progress { stage: Stage::Idle, stoppable: false, done: 0, total: 0, failure: None, outcome: None }
    }
}

protocol! {
    /// The installer.
    pub mod installer = "installer" {
        /// The computer's disks that Veda can be installed on.
        1 => fn disks() -> Result<Vec<Disk>, Failure>;
        /// What the disk would hold after `request`.
        2 => fn preview(request: Request) -> Result<Vec<Part>, Failure>;
        /// Begins `request`, with a home that is encrypted if it is given
        /// a `password`; answers at once. A home that is kept
        /// ([`Mode::Renew`]) is as it was, and takes none.
        3 => fn start(request: Request, password: Option<Password>) -> Result<(), Failure>;
        4 => fn progress() -> Progress;
        /// Stops the installation, if it has not begun to finish
        /// ([`Stage::Finishing`]): the disk is then as it was.
        5 => fn cancel() -> ();
        /// Once Veda is installed: starts the computer again, into it.
        6 => fn restart() -> Result<(), Failure>;
    }
}

#[cfg(test)]
mod tests {
    use alloc::string::ToString;
    use alloc::vec;

    use super::*;

    fn roundtrip<T: Encode + Decode>(v: T) -> T {
        let mut e = Encoder::new();
        v.encode(&mut e);
        let mut d = Decoder::new(&e.bytes, Vec::new());
        let out = T::decode(&mut d).unwrap();
        d.finish().unwrap();
        out
    }

    #[test]
    fn disks_and_progress_travel_whole() {
        let disk = Disk {
            id: "S4EWNX0N".into(),
            model: "Samsung SSD 980".into(),
            size: 500 << 30,
            table: Table::Gpt,
            parts: vec![
                Part {
                    owner: Owner::Firmware,
                    label: "EFI system partition".into(),
                    name: "EFI".into(),
                    start: 1 << 20,
                    size: 100 << 20,
                    new: false,
                },
                Part {
                    owner: Owner::Free,
                    label: "Free space".into(),
                    name: String::new(),
                    start: 101 << 20,
                    size: 40 << 30,
                    new: false,
                },
            ],
            systems: vec!["Windows".into()],
            bitlocker: true,
            beside: Some(Room { least: 7 << 30, most: 40 << 30 }),
            beside_why: String::new(),
            whole: true,
            whole_why: String::new(),
            renew: false,
            renew_why: String::new(),
            token: 0xDEAD_BEEF_0BAD_F00D,
        };
        assert_eq!(roundtrip(disk.clone()), disk);

        let request =
            Request { disk: "S4EWNX0N".into(), mode: Mode::Beside, space: 20 << 30, first: true, token: disk.token };
        assert_eq!(roundtrip(request.clone()), request);

        let progress = Progress {
            stage: Stage::Failed,
            stoppable: true,
            done: 5,
            total: 9,
            failure: Some(Failure::new(InstallError::Disk, "the disk stopped answering")),
            outcome: Some(Outcome {
                systems: vec!["Linux".into()],
                first: false,
                grub: true,
                home: 1,
                models: 0,
                encrypted: true,
            }),
        };
        assert_eq!(roundtrip(progress.clone()), progress);
        assert_eq!(roundtrip(Progress::idle()).stage, Stage::Idle);
    }

    #[test]
    fn failures_say_what_and_why() {
        assert_eq!(
            Failure::new(InstallError::Unsuitable, "it is too small").to_string(),
            "the disk cannot take Veda this way: it is too small"
        );
        assert_eq!(Failure::new(InstallError::Busy, "").to_string(), "an installation is under way already");
    }
}
