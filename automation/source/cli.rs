// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The command line of `cargo automation`: its help, and the options the
//! commands that build and boot Veda share.

use std::path::PathBuf;

use ::agent::think::Service;

use crate::components::Profile;
use crate::hostpci;
use crate::keys::Keys;
use crate::qemu;
use crate::util::{self, Result};

pub const HELP: &str = "\
Veda developer tool

USAGE:
    cargo automation [--architecture NAME] <COMMAND> [OPTIONS]

    Veda is built for one architecture at a time: amd64 or arm64, as
    --architecture or $VEDA_ARCHITECTURE says, otherwise this machine's. On
    arm64, outputs go to target/arm64/ (target/arm64/veda/veda.img and so on).

COMMANDS:
    build       Build every component and assemble target/veda/veda.img
    iso         Build every component and write target/veda/veda.iso: a live system
                that boots a PC from a USB stick (write it with Rufus, or as it is
                with any image writer); it runs from memory and leaves the PC's
                disks alone. It speaks and hears from the start: the first time,
                this builds the engines of speech and fetches their models, 964 MiB
                (--no-speech leaves both out)
    run         Build, then boot Veda in QEMU
    shot        Boot headless, wait, and save a screenshot (dev aid)
    script FILE Boot headless and run an automation script (its language: see
                automation/source/script.rs)
    scripts FILE...
                Build once, then run the scripts, several at once (--jobs N);
                each one's log goes to target/veda/test-logs, at the script's
                path in the repository
    test        Run host unit tests, then the in-system integration tests
                (--ui also runs the GUI automation scripts in verification/ui
                and the agent's in verification/agent, several at once: --jobs N;
                with --net none, systest leaves its checks of the network out)
    clippy      Check every crate with Clippy, warnings as errors, each for what it
                is built for: the crates with host tests (their tests too), the
                loader, the kernel and the POSIX layer, the programs on Veda's
                runtime for the user target, and those on Rust's standard library
                for Veda's own target, with the toolchain's Clippy (the browser
                once the web engine is built)
    toolchain   Build the toolchain from implementation/ports/: GCC, binutils and
                musl (a cross compiler for this machine and the native one the
                image installs in /system), the media libraries, Rust for Veda's
                target, and curl with libcurl (needs build tools; see
                documentation/C.md, RUST.md and CURL.md; --jobs N)
    linux       Build the Linux kernel of the driver VM from
                implementation/ports/linux (see documentation/DRIVERVM.md;
                --jobs N); later builds put it in the image, with the guest's
                programs
    web         Build the web engine from implementation/ports/: WPE WebKit and the
                libraries it stands on (GLib, libsoup, ICU, HarfBuzz, OpenSSL...), and
                the tools their builds run (see documentation/BROWSER.md; --jobs N);
                later builds link the browser with it
    python      Build Python from implementation/ports/: CPython's interpreter and
                standard library, with the libraries its modules stand on (OpenSSL,
                SQLite, zlib, XZ Utils, Zstandard...) built in (see
                documentation/PYTHON.md; --jobs N); later builds put it in /system
    models      Build the engines that run models from implementation/ports/:
                llama.cpp's server (language models and the voice), for Veda and,
                once the GPU VM's toolchain is built, for the GPU VM, and
                transcribe.cpp's recogniser, for Veda (see documentation/MODELS.md;
                --jobs N; --cuda DIR names NVIDIA's CUDA toolkit, for the backend
                that computes on NVIDIA's cards); later builds put them in /system
    acpi DIR    What the device manager makes of a PC's ACPI tables, worked out on the
                host: DIR holds them as Linux has them
                (sudo cp -r /sys/firmware/acpi/tables DIR); the firmware's variables
                read as zeros but those given with --set NAME=VALUE; PCI configuration
                space comes from DIR/pci, or from this machine
    nvidia FILE What Veda makes of NVIDIA's installer, worked out on the host: FILE is
                the installer as NVIDIA publishes it, fetched by a person who agreed to
                NVIDIA's licence. It is read, never run: whether it is the file Veda
                fetches by, what the compute service keeps of it and what it leaves, and
                what the kept libraries need (--all lists every file not kept; see
                documentation/NVIDIA.md, Testing)
    clean       Remove build outputs
    doctor      Check that the required tools are installed
    help        Show this message

Every command but help and clean first prepares the crates of
implementation/ports/ (smoltcp, zune-jpeg) for Cargo, when a port has
changed: see implementation/ports/README.md.

BUILD OPTIONS:
    --debug             Build without optimisations (slow under emulation)
    --resolution WxH    Screen resolution (default 1920x1080 for run and iso; 1280x800 for
                        build, shot and the scripts, which are laid out for it). QEMU's
                        display takes it for its own size; a PC gets its largest mode up to
                        it, of the display's own shape if the firmware gives its EDID and
                        has such a mode about as wide. QEMU's ARM64 machine has 1024x768 at
                        most, as its firmware goes no further
    --cmdline \"...\"     Extra kernel command line arguments (with what the build adds, at
                        most 256 bytes: the loader takes no more)
    --no-generate       Reuse the generated media instead of running the generators
    --skip PROGRAM      Leave a program out of the image (repeatable)
    --python-tests      Put Python's own tests in the image (its test package, some 90 MB),
                        once Python is built: `python3 -m test` runs them
    --speech, --no-speech
                        Put the voice and the listener in the image, or not (default: in
                        iso's, and in no other's, where Settings fetches them once the
                        engines are built). They are 964 MiB of models, which the computer
                        has in memory while it runs. The first time, the engines they run in
                        are built and the models fetched from their publishers, whose
                        licences go in the image with them (see documentation/MODELS.md)
    --anthropic-key FILE, --openai-key FILE
                        Have the agent know the key in FILE from the first start, and think
                        with that service's language model until Settings says otherwise: for
                        development and testing. The image is not encrypted: whoever has it, a
                        stick it is written to or a disk it is installed on has the key. Use one
                        made for this, that expires, in a workspace with a spending limit (see
                        documentation/AGENT.md)

RUN OPTIONS:
    --smp N             Number of virtual CPUs (default 4)
    --memory MiB        Guest RAM in MiB (default 2048; 6144 with --speech)
    --headless          No display window (serial console only)
    --no-iommu          Leave the IOMMU out of QEMU's machine (it has one, remapping
                        interrupts, as the driver VM's devices need)
    --gpu, --no-gpu     Give QEMU's machine a 3D GPU (virtio-gpu with virgl, rendering on the
                        host's GPU) or not (default: if this QEMU has one)
    --no-audio          Do not attach a sound device
    --sound CARD        The sound card: virtio (default) or hda (Intel HD Audio, as most PCs
                        have)
    --serial FILE       Write the serial console to FILE instead of the terminal
    --gdb               Wait for a debugger on localhost:1234
    --qemu-arg ARG      Pass ARG through to QEMU (repeatable)
    --fresh-home        Start with a new home directory (deletes target/veda/home.img)
    --net MODE          Network: ethernet (default, a wired card on QEMU's NAT) or none
    --nic MODEL         Model of the wired card: virtio-net-pci (default), e1000e, igb
    --input DEVICES     Keyboard and pointer: standard (default: the machine's keyboard, a
                        PC's PS/2 one, and the virtio tablet) or usb (on the xHCI controller: a
                        keyboard and a tablet behind a hub, and a mouse)
    --usb-host VID:PID  Give the guest this computer's USB device of these numbers (as lsusb
                        shows them, such as a Bluetooth adapter's: QEMU emulates none),
                        which this user must be able to open (repeatable)
    --pci-host BB:DD.F  Give the guest this computer's PCI function at this address (as lspci
                        shows it, such as a GPU's: QEMU emulates none of NVIDIA's), behind
                        the machine's IOMMU. Linux's vfio-pci driver must have it, and every
                        function of its IOMMU group, and this user must be able to open the
                        group and to lock the machine's memory (repeatable; see
                        documentation/DEVELOPING.md, Running in QEMU)
    --live              Boot the live system from a USB stick, as a PC would (the stick's
                        image is target/veda/stick.iso, not iso's)

SCRIPT OPTIONS:
    --jobs N            How many scripts run at once (scripts, test --ui; default: one per
                        five processors, at least one)

SHOT OPTIONS:
    --wait SECS         Seconds to wait before the screenshot (default 10)
    --until TEXT        Instead, wait until the serial log contains TEXT
    --out FILE          Output PNG (default target/veda/screen.png)

ISO OPTIONS:
    --out FILE          The ISO image (default target/veda/veda.iso)
";

/// Options shared by the build-related commands.
#[derive(Clone)]
pub struct Options {
    pub profile: Profile,
    /// `--resolution` (otherwise each boot has its own: see
    /// `system::screen`).
    pub resolution: Option<(u32, u32)>,
    pub cmdline: String,
    pub vm: qemu::VmConfig,
    pub wait: f64,
    pub until: Option<String>,
    pub out: Option<PathBuf>,
    /// `test`: also run the GUI scripts in `verification/ui` and
    /// `verification/agent`.
    pub ui: bool,
    /// Run the media generators (off: reuse what they made last).
    pub generate: bool,
    /// Programs left out of the image.
    pub skip: Vec<String>,
    /// Python's own tests in the image.
    pub python_tests: bool,
    /// The voice and the listener in the image, or not, as the command was
    /// told; as is usual for it if it was not (`iso` has them).
    pub speech: Option<bool>,
    /// The keys for language model services in the image.
    pub keys: Keys,
    /// `run`: start with a new, empty home directory.
    pub fresh_home: bool,
    /// `run`, `shot`, `script`: boot the live system from a USB stick.
    pub live: bool,
    /// `script`: the system as `scripts` and `test` built it, instead of
    /// building it.
    pub prebuilt: Option<PathBuf>,
    /// `scripts`, `test --ui`: how many scripts run at once.
    pub jobs: usize,
    /// The options as given, for the scripts' own runs.
    pub given: Vec<String>,
}

/// The memory of a machine whose image has speech, unless it is given: the
/// image is in memory whole, and the engines work beside the rest.
const SPEECH_MEMORY_MIB: u32 = 6144;

pub fn parse_options(args: &[String]) -> Result<Options> {
    let mut o = Options {
        profile: Profile::Release,
        resolution: None,
        cmdline: String::new(),
        vm: qemu::VmConfig::default(),
        wait: 10.0,
        until: None,
        out: None,
        ui: false,
        generate: true,
        skip: Vec::new(),
        python_tests: false,
        speech: None,
        keys: Keys::default(),
        fresh_home: false,
        live: false,
        prebuilt: None,
        jobs: std::thread::available_parallelism().map_or(1, |n| (n.get() / 5).max(1)),
        given: args.to_vec(),
    };
    let mut memory_given = false;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let mut value = |name: &str| it.next().cloned().ok_or(format!("{name} needs a value"));
        match arg.as_str() {
            "--debug" => o.profile = Profile::Debug,
            "--release" => o.profile = Profile::Release,
            "--resolution" => {
                let v = value(arg)?;
                o.resolution =
                    Some(resolution_size(&v).ok_or("--resolution expects WxH, at least 640x480 (such as 1920x1080)")?);
            }
            "--live" => o.live = true,
            "--cmdline" => o.cmdline = value(arg)?,
            "--smp" => {
                o.vm.cpus = value(arg)?.parse().ok().filter(|&n| n > 0).ok_or("--smp expects a number of processors")?
            }
            "--memory" => {
                memory_given = true;
                o.vm.memory_mib =
                    value(arg)?.parse().ok().filter(|&m| m >= 256).ok_or("--memory expects MiB, 256 at least")?
            }
            "--headless" => o.vm.display = false,
            "--no-iommu" => o.vm.iommu = false,
            "--gpu" => o.vm.gpu = Some(true),
            "--no-gpu" => o.vm.gpu = Some(false),
            "--no-audio" => o.vm.audio = false,
            "--sound" => {
                let card = value(arg)?;
                if !matches!(card.as_str(), "virtio" | "hda") {
                    return Err(format!("--sound: unknown card '{card}' (virtio or hda)"));
                }
                o.vm.sound = card;
            }
            "--serial" => o.vm.serial_file = Some(PathBuf::from(value(arg)?)),
            "--gdb" => o.vm.gdb = true,
            "--qemu-arg" => o.vm.extra.push(value(arg)?),
            "--wait" => {
                o.wait = value(arg)?
                    .parse()
                    .ok()
                    .filter(|w: &f64| w.is_finite() && *w >= 0.0)
                    .ok_or("--wait expects seconds")?
            }
            "--until" => o.until = Some(value(arg)?),
            "--out" => o.out = Some(PathBuf::from(value(arg)?)),
            "--ui" => o.ui = true,
            "--prebuilt" => o.prebuilt = Some(PathBuf::from(value(arg)?)),
            "--jobs" | "-j" => o.jobs = util::jobs(it.next())?,
            "--no-generate" => o.generate = false,
            "--skip" => o.skip.push(value(arg)?),
            "--python-tests" => o.python_tests = true,
            "--speech" => o.speech = Some(true),
            "--no-speech" => o.speech = Some(false),
            "--anthropic-key" => o.keys.set(Service::Anthropic, PathBuf::from(value(arg)?)),
            "--openai-key" => o.keys.set(Service::OpenAi, PathBuf::from(value(arg)?)),
            "--fresh-home" => o.fresh_home = true,
            "--net" => {
                let v = value(arg)?;
                o.vm.net = qemu::NetMode::parse(&v).ok_or(format!("unknown network mode '{v}'"))?;
            }
            "--nic" => o.vm.nic_model = Some(value(arg)?),
            "--input" => {
                let v = value(arg)?;
                o.vm.input =
                    qemu::InputDevices::parse(&v).ok_or(format!("unknown input devices '{v}' (standard, usb)"))?;
            }
            "--usb-host" => {
                let v = value(arg)?;
                o.vm.usb_host.push(qemu::UsbId::parse(&v).ok_or(format!(
                    "--usb-host expects a device's VID:PID in hexadecimal, as lsusb shows it, not '{v}'"
                ))?);
            }
            "--pci-host" => {
                let v = value(arg)?;
                o.vm.pci_host.push(hostpci::PciAddress::parse(&v).ok_or(format!(
                    "--pci-host expects a PCI function's address, BB:DD.F in hexadecimal as lspci shows it, not '{v}'"
                ))?);
            }
            other => return Err(format!("unknown option '{other}' (see `cargo automation help`)")),
        }
    }
    if o.speech == Some(true) && !memory_given {
        o.vm.memory_mib = SPEECH_MEMORY_MIB;
    }
    Ok(o)
}

/// The width and height in a resolution such as "1920x1080".
fn resolution_size(v: &str) -> Option<(u32, u32)> {
    let (w, h) = v.split_once(['x', 'X'])?;
    let (w, h) = (w.trim().parse().ok()?, h.trim().parse().ok()?);
    (w >= 640 && h >= 480).then_some((w, h))
}

/// What the scripts' own runs are given of `given`, the options of the
/// command that runs them: all but the command's own (`--ui`, `--jobs`,
/// `--prebuilt`, the scripts).
pub fn passed_on(given: &[String]) -> Vec<String> {
    let mut passed = Vec::new();
    let mut it = given.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--ui" => {}
            "--jobs" | "-j" | "--prebuilt" => {
                it.next();
            }
            a if a.ends_with(".vts") => {}
            _ => passed.push(a.clone()),
        }
    }
    passed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(text: &str) -> Vec<String> {
        text.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn options_are_checked() {
        let o = parse_options(&args("--resolution 1920x1080 --jobs 3 --net none --sound hda --usb-host 8087:0033"))
            .unwrap();
        assert_eq!(
            (o.resolution, o.jobs, o.vm.net, o.vm.sound.as_str()),
            (Some((1920, 1080)), 3, qemu::NetMode::None, "hda")
        );
        assert_eq!(o.vm.usb_host, [qemu::UsbId { vendor: 0x8087, product: 0x0033 }]);
        assert_eq!(o.vm.usb_host[0].to_string(), "8087:0033");
        let o = parse_options(&args("--pci-host 01:00.0 --pci-host 0000:01:00.1")).unwrap();
        assert_eq!(o.vm.pci_host.iter().map(|a| a.to_string()).collect::<Vec<_>>(), ["0000:01:00.0", "0000:01:00.1"]);
        for bad in [
            "--jobs 0",
            "--jobs",
            "--smp 0",
            "--wait -1",
            "--wait nan",
            "--resolution 320x200",
            "--sound sb16",
            "--usb-host 8087",
            "--usb-host 8087:+33",
            "--usb-host 8087:00033",
            "--usb-host :0033",
            "--pci-host 01:00",
            "--pci-host 10de:2520",
            "--frob",
        ] {
            assert!(parse_options(&args(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn speech_is_as_asked_and_has_the_memory_it_takes() {
        // Not said, it is the command's to say.
        let usual = parse_options(&[]).unwrap();
        assert_eq!((usual.speech, usual.vm.memory_mib), (None, 2048));
        let without = parse_options(&args("--no-speech")).unwrap();
        assert_eq!((without.speech, without.vm.memory_mib), (Some(false), 2048));
        let with = parse_options(&args("--speech")).unwrap();
        assert_eq!((with.speech, with.vm.memory_mib), (Some(true), SPEECH_MEMORY_MIB));
        // Memory that is given is what the machine has, in either order.
        for given in ["--speech --memory 4096", "--memory 4096 --speech"] {
            assert_eq!(parse_options(&args(given)).unwrap().vm.memory_mib, 4096, "{given}");
        }
        // The last word counts.
        assert_eq!(parse_options(&args("--speech --no-speech")).unwrap().speech, Some(false));
    }

    /// An image has a key that an option names, and no other.
    #[test]
    fn a_key_is_the_one_its_option_names() {
        let named = |given: &str| parse_options(&args(given)).unwrap().keys.named();
        assert_eq!(named(""), None);
        for (given, services) in [
            ("--anthropic-key a", "Anthropic"),
            ("--openai-key b", "OpenAI"),
            ("--openai-key b --anthropic-key a", "Anthropic and OpenAI"),
        ] {
            assert_eq!(named(given).as_deref(), Some(services), "{given}");
        }
        for service in Service::ALL {
            let option = format!("--{}-key", service.id());
            assert_eq!(named(&format!("{option} file")).as_deref(), Some(service.name()), "{option}");
            assert!(parse_options(&args(&option)).is_err() && HELP.contains(&option), "{option}");
        }
    }

    #[test]
    fn scripts_get_the_options_but_the_commands_own() {
        let given = args("--ui --jobs 2 --no-gpu a.vts --prebuilt dir --sound hda");
        assert_eq!(passed_on(&given), ["--no-gpu", "--sound", "hda"]);
        // Their own runs write images too, which are then as private.
        assert_eq!(passed_on(&args("--ui --anthropic-key file")), ["--anthropic-key", "file"]);
    }
}
