// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Vedas installed on the computer's disks: found, told to the firmware,
//! and started.
//!
//! An installation leaves Veda's loader and `LOADER.CFG` in a directory
//! of Veda's own on the EFI system partition (`bootorder::DIRECTORY`), and
//! the system on a partition of its own. It changes nothing of the
//! firmware's: Veda runs no firmware code once it has started. So the
//! computer is told of an installed Veda here, by whichever loader of
//! Veda's runs next, the USB stick's or the installed one:
//!
//! * [`register`] gives the firmware a boot option for it (`Boot0004`,
//!   "Veda") and puts it first or last among the systems the computer
//!   starts (`BootOrder`), as the person chose when installing. Once for
//!   each installation ([`bootloader::record`]): where the person, or
//!   another system, moves it afterwards is left alone.
//! * [`begin`] and [`fresh`] bring the computer back to the stick's
//!   loader after an installation, so that this happens before the
//!   person takes the stick out; the new Veda then starts at once.
//! * [`start`] is how the stick's loader starts an installed Veda: by that
//!   Veda's own loader, so that a system is only ever started by the
//!   loader that was installed with it.
//! * [`choose`] is the menu of an installed Veda that starts first: Veda,
//!   and the other systems the firmware knows. Another system is started
//!   by the firmware itself, after a restart (`BootNext`), exactly as if
//!   Veda were not there: what a system measures of how it was started,
//!   as Windows with BitLocker does, is as it always was.
//!
//! Everything read here is other systems' and their people's to write;
//! `bootorder` and the loader's library (`library.rs`) read it, tested on the
//! host.

use core::ffi::c_void;
use core::ptr;

use bootloader::{order, record};
use bootorder::option::LoadOption;
use bootorder::variables::attributes::{BOOTSERVICE_ACCESS, NON_VOLATILE, RUNTIME_ACCESS};
use bootorder::{Installed, Names, option, path};

use crate::uefi::{
    BY_PROTOCOL, DEVICE_PATH_PROTOCOL, FILE_MODE_READ, FileProtocol, GLOBAL_VARIABLE, Guid, Handle,
    LOADED_IMAGE_PROTOCOL, LoadedImage, NOT_FOUND, PCI_IO_PROTOCOL, PCI_WIDTH_BYTE, PciIo, RESET_COLD,
    SIMPLE_FILE_SYSTEM_PROTOCOL, SUCCESS, Status, VEDA_VARIABLE, is_error,
};
use crate::{Firmware, menu};

/// The variables of the firmware's that say what the computer starts, and
/// Veda's own two: the installations the firmware was told of, and the
/// installed Vedas there were when an installation began.
const BOOT_ORDER: [u16; 10] = name("BootOrder");
const BOOT_CURRENT: [u16; 12] = name("BootCurrent");
const BOOT_NEXT: [u16; 9] = name("BootNext");
const REGISTERED: [u16; 15] = name("VedaRegistered");
const INSTALLING: [u16; 15] = name("VedaInstalling");

/// What the firmware's own variables are kept as, and Veda's: these the
/// loader alone reads, not a system that runs.
const SYSTEMS: u32 = NON_VOLATILE | BOOTSERVICE_ACCESS | RUNTIME_ACCESS;
const LOADERS: u32 = NON_VOLATILE | BOOTSERVICE_ACCESS;

/// In the list [`begin`] writes, what says it is one: a list of no
/// installed Vedas is not an empty variable, which would be none.
const BEGUN: u64 = u64::from_le_bytes(*b"VedaInst");

/// The most bytes read of a device path, of a boot option, and of the
/// order of them: more than any is, and an end for one that has none.
const MOST_PATH: usize = 4096;
const MOST_OPTION: usize = 2048;
const MOST_ORDER: usize = 1024;

/// The most volumes looked at, installed Vedas found, and other systems
/// in the menu.
const MOST_VOLUMES: usize = 64;
/// The most PCI devices that are looked at for the controllers of disks.
const MOST_DEVICES: usize = 256;
/// PCI's class of mass storage controllers, and of SD cards' hosts among
/// the base system peripherals.
const MASS_STORAGE: u8 = 0x01;
const BASE_PERIPHERAL: u8 = 0x08;
const SD_HOST: u8 = 0x05;
pub const MOST_FOUND: usize = 4;
const MOST_OTHERS: usize = 8;

/// `text` as a variable's name: UTF-16, ended by a NUL.
const fn name<const N: usize>(text: &str) -> [u16; N] {
    let bytes = text.as_bytes();
    assert!(bytes.len() < N);
    let mut out = [0u16; N];
    let mut i = 0;
    while i < bytes.len() {
        out[i] = bytes[i] as u16;
        i += 1;
    }
    out
}

/// A Veda installed on a disk.
#[derive(Clone, Copy)]
pub struct Found {
    /// The EFI system partition its loader is on: the firmware's handle of
    /// it, its node in a device path, and its GUID.
    volume: Handle,
    drive: [u8; path::HARD_DRIVE_SIZE],
    partition: bootorder::Guid,
    /// What its installation left for the loader.
    pub config: Installed,
}

/// The device path at `path`, to its end.
///
/// # Safety
/// `path` is null or a device path of the firmware's.
unsafe fn measured(path: *const u8) -> Option<&'static [u8]> {
    if path.is_null() {
        return None;
    }
    let mut at = 0;
    while at + 4 <= MOST_PATH {
        // SAFETY: a node of the firmware's path, which says its length.
        let (kind, sub, length) = unsafe {
            (*path.add(at), *path.add(at + 1), usize::from(u16::from_le_bytes([*path.add(at + 2), *path.add(at + 3)])))
        };
        if length < 4 {
            return None;
        }
        at += length;
        if kind == 0x7F && sub == 0xFF {
            // SAFETY: the nodes walked, the end node included.
            return (at <= MOST_PATH).then(|| unsafe { core::slice::from_raw_parts(path, at) });
        }
    }
    None
}

impl Firmware {
    /// Reads the variable `name` of `vendor` into `out`: its bytes, `None`
    /// if the firmware has none of the name, or why it could not be read
    /// (it may be larger than `out`).
    fn variable<'a>(
        &self,
        name: &[u16],
        vendor: &Guid,
        out: &'a mut [u8],
    ) -> core::result::Result<Option<&'a [u8]>, Status> {
        if name.last() != Some(&0) {
            return Err(NOT_FOUND);
        }
        // SAFETY: the runtime services are valid during boot.
        let rt = unsafe { &*self.st.runtime_services };
        let (mut attributes, mut size) = (0u32, out.len());
        // SAFETY: a name ended by a NUL, and a buffer of `size` bytes.
        match unsafe { (rt.get_variable)(name.as_ptr(), vendor, &mut attributes, &mut size, out.as_mut_ptr().cast()) } {
            SUCCESS => Ok(out.get(..size)),
            NOT_FOUND => Ok(None),
            failed => Err(failed),
        }
    }

    /// Writes the variable `name` of `vendor`, kept as `attributes` say;
    /// no `data` removes it. Whether the firmware took it.
    fn set_variable(&self, name: &[u16], vendor: &Guid, attributes: u32, data: &[u8]) -> bool {
        if name.last() != Some(&0) {
            return false;
        }
        // SAFETY: the runtime services are valid during boot.
        let rt = unsafe { &*self.st.runtime_services };
        // SAFETY: a name ended by a NUL, and `data.len()` bytes at `data`.
        let status =
            unsafe { (rt.set_variable)(name.as_ptr(), vendor, attributes, data.len(), data.as_ptr().cast::<c_void>()) };
        // One that was not there is removed.
        status == SUCCESS || (data.is_empty() && status == NOT_FOUND)
    }

    /// The handles of everything with the protocol `protocol`, in `out`:
    /// how many.
    pub fn handles(&self, protocol: &Guid, out: &mut [Handle]) -> usize {
        let (mut count, mut handles) = (0usize, ptr::null_mut::<Handle>());
        // SAFETY: the firmware allocates the list of handles.
        let s =
            unsafe { (self.bs.locate_handle_buffer)(BY_PROTOCOL, protocol, ptr::null_mut(), &mut count, &mut handles) };
        if is_error(s) || handles.is_null() {
            return 0;
        }
        let count = count.min(out.len());
        // SAFETY: at least `count` handles at `handles`, which the firmware
        // allocated and no one uses afterwards.
        unsafe {
            out[..count].copy_from_slice(core::slice::from_raw_parts(handles, count));
            (self.bs.free_pool)(handles.cast());
        }
        count
    }

    /// The handles of everything with a file system the firmware reads,
    /// in `out`: how many.
    fn file_systems(&self, out: &mut [Handle; MOST_VOLUMES]) -> usize {
        self.handles(&SIMPLE_FILE_SYSTEM_PROTOCOL, out)
    }

    /// Has the firmware's drivers take the computer's disks, so that
    /// their partitions and file systems are there to be read. Firmware
    /// that starts a computer quickly takes only the disk it starts from,
    /// and a stick's loader would then see no disk of the computer's.
    /// Only the controllers of disks are connected (PCI's mass storage
    /// class, and SD cards' hosts): the others, a network card's among
    /// them, take time and are nothing to a loader.
    pub fn connect_disks(&self) {
        if self.disks_connected.replace(true) {
            return;
        }
        let mut handles = [ptr::null_mut(); MOST_DEVICES];
        let count = self.handles(&PCI_IO_PROTOCOL, &mut handles);
        for &handle in &handles[..count] {
            let Ok(device) = self.protocol::<PciIo>(handle, &PCI_IO_PROTOCOL) else { continue };
            // The class code: programming interface, subclass, class.
            let mut class = [0u8; 3];
            // SAFETY: the firmware's protocol of the handle; three bytes
            // of the device's configuration space are read into `class`.
            let s =
                unsafe { ((*device).pci_read)(device, PCI_WIDTH_BYTE, 0x09, class.len(), class.as_mut_ptr().cast()) };
            let disks = matches!((class[2], class[1]), (MASS_STORAGE, _) | (BASE_PERIPHERAL, SD_HOST));
            if is_error(s) || !disks {
                continue;
            }
            // SAFETY: a handle the firmware just listed; every driver that
            // takes it is connected, and those of what they make. A
            // controller that is connected already stays as it is, and one
            // no driver takes is none of a loader's concern.
            unsafe { (self.bs.connect_controller)(handle, ptr::null(), ptr::null(), 1) };
        }
    }

    /// The device path of `handle`: where on the computer it is.
    pub fn device_path(&self, handle: Handle) -> Option<&'static [u8]> {
        let path: *mut u8 = self.protocol(handle, &DEVICE_PATH_PROTOCOL).ok()?;
        // SAFETY: the firmware's device path of a handle of its own.
        unsafe { measured(path) }
    }

    /// The Veda installed on the volume `handle`, if one is: one whose
    /// loader's file is there, on a partition of a GUID partition table.
    fn installed_on(&self, handle: Handle) -> Option<Found> {
        let device = self.device_path(handle)?;
        let (drive, partition) = (*path::hard_drive(device)?, path::partition(device)?);
        let root = self.volume(handle).ok()?;
        // A volume that cannot be read holds no Veda that can be started.
        let file = self.read_file(root, "\\EFI\\veda\\LOADER.CFG", None, |_, _| ()).ok().flatten();
        // SAFETY: closing the directory opened above.
        unsafe { ((*root).close)(root) };
        let file = file?;
        // SAFETY: the file was read into `file.base`, `file.size` bytes.
        let bytes = unsafe { core::slice::from_raw_parts(file.base as *const u8, file.size as usize) };
        let config = Installed::parse(core::str::from_utf8(bytes).ok()?)?;
        Some(Found { volume: handle, drive, partition, config })
    }

    /// The loader's own image, as the firmware loaded it.
    fn loaded(&self) -> Option<&'static LoadedImage> {
        let loaded: *mut LoadedImage = self.protocol(self.image, &LOADED_IMAGE_PROTOCOL).ok()?;
        // SAFETY: the firmware's protocol of this image, valid while it runs.
        Some(unsafe { &*loaded })
    }
}

/// The Veda installed where this loader was started from, if it is an
/// installed Veda's loader.
pub fn here(fw: &Firmware) -> Option<Found> {
    fw.installed_on(fw.loaded()?.device_handle)
}

/// The Vedas installed on the computer's disks: as many as are found, in
/// the order the firmware has their volumes.
pub fn find(fw: &Firmware) -> [Option<Found>; MOST_FOUND] {
    fw.connect_disks();
    let mut handles = [ptr::null_mut(); MOST_VOLUMES];
    let count = fw.file_systems(&mut handles);
    let mut found = [None; MOST_FOUND];
    let mut installed = handles[..count].iter().filter_map(|&handle| fw.installed_on(handle));
    for slot in &mut found {
        *slot = installed.next();
    }
    found
}

/// The number in the name of a boot option's variable (`Boot0004`).
fn number_of(name: &[u16]) -> Option<u16> {
    let (boot, digits) = name.split_at_checked(4)?;
    if digits.len() != 4 || !boot.iter().zip(b"Boot").all(|(&unit, &letter)| unit == u16::from(letter)) {
        return None;
    }
    digits.iter().try_fold(0u16, |number, &unit| {
        let digit = char::from_u32(u32::from(unit))?.to_digit(16)?;
        Some(number << 4 | digit as u16)
    })
}

/// Tells the firmware of the installed Veda `found`, if no loader has yet:
/// gives it a boot option, and its place among the systems the computer
/// starts. What goes wrong leaves the firmware as it was, for the next
/// time a loader runs.
pub fn register(fw: &Firmware, found: &Found) {
    let installation = found.config.installation;
    let mut known = [0u8; record::SIZE];
    let known = match fw.variable(&REGISTERED, &VEDA_VARIABLE, &mut known) {
        Ok(known) => known.unwrap_or(&[]),
        Err(_) => return crate::log!("installed: the firmware does not say which Vedas it knows"),
    };
    if record::contains(known, installation) {
        return;
    }
    let loader = Names::here().loader;

    // The boot options there are: which numbers are taken (that of one that
    // cannot be read too: it is another system's), and whether one starts
    // this Veda already (as after an installation over an older one).
    let mut taken = [0u64; 1024];
    let mut existing = None;
    let listed = fw.for_each_variable(|vendor, name, held| {
        if *vendor != GLOBAL_VARIABLE {
            return;
        }
        let Some(number) = number_of(name) else { return };
        taken[usize::from(number / 64)] |= 1 << (number % 64);
        let option = held.and_then(|(_, data)| LoadOption::parse(data));
        if option.is_some_and(|option| option.starts(&found.partition, loader)) {
            existing.get_or_insert(number);
        }
    });
    if listed.is_err() {
        return crate::log!("installed: the firmware does not list what it starts");
    }
    let number = match existing {
        Some(number) => number,
        None => {
            let mut bytes = [0u8; 256];
            let free = order::free(|number| taken[usize::from(number / 64)] & (1 << (number % 64)) != 0);
            let built = option::build(&mut bytes, bootloader::NAME, &found.drive, loader);
            let (Some(number), Some(size)) = (free, built) else {
                return crate::log!("installed: the firmware has no room for another system");
            };
            if !fw.set_variable(&order::name(number), &GLOBAL_VARIABLE, SYSTEMS, &bytes[..size]) {
                return crate::log!("installed: the firmware did not take a boot option for Veda");
            }
            number
        }
    };

    // Its place among the systems the computer starts. An order that
    // cannot be read whole is not written over.
    let mut before = [0u8; MOST_ORDER];
    let before = match fw.variable(&BOOT_ORDER, &GLOBAL_VARIABLE, &mut before) {
        Ok(before) => before.unwrap_or(&[]),
        Err(_) => return crate::log!("installed: the firmware's boot order cannot be read"),
    };
    let mut after = [0u8; MOST_ORDER + 2];
    let Some(size) = order::placed(before, number, found.config.first, &mut after) else { return };
    if after[..size] != *before && !fw.set_variable(&BOOT_ORDER, &GLOBAL_VARIABLE, SYSTEMS, &after[..size]) {
        return crate::log!("installed: the firmware did not take the new boot order");
    }

    let mut list = [0u8; record::SIZE];
    let size = record::with(known, installation, &mut list);
    if !fw.set_variable(&REGISTERED, &VEDA_VARIABLE, LOADERS, &list[..size]) {
        crate::log!("installed: the firmware did not note that it knows this Veda");
    }
    let place = if found.config.first { "first" } else { "last" };
    crate::log!("installed: the firmware starts Veda as Boot{:04X}, {} of its systems", number, place);
}

/// Whether another loader started this one, and not the firmware: the USB
/// stick's, or GRUB from an entry for Veda. The person has then chosen Veda
/// already. Such a loader is a file on a disk. The firmware's own boot
/// manager is none: it names itself by its place in the firmware, or not
/// at all.
pub fn chained(fw: &Firmware) -> bool {
    let Some(parent) = fw.loaded().map(|image| image.parent_handle).filter(|parent| !parent.is_null()) else {
        return false;
    };
    let Ok(parent) = fw.protocol::<LoadedImage>(parent, &LOADED_IMAGE_PROTOCOL) else { return false };
    // SAFETY: the firmware's protocol of the image that started this one,
    // which is there until this one returns to it, and its device path of
    // that image's file, or null.
    unsafe { measured((*parent).file_path.cast()) }.and_then(path::file).is_some()
}

/// Starts the installed Veda `found` by its own loader. Returns only if
/// Veda does not start: why.
pub fn start(fw: &Firmware, found: &Found) -> &'static str {
    const UNREADABLE: &str = "the loader of the Veda on this computer cannot be read";
    // The path of the loader's volume, then that of its file there.
    let Some(volume) = fw.device_path(found.volume) else { return UNREADABLE };
    let volume = &volume[..path::nodes(volume).map(|node| node.bytes.len()).sum()];
    let mut whole = [0u8; MOST_PATH + 128];
    let (before, rest) = whole.split_at_mut(volume.len());
    before.copy_from_slice(volume);
    let Some(size) = path::file_node(Names::here().loader, rest) else { return UNREADABLE };
    rest[size..][..path::END_NODE.len()].copy_from_slice(&path::END_NODE);

    let mut image = ptr::null_mut();
    // SAFETY: this image's handle, a whole device path, and room for the
    // new image's handle; the firmware reads the file by itself.
    let status = unsafe { (fw.bs.load_image)(0, fw.image, whole.as_ptr().cast(), ptr::null(), 0, &mut image) };
    if is_error(status) || image.is_null() {
        crate::log!("installed: the firmware does not load {}: {:#x}", Names::here().loader, status);
        return UNREADABLE;
    }
    crate::log!("installed: starting the loader of the Veda on this computer");
    // SAFETY: the image just loaded, and no wish for what it says when it
    // returns.
    let status = unsafe { (fw.bs.start_image)(image, ptr::null_mut(), ptr::null_mut()) };
    crate::log!("installed: the loader of the Veda on this computer returned: {:#x}", status);
    "the loader of the Veda on this computer failed"
}

/// Another system the firmware starts: its boot option's number, and its
/// description for the menu.
#[derive(Clone, Copy)]
struct Other {
    number: u16,
    name: [u8; menu::MOST_ENTRY],
    length: usize,
}

impl Other {
    fn name(&self) -> &str {
        core::str::from_utf8(&self.name[..self.length]).unwrap_or("?")
    }
}

/// Whether what a boot option starts is there: its partition on one of the
/// computer's disks, and its file on it. An option that names no
/// partition of a GUID partition table is taken at its word.
fn present(fw: &Firmware, option: &LoadOption) -> bool {
    let (Some(partition), Some(file)) = (path::partition(option.path), path::file(option.path)) else { return true };
    fw.connect_disks();
    let mut handles = [ptr::null_mut(); MOST_VOLUMES];
    let count = fw.file_systems(&mut handles);
    let on_it = |&&handle: &&Handle| fw.device_path(handle).and_then(path::partition) == Some(partition);
    let Some(&handle) = handles[..count].iter().find(on_it) else { return false };
    let Ok(root) = fw.volume(handle) else { return false };
    let mut name = [0u16; path::MOST_FILE + 1];
    name[..file.units().len()].copy_from_slice(file.units());
    let mut opened = ptr::null_mut();
    // SAFETY: `root` is the volume's directory, opened above, and `name`
    // ends with a NUL; what was opened is closed again.
    unsafe {
        let s = ((*root).open)(root, &mut opened, name.as_ptr(), FILE_MODE_READ, 0);
        let there = !is_error(s) && !opened.is_null();
        if there {
            ((*opened).close)(opened);
        }
        ((*root).close)(root);
        there
    }
}

/// The other systems on the computer's disks that the firmware starts, in
/// its order: every one but the Veda `own`.
fn others(fw: &Firmware, own: &Found) -> ([Option<Other>; MOST_OTHERS], usize) {
    let mut others = [None; MOST_OTHERS];
    let mut count = 0;
    let mut numbers = [0u8; MOST_ORDER];
    let Ok(Some(numbers)) = fw.variable(&BOOT_ORDER, &GLOBAL_VARIABLE, &mut numbers) else { return (others, 0) };
    let loader = Names::here().loader;
    for number in order::numbers(numbers) {
        let mut bytes = [0u8; MOST_OPTION];
        let Ok(Some(bytes)) = fw.variable(&order::name(number), &GLOBAL_VARIABLE, &mut bytes) else { continue };
        let Some(option) = LoadOption::parse(bytes) else { continue };
        if !option.is_system() || option.starts(&own.partition, loader) {
            continue;
        }
        let Some(slot) = others.get_mut(count) else { break };
        let mut name = [0u8; menu::MOST_ENTRY];
        let length = match option.name(&mut name).len() {
            // A system without a name is still one to start.
            0 => {
                name[0] = b'?';
                1
            }
            length => length,
        };
        // Firmware keeps the entry of a system that is gone (its disk
        // erased, or taken out): the menu offers what can be started.
        if !present(fw, &option) {
            let name = core::str::from_utf8(&name[..length]).unwrap_or("?");
            crate::log!("installed: {} (Boot{:04X}) is not on the computer's disks: not offered", name, number);
            continue;
        }
        *slot = Some(Other { number, name, length });
        count += 1;
    }
    (others, count)
}

/// The menu of the installed Veda `own`, where the computer has other
/// systems: returns for Veda to start, by choice or by itself once the
/// seconds its installation set have passed; another system is started by
/// the firmware, after a restart.
pub fn choose(fw: &Firmware, own: &Found) {
    let (others, count) = others(fw, own);
    if count == 0 {
        return;
    }
    let mut entries = [bootloader::NAME; 1 + MOST_OTHERS];
    for (entry, other) in entries[1..].iter_mut().zip(others.iter().flatten()) {
        *entry = other.name();
    }
    loop {
        let chosen = menu::show(fw, "Choose a system to start", &entries[..1 + count], own.config.menu);
        let Some(other) = chosen.checked_sub(1).and_then(|i| others.get(i).copied().flatten()) else { return };
        // The firmware starts it, the next time and that time only.
        if fw.set_variable(&BOOT_NEXT, &GLOBAL_VARIABLE, SYSTEMS, &other.number.to_le_bytes()) {
            crate::log!("installed: restarting into {} (Boot{:04X})", other.name(), other.number);
            // SAFETY: the runtime services are valid during boot; a reset
            // takes no data.
            unsafe { ((*fw.st.runtime_services).reset_system)(RESET_COLD, SUCCESS, 0, ptr::null()) };
        }
        crate::log!("installed: the firmware does not start {}", other.name());
        fw.print("\nThe computer's firmware did not take the choice. Choose the system in its own menu.\n");
        // SAFETY: stalling is always safe during boot services.
        unsafe { (fw.bs.stall)(4_000_000) };
    }
}

/// The root directory of the partition `system` of an installed Veda, if
/// the computer's disks have it.
pub fn system(fw: &Firmware, system: &bootorder::Guid) -> Option<*mut FileProtocol> {
    let look = || {
        let mut handles = [ptr::null_mut(); MOST_VOLUMES];
        let count = fw.file_systems(&mut handles);
        let handle = handles[..count]
            .iter()
            .find(|&&handle| fw.device_path(handle).and_then(path::partition).as_ref() == Some(system))?;
        fw.volume(*handle).ok()
    };
    // The firmware has the disk it started the loader from; another one,
    // only once its controller is connected.
    look().or_else(|| {
        fw.connect_disks();
        look()
    })
}

/// An installation begins from this loader's system. Notes which Vedas
/// are installed now (`found`), and has the firmware start this loader
/// again the next time: it then tells the firmware of the new Veda, and
/// starts it ([`fresh`]). A computer whose firmware does neither starts
/// what it always started; the stick's loader does the same whenever it
/// is started again.
pub fn begin(fw: &Firmware, found: &[Option<Found>]) {
    let mut list = [0u8; record::SIZE];
    let mut size = record::with(&[], BEGUN, &mut list);
    for installed in found.iter().flatten() {
        let mut longer = [0u8; record::SIZE];
        size = record::with(&list[..size], installed.config.installation, &mut longer);
        list = longer;
    }
    if !fw.set_variable(&INSTALLING, &VEDA_VARIABLE, LOADERS, &list[..size]) {
        crate::log!("installed: the firmware keeps no note of the installation");
    }
    let mut current = [0u8; 2];
    match fw.variable(&BOOT_CURRENT, &GLOBAL_VARIABLE, &mut current) {
        Ok(Some(current)) if current.len() == 2 && fw.set_variable(&BOOT_NEXT, &GLOBAL_VARIABLE, SYSTEMS, current) => {
            crate::log!("installed: the computer starts from here again after the installation");
        }
        _ => crate::log!("installed: the firmware does not say what it started, to start it again"),
    }
}

/// The Veda among `found` that was installed since [`begin`], if an
/// installation began and made one. The note of it is gone afterwards.
pub fn fresh(fw: &Firmware, found: &[Option<Found>]) -> Option<Found> {
    let mut noted = [0u8; record::SIZE];
    let noted = fw.variable(&INSTALLING, &VEDA_VARIABLE, &mut noted).ok().flatten()?;
    fw.set_variable(&INSTALLING, &VEDA_VARIABLE, LOADERS, &[]);
    if !record::contains(noted, BEGUN) {
        return None;
    }
    found.iter().flatten().find(|installed| !record::contains(noted, installed.config.installation)).copied()
}
