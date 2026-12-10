// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Persistence of the user's home directory on the home disk.
//!
//! The home disk is the home partition of an installed Veda, which its
//! boot configuration names (`home=`, documentation/INSTALLING.md), or
//! else the disk with the serial number `proto::block::HOME_DISK`, which a
//! development machine gives Veda whole. It holds snapshots of `/home` in
//! two slots ([`filesystem::slots`], which says how they are written and
//! read back, and when a disk is left as it is); this is the disk they are
//! on. Every request to the disk has a deadline, so that a disk that stops
//! answering fails the save rather than stops the VFS.

use alloc::vec::Vec;

use ipc::Bytes;
use proto::block::{self as blk, block};
use proto::fs::FsError;
use runtime::println;

use filesystem::slots::{self, Disk, Slots};

/// How long to wait for the home disk's driver at boot.
const ATTACH_TIMEOUT_NS: u64 = 3_000_000_000;
/// How long the disk may take over one request (at most `MAX_TRANSFER`
/// bytes, or a flush), even under emulation: a disk that takes longer has
/// failed, and the VFS, which waits for it, must go on serving files.
const DISK_TIMEOUT_NS: u64 = 30_000_000_000;

/// The home disk, as its driver serves it.
pub struct HomeDisk(block::Client);

/// The home disk's slots.
pub type Store = Slots<HomeDisk>;

fn io(e: impl core::fmt::Display) -> FsError {
    println!("home disk: {}", e);
    FsError::Io
}

impl Disk for HomeDisk {
    fn read(&self, lba: u64, count: usize) -> Result<Vec<u8>, FsError> {
        let Bytes(data) = self.0.read(lba, count as u32).map_err(io)?.map_err(io)?;
        Ok(data)
    }

    fn write(&self, lba: u64, data: Vec<u8>) -> Result<(), FsError> {
        self.0.write(lba, Bytes(data)).map_err(io)?.map_err(io)
    }

    fn flush(&self) -> Result<(), FsError> {
        self.0.flush().map_err(io)?.map_err(io)
    }
}

/// Connects to the home disk (the service `partition`, if an installation
/// named its home partition), waiting a few seconds for its driver.
/// Returns `None` if there is no usable home disk.
pub fn connect(partition: Option<&str>) -> Option<Store> {
    let name = partition.map_or_else(|| blk::service_name(blk::HOME_DISK), alloc::string::String::from);
    let start = runtime::time::now_ns();
    loop {
        let names = proto::with_registry(|r| r.list()).ok().and_then(|r| r.ok()).unwrap_or_default();
        if names.contains(&name) {
            break;
        }
        if runtime::time::now_ns() - start > ATTACH_TIMEOUT_NS {
            return None;
        }
        runtime::time::sleep(runtime::time::Duration::from_millis(20));
    }
    let disk = block::Client::new(proto::connect(&name).ok()?);
    disk.set_timeout(DISK_TIMEOUT_NS);
    let info = disk.info().ok()?;
    if info.read_only || info.sector_size != slots::SECTOR as u32 || info.sectors < slots::MIN_SECTORS {
        println!(
            "home disk unusable ({} sectors of {} bytes{})",
            info.sectors,
            info.sector_size,
            if info.read_only { ", read-only" } else { "" }
        );
        return None;
    }
    Some(Slots::new(HomeDisk(disk), info.sectors))
}
