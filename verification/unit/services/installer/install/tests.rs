// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

use disks::gpt::Mbr;
use disks::kinds::{self, Kind};
use disks::layout;
use disks::memory::Sparse;
use disks::{GIB, Guid};
use proto::installer::Table as Divided;

use encryption::{KEY, Locks};
use filesystem::home::{BLOCK, Home};

use super::*;
use crate::fat::Item;
use crate::fat::tests::read_theirs;
use crate::home::Partition;
use crate::survey::survey;
use crate::survey::tests::{LINUX, disk_with, mark, windows_pc};

/// A system to install: small, so that a test may cut the power at every
/// write of its installation.
struct System {
    loader: Vec<u8>,
    kernel: Vec<u8>,
    image: Vec<u8>,
}

fn bytes(n: usize, seed: u32) -> Vec<u8> {
    let mut x = seed | 1;
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as u8
        })
        .collect()
}

impl System {
    fn new(seed: u32) -> System {
        let mut loader = bytes(150_000, seed);
        loader[..2].copy_from_slice(b"MZ");
        loader[4096..4096 + boot::LOADER_MARK.len()].copy_from_slice(boot::LOADER_MARK);
        let mut kernel = bytes(400_000, seed + 1);
        kernel[..4].copy_from_slice(b"\x7FELF");
        let mut archive = initrd::builder::Builder::new();
        archive.add("bin/init", bytes(1_500_000, seed + 2));
        archive.add("bin/shell", bytes(700_000, seed + 3));
        System { loader, kernel, image: archive.build() }
    }

    fn payload(&self) -> Payload<'_> {
        Payload { loader: &self.loader, kernel: &self.kernel, image: &self.image }
    }
}

/// Watches an installation: what it was told, and when to say stop.
#[derive(Default)]
struct Seen {
    stages: Vec<(Stage, bool)>,
    copied: Vec<(u64, u64)>,
    /// Says stop once this many bytes are copied.
    stop_at: Option<u64>,
}

impl Watch for Seen {
    fn stage(&mut self, stage: Stage, stoppable: bool) {
        self.stages.push((stage, stoppable));
    }

    fn copied(&mut self, done: u64, total: u64) {
        self.copied.push((done, total));
    }

    fn stop(&self) -> bool {
        self.stop_at.is_some_and(|at| self.copied.last().map_or(0, |c| c.0) >= at)
    }
}

/// Random bytes that are the same every time, and never repeat.
fn random() -> impl FnMut(&mut [u8]) {
    let mut n = 0u8;
    move |buf: &mut [u8]| {
        n += 1;
        for (i, b) in buf.iter_mut().enumerate() {
            *b = n.wrapping_mul(37).wrapping_add(i as u8);
        }
    }
}

fn run(disk: &mut Sparse, system: &System, mode: Mode, space: u64, seen: &mut Seen) -> Result<Outcome, Failure> {
    run_with(disk, system, mode, space, None, seen)
}

/// The same, with a home that is `encrypted`.
fn run_with(
    disk: &mut Sparse,
    system: &System,
    mode: Mode,
    space: u64,
    encrypted: Option<&Encrypted>,
    seen: &mut Seen,
) -> Result<Outcome, Failure> {
    let payload = system.payload();
    let token = survey(disk, &payload.needs(&Names::AMD64)).disk.token;
    let order = Order { mode, space, first: true, token };
    let carried = Carried { resolution: Some((1920, 1080)), words: Vec::new() };
    install(disk, &order, &payload, &carried, &Names::AMD64, encrypted, &mut random(), seen)
}

fn read_file(disk: &mut Sparse, span: Span, path: &str) -> Option<Vec<u8>> {
    read_theirs(disk, span, path)
}

fn text(disk: &mut Sparse, span: Span, path: &str) -> String {
    String::from_utf8(read_file(disk, span, path).unwrap_or_else(|| panic!("{path} is there"))).unwrap()
}

/// Checks that `disk` holds a whole Veda of `system`: its partitions, the
/// files on them, and that each file names the others rightly. Gives the
/// spans of the EFI system partition and of Veda's three.
fn whole_veda(disk: &mut Sparse, system: &System) -> (Span, Span, Span, Option<Span>) {
    let table = Table::open_to_change(disk).expect("the table is whole");
    assert_eq!(Mbr::read(disk).unwrap(), Mbr::Protective);
    let present = layout::present(&table).expect("Veda's partitions are there");
    let at = |index: usize| table.partition(index).unwrap();
    let (esp, sys, home) = (at(present.esp.unwrap()), at(present.system), at(present.home));
    let models = present.models.map(at);
    assert_eq!((sys.name.as_str(), home.name.as_str()), ("Veda", "Veda home"));

    // The system partition: the kernel and the image, byte for byte, and
    // a boot configuration that names this installation's partitions.
    let items =
        [Item { path: "VEDA/KERNEL.ELF", data: &system.kernel }, Item { path: "VEDA/INITRD.IMG", data: &system.image }];
    fat::check(disk, sys.span, &items, &mut |_| true).unwrap();
    let config = text(disk, sys.span, "VEDA/BOOT.CFG");
    let mut cmdline = format!("cmdline=home={}", home.guid);
    if let Some(models) = &models {
        cmdline += &format!(" models.disk={}", models.guid);
    }
    assert_eq!(
        config,
        format!("# Veda boot configuration (read by the UEFI loader)\nresolution=1920x1080\n{cmdline}\n")
    );

    // The EFI system partition: the loader, and where it finds the system.
    let loader = [Item { path: "EFI/veda/vedax64.efi", data: &system.loader }];
    fat::check(disk, esp.span, &loader, &mut |_| true).unwrap();
    let loader_config = text(disk, esp.span, "EFI/veda/LOADER.CFG");
    assert!(loader_config.contains(&format!("\nsystem={}\n", sys.guid)), "{loader_config}");
    assert!(loader_config.contains("\norder=first\n"));
    let entry = text(disk, esp.span, "EFI/veda/grub.cfg");
    let id = fat::id(disk, esp.span).unwrap();
    assert_eq!(entry, boot::grub_entry(&Names::AMD64, id));
    assert_eq!(text(disk, esp.span, "EFI/veda/add-to-grub.sh"), boot::grub_script());
    assert!(fat::holds(disk, esp.span, "EFI/BOOT/BOOTX64.EFI").unwrap());

    // A home and a model store that are new: nothing where theirs begin,
    // nor where a home has its second superblock.
    let mut head = vec![0xFFu8; 64 * 512];
    for span in [Some(home.span), models.as_ref().map(|m| m.span)].into_iter().flatten() {
        disk.read(span.first, &mut head).unwrap();
        assert!(head.iter().all(|&b| b == 0));
        disk.read(span.first + span.sectors() / 2, &mut head).unwrap();
        assert!(head.iter().all(|&b| b == 0));
        disk.read(span.last + 1 - 8, &mut head[..4096]).unwrap();
        assert!(head[..4096].iter().all(|&b| b == 0));
    }
    (esp.span, sys.span, home.span, models.map(|m| m.span))
}

/// The sectors a partition table is kept in: the first 34 and the last 33.
fn table_sectors(disk: &Sparse) -> [Span; 2] {
    [Span { first: 0, last: 33 }, Span { first: disk.sectors() - 33, last: disk.sectors() - 1 }]
}

fn within(span: &Span, allowed: &[Span]) -> bool {
    allowed.iter().any(|a| span.first >= a.first && span.last <= a.last)
}

#[test]
fn veda_goes_beside_windows_and_touches_nothing_of_it() {
    let system = System::new(1);
    let mut disk = windows_pc(256, 60);
    // Something of Windows' in each of its partitions, to find again.
    for mib in [117, 5000, 150_000, 256 * 1024 - 700 + 3] {
        disk.write(mib * 2048 + 64, &bytes(4096, mib as u32)).unwrap();
    }
    let mut before = disk.clone();
    let old = Table::open_to_change(&mut disk).unwrap();
    disk.forget();

    let mut seen = Seen::default();
    let outcome = run(&mut disk, &system, Mode::Beside, 40 * GIB, &mut seen).unwrap();
    assert_eq!(outcome.systems, ["Windows"]);
    assert!(outcome.first && !outcome.grub);
    assert_eq!((outcome.home, outcome.models), (57 * GIB / 2, 19 * GIB / 2));

    let (esp, sys, home, models) = whole_veda(&mut disk, &system);
    let models = models.expect("room enough for the language models");

    // Windows' partitions are in the table as they were, each with its
    // GUID, and Veda's follow in what was free.
    let now = Table::open_to_change(&mut disk).unwrap();
    assert_eq!(now.disk_guid(), old.disk_guid());
    assert_eq!(now.partitions()[..4], old.partitions()[..]);
    assert_eq!(now.partitions().len(), 7);
    let free = old.free(2048)[0];
    assert_eq!(sys.first, free.first);
    assert!(models.last <= free.last);

    // Not a sector was written but Veda's own, the EFI system partition
    // and the table; the table's first sector, the MBR, not at all. (What
    // is written at the home's end goes on in the models' beginning.)
    assert_eq!(models.first, home.last + 1);
    let mut allowed = vec![esp, sys, Span { first: home.first, last: models.last }];
    allowed.extend(table_sectors(&disk));
    let written = disk.written();
    assert!(written.iter().all(|w| within(w, &allowed)), "{written:?}");
    assert!(written.iter().all(|w| w.first != 0));
    // And every sector of Windows' own is what it was.
    for p in &old.partitions()[1..] {
        assert!(disk.same(&mut before, p.span), "{} changed", p.name);
    }
    // Its loader is where it was, and still the firmware's fallback.
    let theirs = vec![0x4D; 1_800_000];
    let kept = [
        Item { path: "EFI/Microsoft/Boot/bootmgfw.efi", data: &theirs },
        Item { path: "EFI/Boot/bootx64.efi", data: &theirs },
    ];
    fat::check(&mut disk, esp, &kept, &mut |_| true).unwrap();

    // The person was told how it went: stoppable until it finished up.
    let stages: Vec<Stage> = seen.stages.iter().map(|s| s.0).collect();
    assert_eq!(stages, [Stage::Preparing, Stage::Copying, Stage::Checking, Stage::Finishing]);
    assert!(seen.stages[..3].iter().all(|s| s.1) && !seen.stages[3].1);
    assert!(seen.copied.is_sorted());
    let (done, total) = *seen.copied.last().unwrap();
    assert_eq!(done, total);

    // The disk now holds a Veda: no second one goes beside it.
    let again = survey(&mut disk, &system.payload().needs(&Names::AMD64));
    assert!(again.disk.beside.is_none() && again.disk.renew);
    assert!(again.disk.beside_why.starts_with("Veda is on this disk already."));
}

#[test]
fn veda_goes_beside_linux_and_makes_what_is_missing() {
    // A Linux with GRUB, whose EFI system partition has no fallback
    // loader, and little room: Veda takes all of it, without a partition
    // for language models.
    let system = System::new(2);
    let linux = Guid::parse(LINUX).unwrap();
    let mut disk =
        disk_with(64, &[(kinds::EFI_SYSTEM, "EFI System Partition", 1, 512), (linux, "root", 513, 56 * 1024)]);
    let esp = Span { first: 2048, last: 513 * 2048 - 1 };
    let grub = bytes(2_500_000, 9);
    let theirs = [Item { path: "EFI/debian/grubx64.efi", data: &grub }];
    fat::make(&mut disk, esp, "ESP", 0x0BAD_CAFE, &theirs, &mut |_| true).unwrap();
    mark(&mut disk, 513, 1080, &[0x53, 0xEF]);

    let outcome = run(&mut disk, &system, Mode::Beside, u64::MAX, &mut Seen::default()).unwrap();
    assert_eq!(outcome.systems, ["Linux"]);
    assert!(outcome.grub, "a Linux is there, whose GRUB can be given an entry");
    assert_eq!(outcome.models, 0);
    let (esp_now, _, _, models) = whole_veda(&mut disk, &system);
    assert_eq!(esp_now, esp);
    assert!(models.is_none());
    fat::check(&mut disk, esp, &theirs, &mut |_| true).unwrap();
    // The fallback path was no one's: it is Veda's loader now.
    let fallback = [Item { path: "EFI/BOOT/BOOTX64.EFI", data: &system.loader }];
    fat::check(&mut disk, esp, &fallback, &mut |_| true).unwrap();
    // GRUB is told the partition by the number its file system had.
    assert!(text(&mut disk, esp, "EFI/veda/grub.cfg").contains("--fs-uuid --set=root 0BAD-CAFE\n"));

    // A disk with partitions and no EFI system partition gets one, in the
    // free space with the rest.
    let mut disk = disk_with(64, &[(linux, "data", 1, 20 * 1024)]);
    let mut before = disk.clone();
    run(&mut disk, &system, Mode::Beside, u64::MAX, &mut Seen::default()).unwrap();
    let (esp, sys, ..) = whole_veda(&mut disk, &system);
    assert_eq!(esp.first, 20 * 1024 * 2048 + 2048);
    assert_eq!(esp.sectors(), GIB / 512);
    assert_eq!(sys.first, esp.last + 1);
    assert!(disk.same(&mut before, Span { first: 2048, last: 20 * 1024 * 2048 + 2047 }));
}

#[test]
fn veda_takes_a_whole_disk() {
    let system = System::new(3);
    let mut disk = windows_pc(256, 0);
    let mut seen = Seen::default();
    let outcome = run(&mut disk, &system, Mode::Whole, 0, &mut seen).unwrap();
    assert!(outcome.systems.is_empty() && !outcome.grub);
    let (esp, sys, home, models) = whole_veda(&mut disk, &system);
    let table = Table::open_to_change(&mut disk).unwrap();
    assert_eq!(table.partitions().len(), 4, "nothing of what was there is left");
    assert_eq!((esp.first, esp.sectors()), (2048, GIB / 512));
    assert_eq!(sys.first, esp.last + 1);
    let gib = |span: Span| span.sectors() * 512 / GIB;
    assert_eq!((gib(home), models.map(gib)), (189, Some(63)), "a quarter for the models, the rest for the home");
    // The loader is where firmware finds it without being told.
    let fallback = [Item { path: "EFI/BOOT/BOOTX64.EFI", data: &system.loader }];
    fat::check(&mut disk, esp, &fallback, &mut |_| true).unwrap();
    assert!(!fat::holds(&mut disk, esp, "EFI/Microsoft/Boot/bootmgfw.efi").unwrap());
    // It cannot be stopped once it has begun.
    assert!(seen.stages[1..].iter().all(|s| !s.1), "{:?}", seen.stages);

    // An empty disk, and one with the older table, the same way.
    for mut disk in [Sparse::new(512, 32 * GIB / 512), {
        let mut disk = Sparse::new(512, 32 * GIB / 512);
        let mut first = [0u8; 512];
        first[446 + 4] = 0x07;
        first[446 + 8..446 + 12].copy_from_slice(&2048u32.to_le_bytes());
        first[446 + 12..446 + 16].copy_from_slice(&(30 * 2048 * 1024u32).to_le_bytes());
        first[510..].copy_from_slice(&[0x55, 0xAA]);
        disk.write(0, &first).unwrap();
        disk
    }] {
        run(&mut disk, &system, Mode::Whole, 0, &mut Seen::default()).unwrap();
        whole_veda(&mut disk, &system);
        assert_eq!(survey(&mut disk, &system.payload().needs(&Names::AMD64)).disk.table, Divided::Gpt);
    }
}

#[test]
fn a_new_home_begins_with_nothing_of_an_old_one() {
    let system = System::new(10);
    let mut disk = windows_pc(256, 60);
    let (_, _, home, models) = {
        let mut disk = disk.clone();
        run(&mut disk, &system, Mode::Beside, 40 * GIB, &mut Seen::default()).unwrap();
        whole_veda(&mut disk, &system)
    };
    // A Veda was in the same place before, and its partitions were removed:
    // what they held is still there.
    for span in [home, models.unwrap()] {
        for first in [span.first, span.first + span.sectors() / 2, span.last + 1 - 64] {
            disk.write(first, &bytes(64 * 512, 3)).unwrap();
        }
    }
    run(&mut disk, &system, Mode::Beside, 40 * GIB, &mut Seen::default()).unwrap();
    whole_veda(&mut disk, &system);
}

#[test]
fn a_veda_is_installed_anew_and_keeps_its_files() {
    let (old, new) = (System::new(4), System::new(5));
    let mut disk = windows_pc(256, 60);
    run(&mut disk, &old, Mode::Beside, 40 * GIB, &mut Seen::default()).unwrap();
    let (esp, sys, home, models) = whole_veda(&mut disk, &old);
    // The person's files, and a language model.
    disk.write(home.first + 8, &bytes(512 * 100, 77)).unwrap();
    disk.write(models.unwrap().first, &bytes(512 * 64, 78)).unwrap();
    let table = Table::open_to_change(&mut disk).unwrap();
    let mut before = disk.clone();
    disk.forget();

    let mut seen = Seen::default();
    let outcome = run(&mut disk, &new, Mode::Renew, 0, &mut seen).unwrap();
    assert_eq!(outcome.systems, ["Windows"]);
    assert_eq!(outcome.home, 57 * GIB / 2);

    // Only the system partition and the EFI system partition were
    // written: not the table, not the home, not the models.
    let written = disk.written();
    assert!(written.iter().all(|w| within(w, &[esp, sys])), "{written:?}");
    assert_eq!(Table::open_to_change(&mut disk).unwrap(), table);
    assert!(disk.same(&mut before, home) && disk.same(&mut before, models.unwrap()));
    // The new system is there, under the GUIDs the old one had.
    let items =
        [Item { path: "VEDA/KERNEL.ELF", data: &new.kernel }, Item { path: "VEDA/INITRD.IMG", data: &new.image }];
    fat::check(&mut disk, sys, &items, &mut |_| true).unwrap();
    let loader = [Item { path: "EFI/veda/vedax64.efi", data: &new.loader }];
    fat::check(&mut disk, esp, &loader, &mut |_| true).unwrap();
    let home_guid = table.partitions().iter().find(|p| Kind::of(&p.type_guid) == Kind::VedaHome).unwrap().guid;
    assert!(text(&mut disk, sys, "VEDA/BOOT.CFG").contains(&format!("cmdline=home={home_guid} ")));
    // Windows' loader is still the fallback: Veda's did not take it.
    let theirs = vec![0x4D; 1_800_000];
    fat::check(&mut disk, esp, &[Item { path: "EFI/Boot/bootx64.efi", data: &theirs }], &mut |_| true).unwrap();
    assert!(seen.stages[1..].iter().all(|s| !s.1));
}

/// The home of whoever chose a password: the loader finds the lock in both
/// ends of it, the password opens the lock, and the key opens the home.
/// Neither of the two is anywhere on the disk.
#[test]
fn a_password_encrypts_the_home() {
    const PASSWORD: &str = "correct horse battery";
    let system = System::new(1);
    // Others than what the system to install is made of.
    let mut seed = 1000;
    let mut random = |buf: &mut [u8]| {
        seed += 1;
        buf.copy_from_slice(&bytes(buf.len(), seed));
    };
    let encrypted = Encrypted::new(PASSWORD, 1_766_000_000_000_000_000, &mut random).unwrap();
    let mut key = None;
    for (mode, space) in [(Mode::Beside, 40 * GIB), (Mode::Whole, 0)] {
        let mut disk = windows_pc(256, 60);
        disk.forget();
        let outcome = run_with(&mut disk, &system, mode, space, Some(&encrypted), &mut Seen::default()).unwrap();
        assert!(outcome.encrypted);
        let table = Table::open(&mut disk).unwrap();
        let home = table.partitions().iter().find(|p| Kind::of(&p.type_guid) == Kind::VedaHome).unwrap().span;
        // The rest is a Veda like any other.
        let mut without = disk.clone();
        without.write(home.first, &[0; 64 * 512]).unwrap();
        assert_eq!(whole_veda(&mut without, &system).2, home);

        let mut superblock = [0; BLOCK];
        disk.read(home.first, &mut superblock).unwrap();
        let locks = Locks::read(Some(&superblock), None).unwrap();
        let key = key.get_or_insert_with(|| locks.open(PASSWORD).unwrap());
        let partition = Partition::new(&mut disk, home);
        let opened = Home::open_with(&partition, partition.blocks(), Some(key)).unwrap();
        assert!(opened.cover.is_some() && !opened.is_older);

        for span in disk.written() {
            let mut written = vec![0; span.sectors() as usize * 512];
            disk.read(span.first, &mut written).unwrap();
            let has = |secret: &[u8]| written.windows(secret.len()).any(|bytes| bytes == secret);
            let (parts, _) = key.bytes().as_chunks::<{ KEY / 4 }>();
            assert!(!has(PASSWORD.as_bytes()) && !parts.iter().any(|part| has(part)), "{span:?}");
        }
    }
}

/// A home that is kept is not encrypted by installing Veda anew, and who
/// asks for that is told so, before anything is written.
#[test]
fn a_home_that_is_kept_is_not_encrypted() {
    let system = System::new(4);
    let mut disk = windows_pc(64, 0);
    assert!(!run(&mut disk, &system, Mode::Whole, 0, &mut Seen::default()).unwrap().encrypted);
    whole_veda(&mut disk, &system);
    disk.forget();
    let refused = run_with(&mut disk, &system, Mode::Renew, 0, Some(&Encrypted::cheap()), &mut Seen::default());
    let refused = refused.unwrap_err();
    assert_eq!(refused.error, InstallError::Unsuitable);
    assert!(refused.detail.contains("stays as it is"), "{refused}");
    assert!(disk.written().is_empty());
}

#[test]
fn the_loader_firmware_falls_back_on_is_renewed_where_it_is_vedas() {
    let (old, new) = (System::new(11), System::new(12));
    let mut disk = windows_pc(64, 0);
    run(&mut disk, &old, Mode::Whole, 0, &mut Seen::default()).unwrap();
    let (esp, ..) = whole_veda(&mut disk, &old);
    let fallback = |loader| [Item { path: "EFI/BOOT/BOOTX64.EFI", data: loader }];
    fat::check(&mut disk, esp, &fallback(&old.loader), &mut |_| true).unwrap();
    // The disk is Veda's alone: its loader is where firmware looks when
    // it knows no entry, and a newer Veda's takes its place there too.
    run(&mut disk, &new, Mode::Renew, 0, &mut Seen::default()).unwrap();
    whole_veda(&mut disk, &new);
    fat::check(&mut disk, esp, &fallback(&new.loader), &mut |_| true).unwrap();
    // A file there that is not Veda's is left, whatever it is.
    let theirs = bytes(70_000, 13);
    fat::add(&mut disk, esp, &fallback(&theirs), &mut |_| true).unwrap();
    run(&mut disk, &old, Mode::Renew, 0, &mut Seen::default()).unwrap();
    whole_veda(&mut disk, &old);
    fat::check(&mut disk, esp, &fallback(&theirs), &mut |_| true).unwrap();
}

#[test]
fn what_cannot_be_done_is_refused_before_anything_is_written() {
    let system = System::new(6);
    let payload = system.payload();
    let needs = payload.needs(&Names::AMD64);
    let carried = Carried::default();
    let go = |disk: &mut Sparse, order: Order, payload: &Payload| {
        disk.forget();
        let result = install(disk, &order, payload, &carried, &Names::AMD64, None, &mut random(), &mut Seen::default());
        assert!(disk.written().is_empty(), "a refusal writes nothing");
        result.unwrap_err()
    };

    // The disk changed since the person saw it.
    let mut disk = windows_pc(256, 60);
    let token = survey(&mut disk, &needs).disk.token;
    let order = Order { mode: Mode::Beside, space: 40 * GIB, first: true, token: token ^ 1 };
    assert_eq!(go(&mut disk, order, &payload).error, InstallError::Changed);

    // No room beside; no Veda to install anew.
    let mut disk = windows_pc(256, 0);
    let token = survey(&mut disk, &needs).disk.token;
    let refused = go(&mut disk, Order { mode: Mode::Beside, space: 40 * GIB, first: true, token }, &payload);
    assert_eq!(refused.error, InstallError::Unsuitable);
    assert!(refused.detail.contains("Shrink Volume"), "{}", refused.detail);
    let refused = go(&mut disk, Order { mode: Mode::Renew, space: 0, first: true, token }, &payload);
    assert_eq!(refused.error, InstallError::Unsuitable);

    // A disk too small to take whole.
    let mut disk = Sparse::new(512, 4 * GIB / 512);
    let token = survey(&mut disk, &needs).disk.token;
    let refused = go(&mut disk, Order { mode: Mode::Whole, space: 0, first: true, token }, &payload);
    assert_eq!(refused.error, InstallError::Unsuitable);
    assert!(refused.detail.starts_with("The disk is too small for Veda"));

    // An installer whose own files are not what they should be.
    let mut disk = windows_pc(256, 60);
    let token = survey(&mut disk, &needs).disk.token;
    let order = Order { mode: Mode::Whole, space: 0, first: true, token };
    for broken in [
        Payload { loader: b"not a loader", ..payload },
        // Another system's loader: it does not carry Veda's words.
        Payload { loader: &[b"MZ".as_slice(), &[0x90; 4000]].concat(), ..payload },
        Payload { kernel: b"not a kernel", ..payload },
        Payload { image: &system.image[..system.image.len() - 1], ..payload },
        Payload { image: b"VINITRD", ..payload },
    ] {
        assert_eq!(go(&mut disk, order, &broken).error, InstallError::Unavailable);
    }
}

#[test]
fn stopping_leaves_the_disk_as_it_was() {
    let system = System::new(7);
    let mut disk = windows_pc(256, 60);
    let mut before = disk.clone();
    let table = Table::open_to_change(&mut disk).unwrap();
    for stop_at in [0, 1, 1_000_000, 3_000_000, 5_000_000] {
        let mut seen = Seen { stop_at: Some(stop_at), ..Seen::default() };
        let stopped = run(&mut disk, &system, Mode::Beside, 40 * GIB, &mut seen).unwrap_err();
        assert_eq!(stopped.error, InstallError::Cancelled, "{stop_at}");
        assert_eq!(Table::open_to_change(&mut disk).unwrap(), table);
        for p in table.partitions() {
            assert!(disk.same(&mut before, p.span), "{} changed", p.name);
        }
    }
    // And Veda installs on it afterwards as on any other.
    run(&mut disk, &system, Mode::Beside, 40 * GIB, &mut Seen::default()).unwrap();
    whole_veda(&mut disk, &system);

    // A whole disk is not begun if the person stopped in time.
    let mut disk = windows_pc(256, 60);
    disk.forget();
    let mut seen = Seen { stop_at: Some(0), ..Seen::default() };
    let stopped = run(&mut disk, &system, Mode::Whole, 0, &mut seen).unwrap_err();
    assert_eq!(stopped.error, InstallError::Cancelled);
    assert!(disk.written().is_empty());
}

/// The power goes after every number of writes an installation beside
/// Windows makes. Whenever it goes, the disk has a whole partition table:
/// the old one, with everything of Windows as it was, or the new one, with
/// a whole Veda. And an installation begun again then succeeds.
#[test]
fn the_power_may_go_at_any_write() {
    let system = System::new(8);
    let mut fresh = windows_pc(256, 60);
    fresh.write(5000 * 2048, &bytes(8192, 5)).unwrap();
    let old = Table::open_to_change(&mut fresh).unwrap();
    let writes = {
        let mut disk = fresh.clone();
        let start = disk.writes;
        run(&mut disk, &system, Mode::Beside, 40 * GIB, &mut Seen::default()).unwrap();
        disk.writes - start
    };
    assert!(writes > 200, "{writes}");
    let (mut kept, mut installed) = (0, 0);
    // Every write of the last three hundred, where the loader and the
    // table are written, and one in seven of those before.
    let cuts = (0..writes).filter(|w| w % 7 == 0 || w + 300 >= writes);
    for left in cuts {
        let mut disk = fresh.clone();
        disk.writes_left = Some(left);
        let failed = run(&mut disk, &system, Mode::Beside, 40 * GIB, &mut Seen::default()).unwrap_err();
        assert!(matches!(failed.error, InstallError::Disk | InstallError::Verify), "{left}: {failed}");
        disk.writes_left = None;

        // The table is the old one or the new one, to every system and to
        // an installation that comes after: whichever copy the cut left.
        let table = Table::open_to_change(&mut disk).unwrap_or_else(|e| panic!("after {left} writes: {e}"));
        if table.partitions() == old.partitions() {
            kept += 1;
            for p in &old.partitions()[1..] {
                assert!(disk.same(&mut fresh, p.span), "after {left} writes, {} changed", p.name);
            }
            // Windows' loader is whole, whatever of Veda's is beside it.
            let theirs = vec![0x4D; 1_800_000];
            let loaders = [
                Item { path: "EFI/Microsoft/Boot/bootmgfw.efi", data: &theirs },
                Item { path: "EFI/Boot/bootx64.efi", data: &theirs },
            ];
            let esp = old.partitions()[0].span;
            fat::check(&mut disk, esp, &loaders, &mut |_| true).unwrap_or_else(|e| panic!("after {left} writes: {e}"));
            if left % 49 == 0 || left + 40 >= writes {
                run(&mut disk, &system, Mode::Beside, 40 * GIB, &mut Seen::default())
                    .unwrap_or_else(|e| panic!("again after {left} writes: {e}"));
                whole_veda(&mut disk, &system);
            }
        } else {
            installed += 1;
            whole_veda(&mut disk, &system);
        }
    }
    assert!(kept > 100, "{kept}");
    // The table's last write is what installs Veda: a cut after it finds
    // the new table, though the installation could not read it back.
    assert!(installed <= 2, "{installed}");
}

/// A disk that refuses a write of the partition table and takes writes
/// again: the table that was there is put back, whichever of the new
/// one's writes was refused, and Veda is installed at the next try. A
/// disk that refuses the putting back too keeps a whole table all the
/// same, and is told of in words that are true of it.
#[test]
fn a_disk_that_refuses_a_write_of_the_table_gets_its_table_back() {
    let system = System::new(8);
    let mut fresh = windows_pc(256, 60);
    fresh.write(5000 * 2048, &bytes(8192, 5)).unwrap();
    let old = Table::open_to_change(&mut fresh).unwrap();
    let writes = {
        let mut disk = fresh.clone();
        let start = disk.writes;
        run(&mut disk, &system, Mode::Beside, 40 * GIB, &mut Seen::default()).unwrap();
        disk.writes - start
    };
    // The table's writes are an installation's last four: each copy's
    // entries and its header.
    for at in 0..4 {
        for refusals in [1, 2, 3] {
            let when = format!("write {at} of the table refused, and {} after it", refusals - 1);
            let mut disk = fresh.clone();
            (disk.writes_left, disk.refusals) = (Some(writes - 4 + at), Some(refusals));
            let failed = run(&mut disk, &system, Mode::Beside, 40 * GIB, &mut Seen::default()).unwrap_err();
            (disk.writes_left, disk.refusals) = (None, None);
            assert_eq!(failed.error, InstallError::Disk, "{when}: {failed}");

            // A whole table, to every system and to the next installation.
            let found = Table::open(&mut disk).unwrap_or_else(|e| panic!("{when}: {e}")).partitions();
            let table = Table::open_to_change(&mut disk).unwrap_or_else(|e| panic!("{when}: {e}"));
            assert_eq!(table.partitions(), found, "{when}");
            let put_back = failed.detail.contains("was put back as it was");
            assert_eq!(put_back, refusals == 1, "{when}: {failed}");
            if put_back {
                assert_eq!((found.clone(), table.stale()), (old.partitions(), None), "{when}");
            } else {
                assert!(failed.detail.contains("of which one is whole"), "{when}: {failed}");
            }
            // What the other system has is what it had, whichever table
            // names it.
            for p in old.partitions() {
                assert!(found.contains(&p), "{when}: {} is gone from the table", p.name);
            }
            for p in &old.partitions()[1..] {
                assert!(disk.same(&mut fresh, p.span), "{when}: {} changed", p.name);
            }
            if found == old.partitions() {
                run(&mut disk, &system, Mode::Beside, 40 * GIB, &mut Seen::default())
                    .unwrap_or_else(|e| panic!("again, {when}: {e}"));
            }
            whole_veda(&mut disk, &system);
        }
    }
}

/// The same for a whole disk and for a Veda installed anew, of which less
/// is promised: the disk is never left in a state the installer cannot
/// start again from, and a home is never touched.
#[test]
fn a_cut_installation_can_be_begun_again() {
    let system = System::new(9);
    let fresh = windows_pc(64, 0);
    let writes = {
        let mut disk = fresh.clone();
        let start = disk.writes;
        run(&mut disk, &system, Mode::Whole, 0, &mut Seen::default()).unwrap();
        disk.writes - start
    };
    for left in (0..writes).filter(|w| w % 23 == 0 || w + 12 >= writes) {
        let mut disk = fresh.clone();
        disk.writes_left = Some(left);
        let failed = run(&mut disk, &system, Mode::Whole, 0, &mut Seen::default()).unwrap_err();
        assert!(matches!(failed.error, InstallError::Disk | InstallError::Verify), "{left}: {failed}");
        disk.writes_left = None;
        run(&mut disk, &system, Mode::Whole, 0, &mut Seen::default())
            .unwrap_or_else(|e| panic!("again after {left} writes: {e}"));
        whole_veda(&mut disk, &system);
    }

    let mut installed = windows_pc(64, 20);
    run(&mut installed, &system, Mode::Beside, u64::MAX, &mut Seen::default()).unwrap();
    let (_, _, home, _) = whole_veda(&mut installed, &system);
    installed.write(home.first + 8, &bytes(512 * 100, 77)).unwrap();
    let newer = System::new(10);
    let writes = {
        let mut disk = installed.clone();
        let start = disk.writes;
        run(&mut disk, &newer, Mode::Renew, 0, &mut Seen::default()).unwrap();
        disk.writes - start
    };
    for left in (0..writes).filter(|w| w % 23 == 0 || w + 40 >= writes) {
        let mut disk = installed.clone();
        disk.writes_left = Some(left);
        let failed = run(&mut disk, &newer, Mode::Renew, 0, &mut Seen::default()).unwrap_err();
        assert!(matches!(failed.error, InstallError::Disk | InstallError::Verify), "{left}: {failed}");
        disk.writes_left = None;
        assert!(disk.same(&mut installed, home), "the home changed after {left} writes");
        run(&mut disk, &newer, Mode::Renew, 0, &mut Seen::default())
            .unwrap_or_else(|e| panic!("again after {left} writes: {e}"));
        assert!(disk.same(&mut installed, home));
        let loader = [Item { path: "EFI/veda/vedax64.efi", data: &newer.loader }];
        fat::check(&mut disk, Span { first: 2048, last: 101 * 2048 - 1 }, &loader, &mut |_| true).unwrap();
    }
}
