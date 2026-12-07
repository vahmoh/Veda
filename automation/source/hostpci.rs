// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! This computer's PCI functions given to QEMU's machine (`--pci-host`):
//! a GPU QEMU emulates none of, say, for Linux in a virtual machine of
//! Veda's to drive as on a PC.
//!
//! Linux hands a function to a program through VFIO: its `vfio-pci` driver
//! takes the function in place of the function's own, and the program
//! opens the function's IOMMU group, which every function of the group
//! must be `vfio-pci`'s for. The function's DMA then reaches only the
//! memory QEMU maps for it in this computer's IOMMU, which is what Veda
//! maps in the machine's: QEMU's IOMMU is told of every mapping
//! (`architecture::Iommu::Shadowed`), and the memory mapped stays where it
//! is (locked), within what this user may lock. Two things follow from
//! QEMU standing between the two IOMMUs, which a PC does not have. Veda
//! maps a guest's memory a page at a time, and each page is a mapping of
//! its own to Linux, which takes 65535 of them unless told otherwise
//! (`vfio_iommu_type1`'s `dma_entry_limit`): 256 MiB. And QEMU's IOMMU
//! gives every function an address space of its own, where Linux gives a
//! group one: of the functions of a group, QEMU takes one.
//!
//! [`check`] says what is missing of that, and how to set it up
//! (documentation/DEVELOPING.md, Running in QEMU, has it in full);
//! [`device_args`] are QEMU's devices: each of this computer's devices
//! behind a root port of its own, as a card in a PC's slot is, its
//! functions where they are on it.

use std::path::{Path, PathBuf};

use crate::util::Result;

/// A PCI function's address on this computer, as `lspci` shows it
/// (`01:00.0`, or with its segment, `0000:01:00.0`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct PciAddress {
    pub segment: u16,
    pub bus: u8,
    pub device: u8,
    pub function: u8,
}

impl PciAddress {
    /// `[SSSS:]BB:DD.F` in hexadecimal: a device is 0 to 1f, a function 0
    /// to 7.
    pub fn parse(s: &str) -> Option<PciAddress> {
        let hex = |v: &str, digits: usize, most: u32| {
            (!v.is_empty() && v.len() <= digits && v.bytes().all(|b| b.is_ascii_hexdigit()))
                .then(|| u32::from_str_radix(v, 16).ok())
                .flatten()
                .filter(|&n| n <= most)
        };
        let (rest, function) = s.rsplit_once('.')?;
        let mut parts = rest.rsplitn(3, ':');
        let (device, bus, segment) = (parts.next()?, parts.next()?, parts.next().unwrap_or("0"));
        Some(PciAddress {
            segment: hex(segment, 4, 0xFFFF)? as u16,
            bus: hex(bus, 2, 0xFF)? as u8,
            device: hex(device, 2, 0x1F)? as u8,
            function: hex(function, 1, 7)? as u8,
        })
    }

    /// The device the function is of: its address without the function.
    fn of_device(&self) -> (u16, u8, u8) {
        (self.segment, self.bus, self.device)
    }
}

impl std::fmt::Display for PciAddress {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:04x}:{:02x}:{:02x}.{}", self.segment, self.bus, self.device, self.function)
    }
}

/// Where Linux shows its devices (`/sys`) and keeps their files (`/dev`):
/// tests have their own.
pub struct Host<'a> {
    pub sys: &'a Path,
    pub dev: &'a Path,
}

impl Host<'_> {
    /// This computer's.
    pub fn real() -> Host<'static> {
        Host { sys: Path::new("/sys"), dev: Path::new("/dev") }
    }

    fn function(&self, address: PciAddress) -> PathBuf {
        self.sys.join("bus/pci/devices").join(address.to_string())
    }
}

/// What a link in sysfs names: the last part of where it leads (a
/// function's driver, its IOMMU group).
fn link_name(link: &Path) -> Option<String> {
    Some(std::fs::read_link(link).ok()?.file_name()?.to_string_lossy().into_owned())
}

/// Checks that QEMU can have `functions` of this computer's, for a machine
/// of `memory_mib`, and says what to do where it cannot: each is there and
/// `vfio-pci`'s, as is every other function of its IOMMU group (Linux
/// gives a group whole), and no other of its group is given with it (QEMU
/// takes one); this user may open the group; and may lock as much memory
/// as the machine has (`locked`: the limit in bytes, `None` for none), as
/// QEMU locks what Veda maps for the functions, which is all of it until
/// Veda gives them to a virtual machine of its own; and Linux takes a
/// mapping for every page of it. Returns the IOMMU units the functions
/// are behind (their directories in sysfs).
pub fn check(host: &Host, functions: &[PciAddress], memory_mib: u32, locked: Option<u64>) -> Result<Vec<PathBuf>> {
    const GUIDE: &str = "see documentation/DEVELOPING.md, Running in QEMU";
    let mut units = Vec::new();
    let mut groups: Vec<(String, PciAddress)> = Vec::new();
    for &address in functions {
        let dir = host.function(address);
        if !dir.exists() {
            return Err(format!(
                "--pci-host {address}: this computer has no such PCI function (`lspci -D` lists its own)"
            ));
        }
        let id = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap_or_default().trim().replace("0x", "");
        let numbers = format!("{}:{}", id("vendor"), id("device"));
        let group = link_name(&dir.join("iommu_group")).ok_or(format!(
            "--pci-host {address}: it is behind no IOMMU, which confines what it reaches to QEMU's memory. \
             Turn on VT-d in the firmware's setup, and `intel_iommu=on` on Linux's command line if \
             `ls /sys/kernel/iommu_groups` stays empty"
        ))?;
        // The group goes whole: QEMU opens it only once vfio-pci has every
        // function of it that has a driver.
        let members = std::fs::read_dir(dir.join("iommu_group/devices")).into_iter().flatten().flatten();
        for member in members.map(|m| m.file_name().to_string_lossy().into_owned()) {
            let driver = link_name(&host.sys.join("bus/pci/devices").join(&member).join("driver"));
            if driver.as_deref().is_some_and(|d| d != "vfio-pci") {
                let (whose, also) = if member == address.to_string() {
                    (String::from("it is"), String::new())
                } else {
                    (format!("{member}, of its IOMMU group ({group}), is"), String::from(" too"))
                };
                return Err(format!(
                    "--pci-host {address}: {whose} this computer's {}'s, not vfio-pci's. Give it to vfio-pci{also} \
                     ({numbers}: `options vfio-pci ids=...` in /etc/modprobe.d, before its own driver loads; {GUIDE})",
                    driver.unwrap_or_default()
                ));
            }
        }
        if link_name(&dir.join("driver")).is_none() {
            return Err(format!(
                "--pci-host {address}: no driver has it; vfio-pci must (`sudo modprobe vfio-pci ids={numbers}`; {GUIDE})"
            ));
        }
        let file = host.dev.join("vfio").join(&group);
        if let Err(e) = std::fs::OpenOptions::new().read(true).write(true).open(&file) {
            return Err(format!(
                "--pci-host {address}: QEMU cannot open {} ({e}). Let this user open it with a udev rule, such as a \
                 file /etc/udev/rules.d/70-veda-vfio.rules of `SUBSYSTEM==\"vfio\", TAG+=\"uaccess\"`, then \
                 `sudo udevadm control --reload` and `sudo udevadm trigger` ({GUIDE})",
                file.display()
            ));
        }
        if let Some((_, first)) = groups.iter().find(|(g, _)| *g == group) {
            return Err(format!(
                "--pci-host {address}: it is of the IOMMU group ({group}) of {first}, which is given too. Linux gives \
                 a group one address space and QEMU's IOMMU gives each function its own, so QEMU takes one function \
                 of a group: give {first} alone (a card's display function, without its sound function, which stays \
                 vfio-pci's)"
            ));
        }
        groups.push((group, address));
        let unit = std::fs::canonicalize(dir.join("iommu"))
            .map_err(|e| format!("--pci-host {address}: Linux does not say which IOMMU it is behind ({e})"))?;
        if !units.contains(&unit) {
            units.push(unit);
        }
    }
    // A mapping for every page of the machine's memory, at most: what
    // Veda gives a guest of it, page by page.
    let pages = u64::from(memory_mib) << 8;
    let limit = std::fs::read_to_string(host.sys.join(MAPPINGS)).ok().and_then(|l| l.trim().parse::<u64>().ok());
    if let Some(limit) = limit.filter(|&limit| limit < pages) {
        let enough = pages.next_power_of_two().max(1 << 24);
        return Err(format!(
            "--pci-host: Veda maps a guest's memory for its devices a page at a time, and each page is a mapping of \
             its own to Linux here: up to {pages} for a machine of {memory_mib} MiB, and Linux takes {limit}. Raise \
             the limit: `echo {enough} | sudo tee /sys/{MAPPINGS}`, and to keep it a line `options \
             vfio_iommu_type1 dma_entry_limit={enough}` in a file of /etc/modprobe.d ({GUIDE})"
        ));
    }
    let needed = u64::from(memory_mib) << 20;
    if let Some(limit) = locked.filter(|&limit| limit < needed) {
        return Err(format!(
            "--pci-host: QEMU locks the machine's memory ({memory_mib} MiB) for this computer's devices, and this \
             user may lock {} MiB. Raise the limit (`LimitMEMLOCK=infinity` for user@.service, then log in again; \
             {GUIDE}), or give the machine less (--memory)",
            limit >> 20
        ));
    }
    Ok(units)
}

/// Where Linux says how many mappings it takes for a program's devices, in
/// sysfs.
const MAPPINGS: &str = "module/vfio_iommu_type1/parameters/dma_entry_limit";

/// How much memory this process, and so the QEMU it starts, may lock
/// (bytes; `None`: no limit, or one Linux does not tell).
pub fn locked_memory_limit() -> Option<u64> {
    let limits = std::fs::read_to_string("/proc/self/limits").ok()?;
    let line = limits.lines().find(|l| l.starts_with("Max locked memory"))?;
    // The soft limit, after the name: a number of bytes, or `unlimited`.
    line["Max locked memory".len()..].split_whitespace().next()?.parse().ok()
}

/// QEMU's devices for `functions`, on root bus `root`: each device of this
/// computer's (the functions of one address but for the function) behind a
/// root port of its own, at device 1c of the root bus as a PC's chipset
/// has its ports, the functions where they are on it if its function 0 is
/// given, else from 0 up (a guest finds a device's functions by its
/// function 0). At most eight devices: a root port each, of one device.
pub fn device_args(root: &str, functions: &[PciAddress]) -> Result<Vec<String>> {
    let mut devices: Vec<(u16, u8, u8)> = Vec::new();
    for f in functions {
        if functions.iter().filter(|g| *g == f).count() > 1 {
            return Err(format!("--pci-host {f} is given twice"));
        }
        if !devices.contains(&f.of_device()) {
            devices.push(f.of_device());
        }
    }
    if devices.len() > 8 {
        return Err(String::from("--pci-host: at most eight devices of this computer's (a root port each)"));
    }
    let mut args = Vec::new();
    for (port, device) in devices.iter().enumerate() {
        let mut of_it: Vec<&PciAddress> = functions.iter().filter(|f| f.of_device() == *device).collect();
        of_it.sort();
        let keeps = of_it[0].function == 0;
        args.push(String::from("-device"));
        args.push(format!(
            "pcie-root-port,id=hostport{port},bus={root},chassis={},addr=0x1c.{port},multifunction=on",
            port + 1
        ));
        for (index, f) in of_it.iter().enumerate() {
            let function = if keeps { usize::from(f.function) } else { index };
            let multifunction = if function == 0 && of_it.len() > 1 { ",multifunction=on" } else { "" };
            args.push(String::from("-device"));
            args.push(format!("vfio-pci,host={f},bus=hostport{port},addr=0x0.{function}{multifunction}"));
        }
    }
    Ok(args)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address(s: &str) -> PciAddress {
        PciAddress::parse(s).unwrap()
    }

    #[test]
    fn addresses_are_as_lspci_shows_them() {
        assert_eq!(address("01:00.0"), PciAddress { segment: 0, bus: 1, device: 0, function: 0 });
        assert_eq!(address("0000:01:00.1").to_string(), "0000:01:00.1");
        assert_eq!(address("10:ff:1f.7"), PciAddress { segment: 0x10, bus: 0xFF, device: 0x1F, function: 7 });
        for bad in ["", "01:00", "01:00.8", "01:20.0", "100:00.0", "01:00.", ":00.0", "0:1:2:3.0", "01:0g.0", "+1:00.0"]
        {
            assert_eq!(PciAddress::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_device_goes_behind_a_root_port_with_its_functions() {
        let args = device_args("pcie.0", &[address("01:00.1"), address("01:00.0"), address("3b:00.0")]).unwrap();
        assert_eq!(
            args,
            [
                "-device",
                "pcie-root-port,id=hostport0,bus=pcie.0,chassis=1,addr=0x1c.0,multifunction=on",
                "-device",
                "vfio-pci,host=0000:01:00.0,bus=hostport0,addr=0x0.0,multifunction=on",
                "-device",
                "vfio-pci,host=0000:01:00.1,bus=hostport0,addr=0x0.1",
                "-device",
                "pcie-root-port,id=hostport1,bus=pcie.0,chassis=2,addr=0x1c.1,multifunction=on",
                "-device",
                "vfio-pci,host=0000:3b:00.0,bus=hostport1,addr=0x0.0",
            ]
        );
        // Without its function 0, a device's functions are numbered from 0.
        let args = device_args("pcie.0", &[address("01:00.3"), address("01:00.1")]).unwrap();
        assert_eq!(args[3], "vfio-pci,host=0000:01:00.1,bus=hostport0,addr=0x0.0,multifunction=on");
        assert_eq!(args[5], "vfio-pci,host=0000:01:00.3,bus=hostport0,addr=0x0.1");
        assert!(device_args("pcie.0", &[address("01:00.0"), address("0000:01:00.0")]).is_err());
        let nine: Vec<PciAddress> = (1..10).map(|bus| PciAddress { segment: 0, bus, device: 0, function: 0 }).collect();
        assert!(device_args("pcie.0", &nine).is_err());
    }

    /// A sysfs and a `/dev` of two functions in IOMMU group 19, behind
    /// unit `dmar1`: 01:00.0 with `driver`, 01:00.1 with `sibling`.
    fn host(name: &str, driver: Option<&str>, sibling: Option<&str>, group_file: bool) -> PathBuf {
        use std::os::unix::fs::symlink;
        let root = std::env::temp_dir().join(format!("automation-hostpci-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let devices = root.join("sys/bus/pci/devices");
        let group = root.join("sys/kernel/iommu_groups/19");
        let unit = root.join("sys/devices/virtual/iommu/dmar1");
        std::fs::create_dir_all(group.join("devices")).unwrap();
        std::fs::create_dir_all(&unit).unwrap();
        for (function, driver) in [("0000:01:00.0", driver), ("0000:01:00.1", sibling)] {
            let dir = devices.join(function);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("vendor"), "0x10de\n").unwrap();
            std::fs::write(dir.join("device"), "0x2520\n").unwrap();
            symlink(&group, dir.join("iommu_group")).unwrap();
            symlink(&unit, dir.join("iommu")).unwrap();
            symlink(&dir, group.join("devices").join(function)).unwrap();
            if let Some(driver) = driver {
                let of = root.join("sys/bus/pci/drivers").join(driver);
                std::fs::create_dir_all(&of).unwrap();
                symlink(&of, dir.join("driver")).unwrap();
            }
        }
        std::fs::create_dir_all(root.join("dev/vfio")).unwrap();
        if group_file {
            std::fs::write(root.join("dev/vfio/19"), "").unwrap();
        }
        root
    }

    #[test]
    fn what_is_missing_is_said() {
        let gpu = [address("01:00.0")];
        let checked = |root: &Path, functions: &[PciAddress], locked| {
            check(&Host { sys: &root.join("sys"), dev: &root.join("dev") }, functions, 4096, locked)
        };
        let ready = host("ready", Some("vfio-pci"), Some("vfio-pci"), true);
        let units = checked(&ready, &gpu, None).unwrap();
        assert_eq!(units.len(), 1);
        assert!(units[0].ends_with("iommu/dmar1"), "{units:?}");
        // Of the functions of a group, QEMU takes one.
        let both = checked(&ready, &[gpu[0], address("01:00.1")], Some(8 << 30)).unwrap_err();
        assert!(both.contains("--pci-host 0000:01:00.1") && both.contains("give 0000:01:00.0 alone"), "{both}");
        // A mapping for every page of the machine's 4096 MiB.
        let mappings = ready.join("sys").join(MAPPINGS);
        std::fs::create_dir_all(mappings.parent().unwrap()).unwrap();
        std::fs::write(&mappings, "65535\n").unwrap();
        let few = checked(&ready, &gpu, None).unwrap_err();
        assert!(few.contains("up to 1048576") && few.contains("Linux takes 65535"), "{few}");
        assert!(few.contains("echo 16777216 | sudo tee /sys/module/vfio_iommu_type1"), "{few}");
        std::fs::write(&mappings, "1048576\n").unwrap();
        assert!(checked(&ready, &gpu, None).is_ok());
        let missing = checked(&ready, &[address("02:00.0")], None).unwrap_err();
        assert!(missing.contains("no such PCI function"), "{missing}");
        let locked = checked(&ready, &gpu, Some(8 << 20)).unwrap_err();
        assert!(locked.contains("4096 MiB") && locked.contains("may lock 8 MiB"), "{locked}");

        let own = host("own", Some("nvidia"), Some("vfio-pci"), true);
        let e = checked(&own, &gpu, None).unwrap_err();
        assert!(e.contains("it is this computer's nvidia's") && e.contains("10de:2520"), "{e}");
        // A function of the group that is not given must be vfio-pci's too.
        let sibling = host("sibling", Some("vfio-pci"), Some("snd_hda_intel"), true);
        let e = checked(&sibling, &gpu, None).unwrap_err();
        assert!(e.contains("0000:01:00.1, of its IOMMU group (19), is this computer's snd_hda_intel's"), "{e}");
        // One no driver has is no obstacle; the function given must be bound.
        let loose = host("loose", Some("vfio-pci"), None, true);
        assert!(checked(&loose, &gpu, None).is_ok());
        let unbound = host("unbound", None, None, true);
        assert!(checked(&unbound, &gpu, None).unwrap_err().contains("no driver has it"));
        let closed = host("closed", Some("vfio-pci"), Some("vfio-pci"), false);
        let e = checked(&closed, &gpu, None).unwrap_err();
        assert!(e.contains("dev/vfio/19") && e.contains("uaccess"), "{e}");
        for root in [ready, own, sibling, loose, unbound, closed] {
            let _ = std::fs::remove_dir_all(root);
        }
    }
}
