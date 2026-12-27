// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! An installation: what is written to the disk, and in which order.
//!
//! The order is what keeps a disk that other systems live on safe when
//! the power goes, the disk fails or the person stops the installation.
//!
//! **Beside what is there** ([`Mode::Beside`]), everything is written
//! where nothing is, and the partition table last:
//!
//! 1. Veda's system partition, a new file system with the kernel and the
//!    system image, into free space; then read back and compared.
//! 2. The first sectors of what will be Veda's home and model partitions
//!    are cleared, so that nothing an older system left in that free
//!    space is taken for a home. An encrypted home is made there
//!    ([`Encrypted`]).
//! 3. A new EFI system partition, where the disk has none, also into free
//!    space.
//! 4. Veda's loader and its configuration, into a directory of Veda's own
//!    on the EFI system partition: the first write to anything another
//!    system uses, and one that adds files and changes none of theirs.
//! 5. The partition table, both copies (`disks::gpt::Table::write`): the
//!    moment Veda's partitions exist. If it fails part way, the table as
//!    it was is written back.
//!
//! Up to step 4 the installation can be stopped, and the disk's
//! partitions and their contents are then what they were. From step 4 it
//! runs to its end.
//!
//! **On the whole disk** ([`Mode::Whole`]) nothing of the disk is kept, so
//! the old table goes first: a disk that loses power part way is an empty
//! disk, not one whose table names partitions that are half overwritten.
//! The new table is again written last.
//!
//! **Anew over a Veda** ([`Mode::Renew`]) writes that Veda's system
//! partition and its loader again, and neither its home, its language
//! models nor the table.
//!
//! A failure says what state it leaves the disk in ([`Failure::detail`]).

use std::fmt::Display;

use disks::gpt::{self, Table};
use disks::layout::{Esp, Guids};
use disks::{Guid, MIB, Sectors, Span};
use proto::installer::{Failure, InstallError, Mode, Outcome, Stage};

use crate::boot::{self, Carried, Names};
use crate::fat::{self, FatError, Item};
use crate::home::Encrypted;
use crate::survey::{self, Needs};

/// What is installed: the files of the system that installs.
#[derive(Debug, Clone, Copy)]
pub struct Payload<'a> {
    /// Veda's UEFI loader.
    pub loader: &'a [u8],
    pub kernel: &'a [u8],
    /// The system image (a `VINITRD` archive).
    pub image: &'a [u8],
}

impl Payload<'_> {
    /// Whether the files are what their names say: an installation of
    /// anything else would not start.
    pub fn check(&self) -> Result<(), Failure> {
        let wrong =
            |what: &str| Err(Failure::new(InstallError::Unavailable, format!("the installer's {what} is damaged")));
        if !self.loader.starts_with(b"MZ") || !boot::is_loader(self.loader) {
            return wrong("copy of Veda's loader");
        }
        if !self.kernel.starts_with(b"\x7FELF") {
            return wrong("copy of Veda's kernel");
        }
        match initrd::Archive::open(self.image) {
            Ok(archive) if archive.bytes().len() == self.image.len() => Ok(()),
            _ => wrong("copy of Veda's system image"),
        }
    }

    /// What installing them needs of a disk.
    pub fn needs(&self, names: &Names) -> Needs {
        let texts = [0u8; 4096];
        let items = [
            Item { path: names.loader, data: self.loader },
            Item { path: names.fallback, data: self.loader },
            Item { path: boot::LOADER_CONFIG, data: &texts },
            Item { path: boot::GRUB_ENTRY, data: &texts },
            Item { path: boot::GRUB_SCRIPT, data: &texts },
            Item { path: boot::README_PATH, data: &texts },
        ];
        Needs { system: (self.kernel.len() + self.image.len()) as u64 + 64 * 1024, esp: fat::needed(&items) }
    }
}

/// What the person asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Order {
    pub mode: Mode,
    /// The room Veda takes of the free space ([`Mode::Beside`]).
    pub space: u64,
    /// Whether Veda starts first.
    pub first: bool,
    /// The token of the survey the person saw.
    pub token: u64,
}

/// Who an installation tells how far it is, and asks whether to go on.
pub trait Watch {
    /// A stage begins, which can be stopped or not.
    fn stage(&mut self, stage: Stage, stoppable: bool);
    /// `done` of `total` bytes are written and read back.
    fn copied(&mut self, done: u64, total: u64);
    /// Whether the person asked to stop.
    fn stop(&self) -> bool;
}

/// What a failure leaves on the disk, said to the person.
const UNCHANGED: &str = "Nothing on the disk was changed.";
const AS_IT_WAS: &str = "The disk's partitions, and everything on them, are as they were.";
const NOT_INSTALLED: &str = "Veda is not installed. The other systems' partitions are untouched; Veda's loader files may be left on the EFI \
     system partition, where they do no harm.";
const UNCHECKED: &str = "The disk may be failing. It keeps two copies of its partition table: a partition tool (gdisk, \
     for one) shows whether they are sound, and repairs one from the other. What the other systems' partitions hold \
     was not changed. Veda may or may not start from this disk.";
const ERASED: &str =
    "The disk was being erased for Veda: it no longer holds what it held, and Veda is not whole on it. Install again.";
const INCOMPLETE: &str = "The Veda on the disk will not start until it is installed again. Your files on it are \
                          untouched.";

/// The bytes cleared at the start and in the middle of a new home or
/// model partition, and at its end: where their formats keep what says a
/// partition is in use (a home's superblocks, the snapshot slots of the
/// format before that, the model store's index).
const CLEARED: u64 = MIB;
const CLEARED_LAST: u64 = 4096;

struct Job<'a, D: Sectors> {
    disk: &'a mut D,
    payload: &'a Payload<'a>,
    carried: &'a Carried,
    names: &'a Names,
    /// What the home is made with, if it is to be encrypted.
    encrypted: Option<&'a Encrypted>,
    watch: &'a mut dyn Watch,
    first: bool,
    /// This installation's number, for the loader.
    installation: u64,
    /// What a failure now leaves on the disk.
    state: &'static str,
    stoppable: bool,
}

/// Where an installation's partitions are.
struct Places {
    esp: Span,
    system: (Span, Guid),
    home: (Span, Guid),
    models: Option<(Span, Guid)>,
}

impl<D: Sectors> Job<'_, D> {
    fn failure(&self, error: InstallError, what: impl Display) -> Failure {
        Failure::new(error, format!("{what}. {}", self.state))
    }

    fn fat(&self, e: FatError) -> Failure {
        match e {
            FatError::Stopped => Failure::new(InstallError::Cancelled, self.state),
            FatError::Disk(_) => self.failure(InstallError::Disk, sentence(&e)),
            FatError::Full { .. } | FatError::Faulty(_) => self.failure(InstallError::Unsuitable, sentence(&e)),
            FatError::NotFat(_) | FatError::Differs(_) => self.failure(InstallError::Verify, sentence(&e)),
        }
    }

    fn disk_failed(&self, e: impl Display) -> Failure {
        self.failure(InstallError::Disk, sentence(&e))
    }

    /// Stops here if the person asked to and it still can.
    fn stopped(&self) -> Result<(), Failure> {
        if self.stoppable && self.watch.stop() {
            return Err(Failure::new(InstallError::Cancelled, self.state));
        }
        Ok(())
    }

    fn stage(&mut self, stage: Stage) {
        self.watch.stage(stage, self.stoppable);
    }

    /// Makes Veda's system partition in `span`, with `config` as its boot
    /// configuration, and reads it back.
    fn system(&mut self, span: Span, config: &str, id: u32) -> Result<(), Failure> {
        let items = [
            Item { path: boot::KERNEL, data: self.payload.kernel },
            Item { path: boot::IMAGE, data: self.payload.image },
            Item { path: boot::BOOT_CONFIG, data: config.as_bytes() },
        ];
        let bytes: u64 = items.iter().map(|i| i.data.len() as u64).sum();
        let stoppable = self.stoppable;
        self.stage(Stage::Copying);
        let made = {
            let watch = &mut *self.watch;
            fat::make(self.disk, span, "VEDA", id, &items, &mut |done| {
                watch.copied(done, 2 * bytes);
                !(stoppable && watch.stop())
            })
        };
        made.map_err(|e| self.fat(e))?;
        self.stage(Stage::Checking);
        let checked = {
            let watch = &mut *self.watch;
            fat::check(self.disk, span, &items, &mut |done| {
                watch.copied(bytes + done, 2 * bytes);
                !(stoppable && watch.stop())
            })
        };
        checked.map_err(|e| self.fat(e))
    }

    /// Writes zeros to `bytes` bytes from sector `first` on.
    fn zero(&mut self, first: u64, bytes: u64) -> Result<(), Failure> {
        let sector = u64::from(self.disk.sector_size());
        let zeros = vec![0u8; 32 * 1024];
        let mut lba = first;
        let end = first + bytes / sector;
        while lba < end {
            let count = (end - lba).min(zeros.len() as u64 / sector);
            self.disk.write(lba, &zeros[..(count * sector) as usize]).map_err(|e| self.disk_failed(e))?;
            lba += count;
        }
        Ok(())
    }

    /// Clears what would say the partition in `span` is in use.
    fn clear(&mut self, span: Span) -> Result<(), Failure> {
        let sector = u64::from(self.disk.sector_size());
        let cleared = CLEARED.min(span.sectors() * sector);
        self.zero(span.first, cleared)?;
        let middle = span.first + span.sectors() / 2;
        let after = (span.last + 1 - middle) * sector;
        self.zero(middle, cleared.min(after))?;
        self.zero(span.last + 1 - CLEARED_LAST / sector, CLEARED_LAST)?;
        self.disk.flush().map_err(|e| self.disk_failed(e))
    }

    /// Makes the partition in `span` a new home's: one that is encrypted, or
    /// one that Veda finds empty.
    fn home(&mut self, span: Span) -> Result<(), Failure> {
        self.clear(span)?;
        match self.encrypted.map_or(Ok(true), |home| home.make(self.disk, span)) {
            Ok(true) => Ok(()),
            Ok(false) => Err(self.failure(InstallError::Verify, "Veda's home does not read back as it was written")),
            Err(e) => Err(self.disk_failed(e)),
        }
    }

    /// Puts Veda's loader and what it reads on the EFI system partition
    /// in `span`, for the system partition `system`, and reads them back.
    fn loader(&mut self, span: Span, system: &Guid) -> Result<(), Failure> {
        let id = fat::id(self.disk, span).map_err(|e| self.fat(e))?;
        // Where firmware looks when it knows no entry: Veda's loader, if
        // no system has put its own there. A loader of Veda's that an
        // earlier installation put there is not left behind the new one.
        let fallback = match fat::holds(self.disk, span, self.names.fallback).map_err(|e| self.fat(e))? {
            false => true,
            true => fat::read(self.disk, span, self.names.fallback, boot::MOST_LOADER)
                .map_err(|e| self.fat(e))?
                .is_some_and(|there| boot::is_loader(&there)),
        };
        let config = boot::loader_config(system, self.first, self.installation);
        let entry = boot::grub_entry(self.names, id);
        let mut items = vec![
            Item { path: self.names.loader, data: self.payload.loader },
            Item { path: boot::GRUB_ENTRY, data: entry.as_bytes() },
            Item { path: boot::GRUB_SCRIPT, data: boot::grub_script().as_bytes() },
            Item { path: boot::README_PATH, data: boot::README.as_bytes() },
            // Last: the file that says Veda is here.
            Item { path: boot::LOADER_CONFIG, data: config.as_bytes() },
        ];
        if fallback {
            items.insert(1, Item { path: self.names.fallback, data: self.payload.loader });
        }
        fat::add(self.disk, span, &items, &mut |_| true).map_err(|e| self.fat(e))?;
        fat::check(self.disk, span, &items, &mut |_| true).map_err(|e| self.fat(e))
    }

    /// Writes the table `after`, in place of `before` (of nothing, on a
    /// disk taken whole), and reads it back.
    fn commit(&mut self, before: Option<&Table>, after: &Table) -> Result<(), Failure> {
        if before.is_none() {
            let mbr = gpt::protective_mbr(self.disk.sector_size(), self.disk.sectors());
            self.disk.write(0, &mbr).map_err(|e| self.disk_failed(e))?;
        }
        if let Err(e) = after.write(self.disk) {
            // The write left one copy of the table whole, the old or the
            // new by how far it got: the old table is put back from
            // there, the copy that is not whole first (`Table::put_back`),
            // so that one is whole however that goes.
            return Err(match before {
                None => self.disk_failed(e),
                Some(before) if before.put_back(self.disk).is_ok() => Failure::new(
                    InstallError::Disk,
                    format!("{}. The partition table was put back as it was. {NOT_INSTALLED}", sentence(&e)),
                ),
                Some(_) => Failure::new(
                    InstallError::Disk,
                    format!(
                        "{}, and the partition table could not be put back either. The disk keeps two copies of \
                         its table, of which one is whole: a partition tool (gdisk, for one) repairs the other from \
                         it. What the other systems' partitions hold was not changed.",
                        sentence(&e)
                    ),
                ),
            });
        }
        // Both copies, the same and as they were written.
        match Table::open_to_change(self.disk) {
            Ok(now)
                if now.stale().is_none()
                    && now.partitions() == after.partitions()
                    && now.disk_guid() == after.disk_guid() =>
            {
                Ok(())
            }
            Ok(_) | Err(_) => {
                // The disk took the new table and does not give it back:
                // what it has now is not known, and is not said to be.
                if before.is_some() {
                    self.state = UNCHECKED;
                }
                Err(self.failure(InstallError::Verify, "The partition table does not read back as it was written"))
            }
        }
    }

    /// Veda's system partition, with the boot configuration that names
    /// the installation's other partitions.
    fn files(&mut self, places: &Places, random: &mut dyn FnMut(&mut [u8])) -> Result<(), Failure> {
        let config = boot::boot_config(self.carried, &places.home.1, places.models.as_ref().map(|m| &m.1));
        self.system(places.system.0, &config, number(random))
    }
}

/// `e` as the start of a sentence.
fn sentence(e: &impl Display) -> String {
    let text = e.to_string();
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => text,
    }
}

fn guid(random: &mut dyn FnMut(&mut [u8])) -> Guid {
    let mut bytes = [0u8; 16];
    random(&mut bytes);
    Guid::random(bytes)
}

fn number(random: &mut dyn FnMut(&mut [u8])) -> u32 {
    let mut bytes = [0u8; 4];
    random(&mut bytes);
    u32::from_le_bytes(bytes)
}

/// Installs `payload` on `disk` as `order` says, with a new home that is
/// `encrypted` or is not. `random` fills what it is given with random
/// bytes, for the GUIDs of the partitions made.
pub fn install<D: Sectors>(
    disk: &mut D,
    order: &Order,
    payload: &Payload,
    carried: &Carried,
    names: &Names,
    encrypted: Option<&Encrypted>,
    random: &mut dyn FnMut(&mut [u8]),
    watch: &mut dyn Watch,
) -> Result<Outcome, Failure> {
    watch.stage(Stage::Preparing, true);
    payload.check()?;
    let needs = payload.needs(names);
    let survey = survey::survey(disk, &needs);
    let (seen, before, present) = (&survey.disk, &survey.table, &survey.present);
    if seen.token != order.token {
        return Err(Failure::new(InstallError::Changed, UNCHANGED));
    }
    if order.mode == Mode::Renew && encrypted.is_some() {
        let why = "A home that is kept stays as it is, encrypted or not";
        return Err(Failure::new(InstallError::Unsuitable, format!("{why}. {UNCHANGED}")));
    }
    let guids = Guids { esp: guid(random), system: guid(random), home: guid(random), models: guid(random) };
    let (after, plan) = survey::planned(&survey, order.mode, order.space, &needs, &guids, guid(random))?;
    let sector = u64::from(disk.sector_size());

    let installation = u64::from(number(random)) << 32 | u64::from(number(random));

    let mut job = Job {
        disk,
        payload,
        carried,
        names,
        encrypted,
        watch,
        first: order.first,
        installation,
        state: UNCHANGED,
        stoppable: true,
    };
    let places = match (order.mode, &plan, before, present) {
        (Mode::Beside | Mode::Whole, Some(plan), _, _) => {
            let esp = match plan.esp {
                Esp::New(span) => Some(span),
                Esp::Existing(index) => before.as_ref().and_then(|t| t.partition(index)).map(|p| p.span),
            };
            let Some(esp) = esp else {
                return Err(job.failure(InstallError::Changed, "The disk's EFI system partition is gone"));
            };
            Places {
                esp,
                system: (plan.system, guids.system),
                home: (plan.home, guids.home),
                models: plan.models.map(|span| (span, guids.models)),
            }
        }
        (Mode::Renew, None, Some(table), Some(present)) => {
            let at = |index: usize| table.partition(index).map(|p| (p.span, p.guid));
            match (present.esp.and_then(at), at(present.system), at(present.home)) {
                (Some(esp), Some(system), Some(home)) => {
                    Places { esp: esp.0, system, home, models: present.models.and_then(at) }
                }
                _ => return Err(job.failure(InstallError::Changed, "The Veda on the disk is gone")),
            }
        }
        _ => return Err(job.failure(InstallError::Unsuitable, "The disk cannot take Veda this way")),
    };
    job.stopped()?;

    match order.mode {
        Mode::Beside => {
            job.state = AS_IT_WAS;
            job.files(&places, random)?;
            job.home(places.home.0)?;
            if let Some((models, _)) = places.models {
                job.clear(models)?;
            }
            if matches!(plan.map(|p| p.esp), Some(Esp::New(_))) {
                fat::make(job.disk, places.esp, "EFI", number(random), &[], &mut |_| true).map_err(|e| job.fat(e))?;
            }
            job.stopped()?;
            job.stoppable = false;
            job.state = NOT_INSTALLED;
            job.stage(Stage::Finishing);
            job.loader(places.esp, &places.system.1)?;
            job.commit(before.as_ref(), &after)?;
        }
        Mode::Whole => {
            job.stoppable = false;
            job.state = ERASED;
            job.stage(Stage::Copying);
            // What says how the disk is divided, at both its ends.
            let last = job.disk.sectors() - MIB / sector;
            job.zero(0, MIB)?;
            job.zero(last, MIB)?;
            job.disk.flush().map_err(|e| job.disk_failed(e))?;
            job.files(&places, random)?;
            job.home(places.home.0)?;
            if let Some((models, _)) = places.models {
                job.clear(models)?;
            }
            fat::make(job.disk, places.esp, "EFI", number(random), &[], &mut |_| true).map_err(|e| job.fat(e))?;
            job.stage(Stage::Finishing);
            job.loader(places.esp, &places.system.1)?;
            job.commit(None, &after)?;
        }
        Mode::Renew => {
            job.stoppable = false;
            job.state = INCOMPLETE;
            job.files(&places, random)?;
            job.stage(Stage::Finishing);
            job.loader(places.esp, &places.system.1)?;
        }
    }

    let systems = if order.mode == Mode::Whole { Vec::new() } else { seen.systems.clone() };
    Ok(Outcome {
        grub: systems.iter().any(|s| s == "Linux"),
        systems,
        first: order.first,
        home: places.home.0.sectors() * sector,
        models: places.models.map_or(0, |(span, _)| span.sectors() * sector),
        encrypted: encrypted.is_some(),
    })
}

#[cfg(test)]
#[path = "../../../../verification/unit/services/installer/install/tests.rs"]
mod tests;
