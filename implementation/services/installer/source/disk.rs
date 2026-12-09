// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The computer's disks, as their drivers serve them whole
//! (`proto::block`): what the installer reads and writes.

use disks::{DiskError, Sectors};
use ipc::Bytes;
use proto::block::{self as blk, BlockError, BlockInfo, block};

/// How long a disk's driver may take to answer: a disk that makes a
/// gigabyte durable takes its time.
const TIMEOUT_NS: u64 = 120_000_000_000;

/// The services of the computer's whole disks, each with the id a
/// request names it by: `block/<id>` but the partitions of an installed
/// Veda, which are served beside them.
pub fn names() -> Vec<(String, String)> {
    let all = proto::with_registry(|r| r.list()).ok().and_then(Result::ok).unwrap_or_default();
    let partitions = blk::service_name("gpt-");
    let mut disks: Vec<(String, String)> = all
        .into_iter()
        .filter(|name| !name.starts_with(&partitions))
        .filter_map(|name| Some((name.strip_prefix("block/")?.to_string(), name.clone())))
        .collect();
    disks.sort();
    disks
}

/// A disk, through its driver.
pub struct BlockDisk {
    client: block::Client,
    pub info: BlockInfo,
}

impl BlockDisk {
    /// Connects to the disk served as `service`; `None` if it is gone, or
    /// is no disk to install on (read-only, or of sectors that are not
    /// sectors).
    pub fn connect(service: &str) -> Option<BlockDisk> {
        let client = block::Client::new(proto::connect(service).ok()?);
        client.set_timeout(TIMEOUT_NS);
        let info = client.info().ok()?;
        let usable =
            !info.read_only && info.sectors > 0 && info.sector_size >= 512 && info.sector_size.is_power_of_two();
        usable.then_some(BlockDisk { client, info })
    }

    /// The sectors of one request.
    fn most(&self) -> usize {
        (blk::MAX_TRANSFER / self.info.sector_size).max(1) as usize
    }
}

fn failed(e: BlockError) -> DiskError {
    match e {
        BlockError::OutOfRange => DiskError::OutOfRange,
        BlockError::Io | BlockError::ReadOnly | BlockError::Invalid => DiskError::Io,
    }
}

impl Sectors for BlockDisk {
    fn sector_size(&self) -> u32 {
        self.info.sector_size
    }

    fn sectors(&self) -> u64 {
        self.info.sectors
    }

    fn read(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), DiskError> {
        let (size, most) = (self.info.sector_size as usize, self.most());
        for (i, piece) in buf.chunks_mut(most * size).enumerate() {
            let count = (piece.len() / size) as u32;
            let Bytes(data) =
                self.client.read(lba + (i * most) as u64, count).map_err(|_| DiskError::Io)?.map_err(failed)?;
            if data.len() != piece.len() {
                return Err(DiskError::Io);
            }
            piece.copy_from_slice(&data);
        }
        Ok(())
    }

    fn write(&mut self, lba: u64, data: &[u8]) -> Result<(), DiskError> {
        let (size, most) = (self.info.sector_size as usize, self.most());
        for (i, piece) in data.chunks(most * size).enumerate() {
            self.client
                .write(lba + (i * most) as u64, Bytes(piece.to_vec()))
                .map_err(|_| DiskError::Io)?
                .map_err(failed)?;
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), DiskError> {
        self.client.flush().map_err(|_| DiskError::Io)?.map_err(failed)
    }
}
