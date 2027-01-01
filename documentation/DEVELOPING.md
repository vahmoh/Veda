<!-- SPDX-FileCopyrightText: © 2026 Vahid Mohammadi -->
<!-- SPDX-License-Identifier: GPL-3.0-only -->

# Developing Veda

How to build, run and test Veda, how its system image is laid out, and how
to write programs for it. [Coding conventions](CODING.md) has the rules the
code follows, [Architecture](ARCHITECTURE.md) the design, and
[Contributing](../CONTRIBUTING.md) how changes are proposed, tested and
reviewed.

**Contents:** [Commands](#commands) · [Running in QEMU](#running-in-qemu) · [The live system](#the-live-system) · [Architectures](#architectures) · [Scripts and tests](#scripts-and-tests) · [Reading the logs](#reading-the-logs) · [Builds](#builds) · [The system image](#the-system-image) · [Writing an application](#writing-an-application) · [Performance notes](#performance-notes)

## Commands

Each is `cargo automation COMMAND`, run in the repository;
`cargo automation help` has the details.

| Command | What it does |
|---------|--------------|
| `doctor` | Checks the tools, and says what is built |
| `toolchain` | Builds GCC, binutils, musl, the media libraries, Rust and curl for Veda into `target/toolchain`: once, before the first build |
| `linux` | Rebuilds the driver VM's Linux, its toolchain and Mesa in `target/linux` (the first build builds them, given the tools) |
| `web` | Builds the web engine, WPE WebKit and the libraries it stands on, in `target/web` (an hour or more): once, before images have the browser ([The web browser](BROWSER.md#building-it)) |
| `python` | Builds Python, CPython's interpreter and standard library with the libraries its modules stand on, in `target/python` (a few minutes): once, before images have Python ([Python on Veda](PYTHON.md#building-it)) |
| `models` | Builds the engines that run models, llama.cpp's server and transcribe.cpp's recogniser, in `target/models` (some minutes): once, before images can run language models and speech; `iso` does it by itself if it has to ([Language models](MODELS.md#the-engine)) |
| `build` | Builds `target/veda/veda.img` |
| `run` | Builds, then boots Veda in a QEMU window |
| `iso` | Writes [the live system](#the-live-system), `target/veda/veda.iso`, with the voice and the listener in it |
| `shot` | Boots headless and saves `target/veda/screen.png` |
| `script FILE` | Boots headless and runs a [script](#scripts-and-tests) |
| `scripts FILE...` | Builds once, then runs the scripts side by side (logs in `target/veda/test-logs`, each at its script's path) |
| `test` | Runs the [tests](#scripts-and-tests); `--ui` adds the scripts |
| `clippy` | Clippy over every crate as it is built, warnings as errors (the browser once the web engine is built) |
| `acpi DIR` | What the device manager makes of a PC's ACPI tables (see [Reading the logs](#reading-the-logs)) |
| `clean` | Removes build outputs |

Their options (of values separated by `|`, the first is the default):

* **Building:** `--debug` (no optimisations), `--resolution WxH`,
  `--cmdline "..."` (kernel arguments, 256 bytes at most with the
  build's), `--no-generate` (reuse the generated media), `--skip PROGRAM`
  (leave a program out; repeatable), `--python-tests` (CPython's own
  tests in the image, some 90 MB, once Python is built), `--speech` or
  `--no-speech` (the voice and the listener in the image, 964 MiB of
  models: default with `iso`, and without for the others;
  [Language models](MODELS.md#speech)), `--anthropic-key FILE` and
  `--openai-key FILE` (the agent has the key from the first start, and so
  has whoever has the image;
  [The agent](AGENT.md#a-key-that-comes-with-the-system)).
* **QEMU:** `--smp N` (default 4), `--memory MiB` (default 2048, or 6144
  with `--speech`),
  `--headless`, `--serial FILE`, `--gdb` (a debugger on localhost:1234),
  `--qemu-arg ARG` (repeatable), `--gpu` or `--no-gpu` (default: a 3D GPU
  if QEMU has one), `--no-iommu`, `--sound virtio|hda`, `--no-audio`,
  `--net ethernet|none`, `--nic virtio-net-pci|e1000e|igb`,
  `--input standard|usb`, `--usb-host VID:PID` (repeatable),
  `--pci-host BB:DD.F` (repeatable), `--fresh-home`, `--live`.
* **Scripts:** `--jobs N`, how many scripts run at once (default: one per
  five processors); for `toolchain`, `linux` and `web`, how many build
  jobs.
* **`shot` and `iso`:** `--wait SECS` (default 10) or `--until TEXT` (in
  the serial log), and `--out FILE`.

## Running in QEMU

`run`'s screen is 1920x1080; the scripts', `shot`'s and `build`'s image's
is 1280x800, which the scripts' clicks and the README's pictures are laid
out for. QEMU's display offers the screen's size as its EDID's preferred
mode, so the firmware starts in it and Linux drives it at 75 Hz. A
`--resolution` is at least 640x480 and at most 4095x4095, its width a
multiple of 8; above about six
million pixels the rate drops (56 Hz at 3840x2160).

* **Display and GPU.** QEMU's VGA flips once Linux drives it. Where QEMU
  has a 3D GPU (`virtio-gpu-gl-pci`; `qemu-system-modules-opengl` on
  Debian and Ubuntu), the driver VM gets it for Veda's renderer; without
  it, OpenGL ES renders in software. The GPU renders on the host's:
  through `-display gtk,gl=on` in the window, and headless through
  `-display egl-headless`, on the GPU the firmware showed its screen on or
  the render node `VEDA_RENDERNODE` names.
* **Memory.** A machine in a window takes all of its memory before it
  starts, where this computer has as much again free. Found while Veda
  runs, a piece of it can take this computer 50 ms, in which all of Veda
  stands still, its sound too.
* **Sound.** `--sound hda` is the ICH9's HD Audio controller, which Linux
  drives in the driver VM, as on a PC. Scripts that reset the machine use
  it, as QEMU's virtio sound card, before its commit 75d28444c7 (September
  2026), writes buffers held across a reset into the next start's memory.
* **USB input.** `--input usb` replaces the PS/2 controller and the virtio
  tablet with a hub (a keyboard and a tablet on it) and a mouse on an xHCI
  controller. Scripts say `input usb`, and plug devices in and out with
  `qmp device_add '{"driver":"usb-kbd","bus":"xhci.0","port":"2.3","id":"kbd2"}'`
  and `qmp device_del '{"id":"kbd2"}'`.
* **This computer's USB devices.** `--usb-host VID:PID` gives the guest
  one, by its numbers as `lsusb` shows them: a Bluetooth adapter, which
  QEMU cannot emulate ([Bluetooth](BLUETOOTH.md#adapters)), or anything
  else Linux in the driver VM has a driver for. This computer's own
  driver lets go of it while QEMU has it. QEMU must open its device file,
  `/dev/bus/usb/BUS/DEVICE`, which is root's: `sudo setfacl -m
  u:$USER:rw /dev/bus/usb/003/006` (the file the error names) lets this
  user open it until it is unplugged or the computer restarts, and a
  udev rule for good, such as a file `/etc/udev/rules.d/70-veda-usb.rules`
  of `SUBSYSTEM=="usb", ATTR{idVendor}=="8087", ATTR{idProduct}=="0033",
  TAG+="uaccess"`, then `sudo udevadm control --reload` and
  `sudo udevadm trigger`. `run`, `script` and `scripts` take it (`scripts`
  then runs one at a time): `validation/real/bluetooth-headphones.vts`
  runs with it.
* **This computer's PCI devices.** `--pci-host BB:DD.F` gives the guest
  one of this computer's PCI functions, by its address as `lspci` shows
  it: a GPU QEMU emulates none of ([NVIDIA's](NVIDIA.md#testing)), for
  Linux in a virtual machine of Veda's to drive as on a PC. This computer's
  IOMMU must be VT-d (an AMD computer's is refused). Each device
  goes behind a root port of its own, its functions where they are on it.
  QEMU's IOMMU then follows this computer's: it has Veda tell it of every
  mapping (VT-d's caching mode) and translates addresses as wide as this
  computer's does. Of the functions Linux keeps in one IOMMU group, QEMU
  takes one (it gives each function an address space of its own, and
  Linux gives a group one): a graphics card's display function is given
  without its sound function, `--pci-host 01:00.0` alone. `run`, `script`
  and `scripts` take it (`scripts` then runs one at a time). This computer
  must be set up for it once, as Linux gives a function to a program only
  through VFIO:

  * **`vfio-pci` has the device**, every function of it, in place of its
    own driver, from the start. A file `/etc/modprobe.d/veda-vfio.conf`
    names the functions by their numbers (`lspci -nn`), and has `vfio-pci`
    load before the drivers that would take them:

    ```text
    options vfio-pci ids=10de:2520,10de:228e
    softdep nvidia pre: vfio-pci
    softdep nouveau pre: vfio-pci
    softdep snd_hda_intel pre: vfio-pci
    ```

    Then `echo vfio-pci | sudo tee -a /etc/initramfs-tools/modules`,
    `sudo update-initramfs -u`, and restart. Where dracut makes the
    initramfs (as on Ubuntu 26.04: `update-initramfs` is dracut's there,
    and that file is not read), a file
    `/etc/dracut.conf.d/veda-vfio.conf` of `force_drivers+=" vfio_pci "`
    takes the place of the line in `/etc/initramfs-tools/modules`.
    `lspci -k` then shows `Kernel driver in use: vfio-pci` for each.
    While it is so, this computer does not use the device: its outputs
    are dark and its own programs find no GPU there.
  * **udev does not ask for NVIDIA's driver again and again.** NVIDIA's
    package has a rule that loads the driver's other modules whenever the
    driver appears. With the card given away the driver finds none and
    goes, and loading them makes it appear again: five times a second,
    without end. Each time a processor stands still for some 30 ms, and
    every program's sound has holes, Veda's too. A link has udev pass over
    that rule, on Ubuntu
    `sudo ln -s /dev/null /etc/udev/rules.d/71-nvidia.rules`, then
    `sudo udevadm control --reload`. `sudo journalctl -kf` then shows no
    more lines of `NVRM: No NVIDIA devices probed`.
  * **This user may open its IOMMU group**, `/dev/vfio/GROUP`, which is
    root's: a file `/etc/udev/rules.d/70-veda-vfio.rules` of
    `SUBSYSTEM=="vfio", TAG+="uaccess"`, then
    `sudo udevadm control --reload` and `sudo udevadm trigger`.
  * **This user may lock the machine's memory**, as QEMU locks what Veda
    maps for the device (all of the machine's, until Veda gives the device
    to a virtual machine of its own): a file
    `/etc/systemd/system/user@.service.d/veda-memlock.conf` of `[Service]`
    and `LimitMEMLOCK=infinity`, which holds from the next login.
  * **Linux takes a mapping for every page of the machine's memory.** Veda
    maps a guest's memory for its devices a page at a time, QEMU passes
    each page on as a mapping of its own, and Linux takes 65535 of them
    for a program (256 MiB) unless told otherwise: a line
    `options vfio_iommu_type1 dma_entry_limit=16777216` in
    `/etc/modprobe.d/veda-vfio.conf`, and for now
    `echo 16777216 | sudo tee /sys/module/vfio_iommu_type1/parameters/dma_entry_limit`.
    Past the limit the device's DMA reaches nothing (the card's own
    firmware then fails to start, for one), and QEMU says so a line a
    page. A PC has no such limit: there Veda's tables are the IOMMU's.

  To undo it, remove the three files, the link and the line in
  `/etc/initramfs-tools/modules` (or dracut's file), run
  `sudo update-initramfs -u` and restart. `--pci-host` says which of
  these is missing, except the link.
* **Home directory.** It is kept across builds and runs on its own disk,
  `target/veda/home.img`, until `--fresh-home`; `shot`, `script` and
  `test` use a fresh one (`test-home.img` in `$VEDA_OUT`). A new disk is
  a gigabyte (a file that takes room on this computer as it is written). A
  disk made before is kept as it was, and a home on it that an older Veda
  made is moved to today's format as Veda starts
  ([The file system](FILESYSTEM.md#moving-an-older-home)):
  `--fresh-home` makes a new one.
* **Kernel command line.** `run=NAME` has `init` start `/system/bin/NAME`
  after the system services, the quickest way to try an application
  (`run=NAME:ARG1,ARG2` passes arguments). `run=nettest` checks the
  Internet from inside Veda (`run=nettest:wifi,SSID,PASSWORD` joins a
  Wi-Fi network first); `driver-virtual-machine=off` starts no
  [driver VM](DRIVERVM.md); `startup-sound=off` (also in an image's
  `BOOT.CFG`) leaves out the startup sound, as the scripts that record the
  sound output or feed it to the microphone do.

## The live system

`cargo automation iso` writes a hybrid ISO image
(`automation/source/image/iso9660.rs`) that boots with UEFI from a disc,
or from a stick written by Rufus (in ISO mode) or as it is. The firmware
starts it from a FAT file system, and Rufus copies the files of an ISO 9660
one: both have the same files, whose data is in the image once. The image
boots with `live` on the kernel command line (no disk driver; `/home` in
memory), at 1920x1080 or the screen's largest mode below it, and with no
time zone, as a PC's clock keeps local time under Windows. `run --live`
boots it in QEMU from a virtual USB stick (`target/veda/stick.iso`), and so
do scripts with a `live` line, on a machine with a disk for it to leave
alone (`validation/ui/live-usb.vts`).

The agent hears and speaks in it from the start: the image has the models
of speech ([Language models](MODELS.md#speech)), which the first `iso`
fetches (964 MiB) and builds the engines for. The ISO is then about 2 GB, so
take a stick of 4 GB or more; `--no-speech` makes one of about 0.9 GB. The
loader reads the whole image into memory before the system starts, which
takes a slow stick a while: a thin line on the black screen then shows how
far it is (`validation/ui/startup-slow.vts`). The image stays in memory:
of a computer's 4 GB, one with speech leaves some 2.4 GB for everything
else, so 8 GB or more are better. `run --live --speech` tries it in QEMU.

It starts with the boot menu, which `menu=` in its `BOOT.CFG` asks for:
**Try without installing** starts it, by itself once 10 seconds have
passed without a key, and **Install Veda** starts it to be installed
([Installing Veda](INSTALLING.md)). So a script's
`live` boot takes those 10 seconds. The menu's keys are the firmware's, so
a script sends them with `qmp send-key`, as `key` waits for Veda's
keyboard (`validation/ui/live-menu.vts`), and types what the loader asks
for with `loader-type`.

**Installing in QEMU.** A script's `target-disk MIB [linux]` gives the
machine an NVMe disk to install on, in place of the home disk: new and
empty, or as a Linux leaves one, with an EFI system partition, a
partition of Linux's with data in it, free space, and a GRUB the host's
`grub-mkstandalone` builds, on the partition and in the firmware's order
(`automation/source/target.rs`). The scripts
(`validation/ui/install-*.vts`) choose *Install Veda* in the stick's
menu and work the installer's window from the keyboard; `restarted N`
waits for the restart the installer asks for, and
`qmp device_del '{"id":"stick"}'` takes the stick out, so that the next
`reset` starts what the firmware starts by itself. `expect-target-sound`
has the host's `sgdisk -v` and `fsck.vfat` check the disk's partition
table and FAT file systems, and `expect-target-kept` checks that what was
Linux's is what it was. They need `sgdisk`, `sfdisk`, `fsck.vfat` and
`grub-mkstandalone` with its modules on the build machine (Debian's and
Ubuntu's `gdisk`, `fdisk`, `dosfstools`, `grub2-common` and
`grub-efi-amd64-bin`), and are skipped without them
(`requires disk-tools`):

```sh
cargo automation scripts validation/ui/install-*.vts
```

OVMF keeps, of the firmware's boot entries, those on the devices QEMU
names in its start order, and puts them in that order at every start: the
stick first while it is in. So the installed Veda is first of the
firmware's systems, as its loader put it, once the stick is out; and a
script that needs the firmware to keep an entry whose system is gone
takes QEMU's order away first (`install-erase.vts`).

The stick keeps the logs of the last eight starts, synced every second, so
they hold what happened even when the screen showed nothing:
`VEDA/LOGS/NNNN/VEDA.TXT` (Veda's log, with Linux's console) and
`LINUX.TXT` (the driver VM's Linux's whole log, its display drivers'
debugging messages too). Its EFI system partition mounts as `VEDA` on any
computer. Scripts boot from a writable stick with `live writable` and
check its logs with `expect-stick` (`validation/ui/live-logs.vts`).

## Architectures

Veda is built for one architecture at a time: `amd64` or `arm64`, as
`--architecture` or `$VEDA_ARCHITECTURE` says, otherwise the build
machine's.

```bash
cargo automation --architecture arm64 run
```

What is built for AMD64 goes directly into `target/`, and what is built for
ARM64 into `target/arm64/`: `toolchain`, `linux`, `web`, `python`, `std` (the
programs on the standard library, which the architecture's own toolchain
compiles) and `veda`, which holds the image. So each architecture's builds are
its own, and neither disturbs the other's: both can run at once, and going
back to one builds nothing of it again.

QEMU's ARM64 machine is `virt`, with a GICv3 and its ITS, ACPI tables, an
SMMUv3 and AAVMF for its firmware (`qemu-system-arm` and `qemu-efi-aarch64`
on Debian and Ubuntu, `qemu-system-aarch64` and `edk2-aarch64` elsewhere). It
differs from QEMU's PC in two ways:

* **Speed.** On a PC, QEMU emulates the processor, EL2 included, so all of
  Veda runs, driver VM too, at a fraction of its speed, and the scripts
  whose programs keep deadlines of their own (`requires native-speed`)
  are skipped. On an ARM64 machine KVM runs it without an EL2 of its own,
  so it has no driver VM.
* **The screen.** AAVMF gives a framebuffer only for `ramfb`, which is the
  machine's memory, at 1024x768 at most. So `--resolution` goes no further,
  the driver VM has no display to drive, and the scripts that point at parts
  of the screen, which are laid out for 1280x800, are skipped.

## Scripts and tests

`cargo automation test` runs the unit tests on the host, then `systest`
inside Veda; `--ui` adds the scripts of `validation/ui/` (the desktop,
the applications and the devices; `architectures/<architecture>/`: that
machine's only) and `validation/agent/` (the script plays the agent's language model,
with a microphone fed from the host by `testmic`). Those in
`validation/real/`, run by hand, use the real Internet, real models on
the computer, or a service's model with its key in `ANTHROPIC_API_KEY`
([The agent](AGENT.md#testing)).

A script (`.vts`) drives QEMU and checks the log and the screen, as its
opening comment says. `automation/source/script.rs` documents the
language, such as how a `wait-serial` matches lines after a `checkpoint`
and how `shot` waits (three seconds at most) for the screen to settle.
Scripts are checked whole before anything is built: a wrong line fails
the run, with its number.

* **Resets.** `reset` restarts the machine as a PC does, its memory kept,
  and fails if Veda's loader does not start again, saying what the
  firmware printed and where each processor is. QEMU's loader blanks, at
  every reset, the page from which OVMF before edk2's e4f99a8554 reads a
  processor count and a memory map (`blank_at_reset`,
  `automation/source/architectures/amd64/qemu.rs`).
* **Outputs.** `shot`, `script` and `test` save the serial console (the
  kernel's log and every program's `println!`) to
  `target/veda/serial.log`, and headless runs' sound to
  `target/veda/audio.wav`, where `expect-audio-gapless` fails on digital
  silence over 20 ms, as when a driver falls behind. A script's paths are
  relative to the repository; those under `target/veda/` follow
  `$VEDA_OUT`. `scripts` and `test` write the system's image once
  (`target/veda/system/veda.img`), and each machine boots a qcow2 overlay
  of it (`boot.qcow2` in its `$VEDA_OUT`). What a script's run says goes to
  `target/veda/test-logs/`, at the script's path in the repository
  (`validation/ui/lock.vts.log`), as scripts of different directories
  share file names; the serial console of one that fails is kept beside it
  (`lock.vts.serial.log`).
* **Deadlines.** A script of `test --ui` is killed, with its QEMU, past
  four times its last run (at least five minutes).
* **The network.** The network cards' scripts check it against a server on
  the host (`nettest local`, `automation/source/hostweb.rs`), without the
  Internet.
* **Linux programs.** Their script says `requires linux-programs`, and
  is skipped where they are not built: they need the driver VM's
  toolchain (`cargo automation linux`), on AMD64.
* **Python.** Its script says `requires python`, and is skipped where
  Python is not built; CPython's own tests run inside Veda in an image
  built with `--python-tests` ([Python on Veda](PYTHON.md#tests)).
* **Speed.** A script whose programs keep deadlines of their own (the
  agent's for an application to start, a call to the renderer) says
  `requires native-speed`, and is skipped where QEMU emulates the
  processors, many times slower than KVM runs them: ARM64's on a PC, or a
  PC's without KVM.
* **The browser.** Its scripts say `requires web`, and are skipped where
  the web engine is not built. `web-server` serves the host's test pages
  (`/page`, `/second`, `/zone`, `/cookie`, `/scripts`, in
  `automation/source/hostweb.rs`)
  at `{web}`, which the command line, typed text and the agent's calls
  name.
* **NVIDIA's driver.** No script fetches it from NVIDIA. `{driver}` in a
  script's command line stands for the options that have the compute
  service fetch a stand-in from the host's web server instead (the script
  says `web-server`): a small file in the installer's format, made by
  `automation/source/drivertest.rs`, which the service checks and reads as
  it does NVIDIA's ([NVIDIA's cards](NVIDIA.md#testing)).
* **Continuous integration.** GitHub's runners build Veda for each
  architecture and run
  `cargo automation test --net none --cmdline driver-virtual-machine=off`
  for every push and every pull request from a fork
  (`.github/workflows/ci.yml`, `architecture.yml`). They have KVM but cannot
  run the driver VM, which on AMD64 needs VT-x or AMD-V nested in KVM and on
  ARM64 would take too long under QEMU's emulator: Veda boots without it and
  without a network, so `systest` leaves out its checks of the network, as on any
  machine without one, and the GUI and agent scripts are left to
  `test --ui`. Beside the tests they run `cargo automation clippy`, without
  the browser's program, as the web engine is not built there, and with the
  release of Rust that the toolchain's port pins, not the newest, which
  builds the tests: a new release's new lints would fail code that nobody
  changed. The heavy builds (the toolchain, the driver VM's Linux and Mesa)
  are made there once for their ports, which takes hours, and kept in the
  workflow's cache.

```bash
cargo automation script documentation/screenshots.vts                         # the README's screenshots
cargo automation script documentation/modes.vts                               # the two under Two ways to work: Desktop Mode and Agentic Mode
cargo automation script documentation/models.vts --smp 8                      # Settings', on the Language model page
cargo automation script documentation/interceptor.vts --resolution 1920x1200  # Interceptor's: scale it to 1280x800
cargo automation script documentation/browser.vts                             # the browser's, on www.vedaos.org (the web engine built)
```

Where QEMU has the 3D GPU, `test` also runs the OpenGL ES tests on the
host's GPU through the system's virglrenderer (`libvirglrenderer1` on
Debian and Ubuntu); once the driver VM's Linux is built, also through
Veda's renderer, on softpipe, on Mesa's virgl over `virgl_test_server`
(`virgl-server`), and on the machine's Intel GPU if it has one. The memory
they take is filled first (`MALLOC_PERTURB_=85`, for glibc), so that what
the renderer or Mesa reads of it unset is wrong every time. By hand:

```bash
GL_TEST_BACKEND=virgl cargo test -p gl                      # on the host's GPU (desktop OpenGL)
GL_TEST_HOST=gles GL_TEST_BACKEND=virgl cargo test -p gl   # ... on OpenGL ES
GL_TEST_RENDERNODE=/dev/dri/renderD129 GL_TEST_BACKEND=virgl cargo test -p gl   # ... on another GPU
GL_TEST_BACKEND=gallium cargo test -p gl                    # through Veda's renderer on softpipe
VR_DEPTH_LOW=1 GL_TEST_BACKEND=gallium cargo test -p gl     # ... with depth kept as on iris
GL_TEST_BACKEND=gallium GL_GALLIUM_DEVICE=iris cargo test -p gl -p interceptor   # ... on an Intel GPU
GL_GALLIUM_DEVICE=iris cargo test -p interceptor             # Interceptor's game: world, drivers, sounds, pictures
GL_TEST_BACKEND=gallium GL_GALLIUM_DEVICE=iris cargo test -p gl --release bench_page_frames -- --ignored --nocapture   # a page's frames, read back or drawn in place
```

On an Intel GPU, the tests of memory from outside (a page drawn into its
memory file, which another context samples) give the GPU memory files as
dma-bufs through `/dev/udmabuf`, as the driver VM gives it Veda's memory;
without access to it they are skipped.

Interceptor's game tests save pictures and sounds to the directory
`INTERCEPTOR_SHOTS` or another variable of
`validation/unit/applications/interceptor/tests/` names.

## Reading the logs

In Veda's Terminal, `dmesg TEXT` shows the log's lines that contain TEXT.
Displays, GPUs, input, USB, networks and a PC's sound are Linux's, in the
driver VM; its log comes in Veda's (`driver-virtual-machine: linux:`).

| Startup line | Says |
|--------------|------|
| `boot: the loader cleared the screen in N ms; ...` | How long it took, with the framebuffer's memory type (uncached by the firmware, write-combining for the loader) |
| `boot: the firmware's screen modes: ..., 1920x1200 (chosen), ...` | The mode chosen, of the display's shape where the firmware gives its EDID |
| `device-manager: coming: the display's driver: ...; sound: ...` | What the window system and the audio service wait for, or `none` |
| `compositor: the splash fades in (...)` | The display driver's first picture, or `... did not show its first picture in 20 s` |
| `compositor: the desktop appears (...)` | After `the shell did not say the desktop may appear` if the startup sound was late |
| `compositor: desktop shown after N ms (...)` | From the window system's start: time black, the splash (at least 2.1 s), frame rate, and frames: in the firmware's framebuffer or a driver's flips (as many as vertical blanks: none missed), by the GPU or the processor |
| `compositor: frames are drawn by the GPU (...)` | The GPU took over, or `frames stay with the processor:` why not |
| `accounts: N account(s)` | The accounts read (`made the first account, ...` on a new home); then `accounts: NAME signed in (session N)` and `init: session N began: NAME (user UID)` |
| `lock: ready` | Then `lock: unlocked (no password is set)` as the window system starts locked, for a computer whose one account has no password, or `lock: the screen is locked` and the lock screen asks for one |
| `lock: the screen locks after N minutes without input` | The idle timeout the window system was told (or `... does not lock for want of input`); `compositor: no input for N s: the screen locks` when it does |
| `screensaver: ready (...)` | The screensaver chosen and the time it starts after; then `screensaver: the screensaver starts after N minutes without input` as the window system is told, `compositor: no input for N s: the screensaver starts` when it does, and `screensaver: showing NAME` |
| `shell: startup sound: playing` | The sound started, or why not |

Linux's first commit kept the firmware's setup if it logs
`keeping the firmware's pipe bpp 24` and no
`PPS 0 turn panel power off`. The startup's look is in
`implementation/services/compositor/source/startup.rs`, its sound in
`implementation/generation/components/music/source/songs/startup.rs`.

| `dmesg` | Shows |
|---------|-------|
| `driver-virtual-machine` | Linux and Veda's drivers for Linux (the display `kms` drives, its mode, whether it copies or scales the compositor's pictures; the GPU `gpu` serves; what `input` and `net` attach), and what the monitor gives the guest: GPIO pins, the firmware's variables and tables (`... comes with the firmware's NHLT`), an Intel GPU's OpRegion and host bridge |
| `compositor` | The display attaching |
| `snd_hda`, `cs35l41`, `alsa` | Linux's sound controllers and codecs; a laptop's speaker amplifiers; Veda's sound driver for Linux (the card, underruns, the device it records) |
| `device-manager` | What went wrong as the ACPI tables' code ran (`device-manager: acpi: N fault(s) as ...`: QEMU's asks an I/O port for its processors and the HPET for itself, which it does not get), the tables (`acpi: N tables, ...`), each driver's device's devices in them (`acpi: 00:1e.3 is \_SB.PC00.SPI1, ...`), and `gpio:` a controller's register windows, the pads set up for drivers and the pins that interrupt |

`cargo automation acpi DIR` runs the device manager's own code
(`device_manager::acpi`) on the host over a PC's ACPI tables (`sudo cp -r
/sys/firmware/acpi/tables DIR`): the PCI root bridges' windows (where the
device manager places BARs the firmware left unplaced), what the motherboard
reserves, and each root bus function's ACPI device, INTx route and devices
below it. The firmware's variables read as zeros unless set with `--set
NAME=VALUE`, so devices they enable may be missing; PCI configuration space
comes from `DIR/pci/BB:DD.F` files (copies of `/sys/bus/pci/devices/*/config`,
whole as root), else from this machine.

`cargo automation nvidia FILE` reads NVIDIA's installer on the host with
the code the compute service reads it with, without running it: whether
it is the file Veda fetches by, what the service keeps of it, and what
the kept libraries need and name ([NVIDIA](NVIDIA.md#nvidias-installer-itself)).
The file is fetched by a person, under NVIDIA's licence; no build or test
fetches it.

## Builds

> [!IMPORTANT]
> In a new checkout, run a `cargo automation` command (such as
> `doctor`) before Cargo itself (`cargo test -p ...`, rust-analyzer).
> Every command but `help` and `clean` has Cargo build the crates among the
> ports (smoltcp, zune-jpeg, tokio and others: "Crates" in
> `implementation/ports/README.md`) as patched; until then, Cargo builds
> their releases.

* **Generated media.** A generator in `implementation/generation/` runs
  when its executable (with every library it uses) has changed. It
  writes into `target/generated/<generator>/` (in `$CARGO_TARGET_DIR`),
  lists what it wrote in its `.manifest`, which the image is packed
  from, and removes anything else there.
* **Builds side by side.** Give each its own `CARGO_TARGET_DIR` (Cargo's
  output, `std` and `arm64/std` among it, and the generated media) and
  `VEDA_OUT` (image, serial log, screenshots):
  `export CARGO_TARGET_DIR=target/agent-x VEDA_OUT=target/agent-x/veda`.
  One for AMD64 and one for ARM64 need neither: they are
  [apart already](#architectures).
  A build waits, saying so, for what they share: the toolchain
  (`target/toolchain`, which image builds add to), the driver VM's Linux
  and Mesa (`target/linux`), and a target directory's generated media.
  The heavy builds (`toolchain`, `linux` and `web`), each sized for the
  whole machine, also take turns across every checkout, worktrees
  included, whatever directories they build in: one waits, saying so,
  while another runs (`$XDG_RUNTIME_DIR/veda/heavy-builds.lock`).
* **The loader comes last.** It is built with the kernel in it and with the
  name of the build that its system image is of
  ([Boot](ARCHITECTURE.md#boot)), which only `cargo automation` gives it.
  One that Cargo builds by itself has no kernel, and is there to be checked
  (`.cargo/config.toml`).
* **No paths or names of the build machine.** Programs name the checkout,
  Cargo's home and the target directory `/veda`, `/cargo` and
  `/veda/target` (`--remap-path-prefix` through Cargo's configuration, so a
  build by hand compiles again; `-ffile-prefix-map` for C). What the ports'
  builds make names its sources from the build's own directory
  (`PREFIX_MAP` in `implementation/ports/build.sh`, and in `libraries.sh`
  for the web engine, Python, curl and the engines that run models;
  `linux/build.sh` does the same for the driver VM's libraries and
  NVIDIA's modules). The driver VM's kernel and NVIDIA's modules, which say
  who built them on which computer, say `veda@veda`. So this finds nothing:
  `strings target/veda/veda.img | grep -F -e "$HOME" -e "$(whoami)@$(uname -n)"`.
  Every build of an image checks that (`automation/source/leaks.rs`): it
  fails if a file in the image names the home directory, the checkout,
  Cargo's home, the target directory, or the user and the computer
  (`USER@COMPUTER`), and says which file, with what it names. A part built
  before its script kept them out has to be built again; anything else is a
  leak to fix, where it comes from. Compressed data is not looked into: of
  AMD64's kernel, the check sees the version alone.

## The system image

`cargo automation build` puts these into the initrd, mounted at
`/system`:

| Source | Installed as |
|--------|--------------|
| The programs in `PROGRAMS` (`automation/source/components.rs`), without the symbols that `target/x86_64-unknown-linux-musl/` (on `runtime` alone), `target/x86_64-unknown-none/` (on it, soft-float: Linux compatibility, which leaves the vector registers to the Linux program it runs), `target/std/x86_64-unknown-veda/` (on the standard library) and `target/std/dynamic/x86_64-unknown-veda/` (on it, linked dynamically) keep | `/system/bin/<name>` |
| `validation/linux`'s Linux programs, by Linux's toolchains, and the Linux roots of those linked dynamically: the dynamic linkers and C libraries they load ([Linux programs on Veda](LINUX.md#tests)) | `/system/tests/linux/` |
| The name of the build, a digest of the kernel and of the image's files, which the loader compares with its own | `/system/etc/build` |
| The loader, with the kernel in it, for the installer to put on a disk | `/system/installer/loader.efi` |
| `LICENSE` (the GPL, version 3) | `/system/LICENSE.txt` |
| The licence texts of what the image has of others' (as each part's release has them: the toolchain's, curl's, the driver VM's and the web engine's `licences` stages, the firmware lists' licences, the crates' packages), each port's `SOURCE`, and `README`, the list of the parts that Settings shows on its About page (`automation/source/notices.rs`) | `/system/licences/` |
| The fonts and their licence, `implementation/ports/fonts/` | `/system/fonts/` |
| The manifests, `implementation/applications/<name>/<name>.app` | `/system/apps/<name>.app` |
| What the generators' manifests list | `/system/<same relative path>` |
| `validation/c/*.c` and `*.cc`, by the cross toolchain (also as `<name>-pie` and `<name>-dynamic`), for `systest` and the scripts; the shared libraries they load, `validation/c/shared` | `/system/tests/c/<name>`; `/system/tests/c/lib/lib<name>.so` |
| `validation/rust/*.rs`, by the toolchain's Rust (also as `<name>-fixed` and `<name>-dynamic`), the same; the libraries they load, `validation/rust/shared` | `/system/tests/rust/<name>`; `/system/tests/rust/lib/lib<name>.so` |
| The system's shared libraries ([Linking and loading](LINKING.md)), without the symbols linking does not read: the C library's shared object, which is the dynamic linker, and GCC's runtime's | `/system/lib/libc.so`; `/system/lib/libgcc_s.so.1`, `libstdc++.so.6`, `libatomic.so.1` |
| The native C toolchain, `target/toolchain/native/system` | `/system/bin/gcc` ..., `/system/include`, `/system/lib`, `/system/libexec` |
| Python, once built (`target/python`): the interpreter (also as `python3.15` and `python`) and its standard library; its tests in an image built with `--python-tests`; `validation/python`, for `systest` and the scripts | `/system/bin/python3`, `/system/lib/python3.15/`; `/system/lib/python3.15/test/`; `/system/tests/python/` |
| The engines that run models, once built (`target/models`) ([Language models](MODELS.md#the-engine)); with `--speech`, the models of the voice and the listener; the file that stands for them, for the scripts | `/system/models/llama-server`, `/system/models/transcribe-stdio`, `/system/models/gpu/`; `/system/models/speech/`; `/system/tests/speech/` |
| With `--anthropic-key` and `--openai-key`, the keys, which the agent alone reads; and one that was made up, for the scripts | `/system/.private/agent/`; `/system/.private/agent/tests/` |
| The databases Linux keeps in `/etc`: `passwd` and `group` (the first account) and `services` (IANA's registry, from the `iana-etc` port) | `/system/etc/` |
| The system's repository (`automation/source/packages.rs`): its index, signed and offering nothing yet; its configuration, with the public key the index is checked against; what the system provides (`veda` at its version) | `/system/packages/index.vidx`, `/system/etc/packages/repositories/system.repo`, `/system/etc/packages/provides` |
| The tests' repositories, signed by a key whose secret is no secret, with their public key; their packages hold the C test program `hello`, and the Calculator's program as an application's (`apps`) | `/system/tests/packages/` |
| The certificate authorities OpenSSL trusts (Mozilla's list, from the `ca-certificates` port), once curl, the web engine or Python is built | `/system/etc/ssl/cert.pem` |
| curl, once built (`target/toolchain/curl`): the program, libcurl (by its soname, and the linker script `-lcurl` links) and its interface; `validation/curl/checks.c`, linked with libcurl, for `systest` ([curl on Veda](CURL.md)) | `/system/bin/curl`, `/system/lib/libcurl.so.4`, `/system/lib/libcurl.so`, `/system/include/curl/`; `/system/tests/curl/checks` |
| `media-decoder`, the video decoder (its Rust half, the C shim, FFmpeg, dav1d), and the libraries' `checkasm` programs | `/system/bin/media-decoder`, `/system/tests/media/` |
| `validation/fakedec/clips/*`, for the stand-in decoder | `/system/tests/videos/fake/` |
| The driver VM's Linux, once built: its kernel (a bzImage on AMD64) and the programs of `implementation/guests/linux/` | `/system/linux/kernel`, `/system/linux/initramfs.cpio` |

As a new home starts, the image's `samples/` is copied into the first
account's home (`/system/samples/Pictures/x.png` → `/home/user/Pictures/x.png`). Images
leave out their free space (sparse files); the boot partition holds its
files and the 64 MiB a stick's logs may take.

**The repository's key.** The system's repository is signed by a release's
key, whose secret key file `VEDA_REPOSITORY_KEY` names when a release is
built, or else by the build machine's own, made at its first build in
`target/packages/repository.key` and kept there, so that its images are
the same from one build to the next; `doctor` says which
([Packages](PACKAGES.md#the-system-images-repository)).

## Writing an application

Applications are programs on Rust's standard library, with Veda's
libraries ([Rust on Veda](RUST.md)).

1. Create a crate in `implementation/applications/<name>`, and add it to
   the workspace's `members` in `Cargo.toml` and to `PROGRAMS` in
   `automation/source/components.rs`, as `Program::std("<name>")`.
2. Its `Cargo.toml` depends on `runtime`, `abi`, `ui` and others as needed.
   Its program is in `source/`, where Cargo does not look unless told:

   ```toml
   [[bin]]
   name = "<name>"
   path = "source/main.rs"
   ```

   What it decides apart from its window, tested on the host, is its
   library, `source/library.rs` beside `source/main.rs` rather than a crate of
   its own, with `runtime` on Veda's targets alone
   ([Library crates](CODING.md#library-crates)).

3. Write `source/main.rs`:

   ```rust
   struct MyApp { /* state */ }

   impl ui::App for MyApp {
       fn update(&mut self, ui: &mut ui::Ui) {
           // Draw and handle input for one frame. ui.rect() is the client area.
           let r = ui.rect().centered(200, 40);
           if ui.primary_button(r, "Hello") { /* ... */ }
       }
   }

   fn main() {
       let mut spec = ui::WindowSpec::new("My App", 800, 560);
       spec.app_id = "myapp".into();
       std::process::exit(ui::run(spec, MyApp { }));
   }
   ```

4. Add a manifest for the start menu, `<name>.app` beside `Cargo.toml`.
   `icon` names a vector icon (`ui::Icon::by_name`); `pinned=true` puts
   the application in the start menu's pinned grid, and `taskbar=true`
   keeps it on the taskbar when it is not running:

   ```text
   name=My App
   exe=/system/bin/myapp
   icon=document
   category=Accessories
   description=What it does
   actions=open_file(path), save([path])
   pinned=false
   taskbar=false
   ```

5. Make it agent-compatible with `App::agent_info` (a summary, and the
   actions with their risk, `.foreground()` on those that are for the user
   to see), `App::agent_state` (what the window shows, as JSON) and
   `App::agent_invoke` (runs an action through the keyboard's and mouse's
   code); `ui::run` registers it with the agent, and runs it in the
   background when the agent starts it so. The manifest's `actions` list
   the same actions, for a model that has not seen it run. See
   [The agent](AGENT.md#making-an-application-agent-compatible).

### The `ui` toolkit

* **Immediate mode.** Widgets take explicit `Rect`s and return their
  interaction (`button` → `bool`, `text_input` → `TextInputResponse`,
  `list` → `ListResponse`, `menu_bar` → the chosen item, ...);
  `gfx::Rect` has `split_top/left/right/bottom`, `inset` and `centered`.
* **Drawing and input.** `ui.canvas` is a `gfx::Canvas` for custom
  drawing, `ui.ctx.text` draws text, and `ui.input` holds the frame's
  pointer, buttons, keys (`proto::input::keys`), typed text and scroll.
* **Frames** are drawn when events arrive, and once more after a frame
  that handled input (which may have changed what that frame drew before
  it was handled); `ui.repaint_at(deadline_ns)` or `ui.repaint()` asks for
  more. A frame is drawn whole, and what it
  changed of the one on the screen is found by comparing them. A picture
  that changes on its own (a web page) is a subsurface of the window
  (`proto::display`), which its client presents apart from the window's
  frames: a frame shows it with `ui.subsurface(id, rect, background)`,
  in a window that paints every pixel itself (`App::paints_every_pixel`).
  The window's buffer is kept transparent there but for what the frame
  draws over it (the canvas notes that, `Canvas::track`), which the
  compositor blends over it: each buffer is erased again only where
  something was drawn over the subsurface when it was drawn last, and
  only that is compared and presented, so the window's frames cost what
  is drawn over the subsurface, and the subsurface's frames none of the
  window's. That is so of the first subsurface a frame shows; the place
  of any other is erased whole each frame, and blended over whole.
* **The window.** `ui.set_title`, `ui.window_state()`,
  `ui.set_window_state` (maximise, minimise, full screen), `ui.activate()`
  (to the front), `ui.close_window()`.
* **In the background.** When the agent starts an application for work
  the user need not watch, `ui::run` runs it headless
  (`ui::window::start_headless`): the same code, configured and drawing as
  ever, but its window is not on the screen, and its frames are
  acknowledged a few times a second while the agent's window previews it,
  once a second at most otherwise. Nothing in the
  application needs to know; `App::close_requested` decides, as for the
  user, whether it may close when the agent is done with it, so one that
  would lose work asks there, where the user finds it on the taskbar.
* **Players** of music or videos take the media keys (Play/Pause, Play,
  Pause, Stop, Next, Previous) as Linux's desktops and Windows give them,
  whichever window is in front: `App::media` says what the application
  plays (`None` while it has nothing to play, else playing or paused),
  which `ui::run` tells the window system as it changes, and
  `App::media_key` takes a key, between frames, so that a player minimised,
  in the background or behind the lock still answers. Music and Videos
  do.
* **Long-running work** must not block `update`: give it to a
  `std::thread` (which sets its priority with
  `runtime::thread::set_priority`) through a `std::sync::mpsc` channel, and
  have it signal an `Event` the window waits on (`App::wait_handles`), as
  `implementation/applications/paint/source/files.rs` does.
* **Files.** Small ones of the application's own (settings, state) go
  through `std::fs` and `apps_common::store` (reads within a limit,
  replacement in one step). Pictures, music and other large ones go
  through `files::Fs::connect()` (whole files in shared memory, bounded
  or mapped; listings of any size; trees copied, moved and removed with
  their progress; a deadline on every call), or the protocol,
  `proto::vfs::Client` on `proto::connect(proto::vfs::NAME)`
  (`read_file` returns a VMO and a length).
* **Other programs** start through `proto::launcher::Client` (`launch`,
  `launch_app`).
* **Without the toolkit,** games and other full-screen renderers use
  `ui::window::Window`: `begin_frame()` returns a `Canvas` for the back
  buffer, `present()` shows it, `poll_events()` returns `WindowEvent`s,
  and `can_draw()` says when the compositor is ready for the next frame;
  after `triple_buffer()`, a frame may be drawn while the last is still on
  its way, and presented once `can_draw()` says so.

### Programs on `runtime` alone

Services and drivers that the standard library stands on, that drive
hardware or that must answer in time are `no_std` programs on `runtime`
(`Program::native`). Their `Cargo.toml` has `build` as a build
dependency, the build script they share, which gives the linker their
options, in `[package]`
(`build = "../../libraries/build/source/program.rs"` from
`implementation/services/<name>`), and a `[[bin]]` whose `path` is
`source/main.rs`. `source/main.rs` starts with `#![no_std]`,
`#![no_main]`, `extern crate alloc;` and `runtime::entry!(main);` (a
`main` returning `()`, an `i32` or a `Result`). They log with
`runtime::println!`.

### Programs in C and on Rust's standard library

Both are static ELF executables on the C library (musl) that run from the
Terminal like any command. GCC compiles C inside Veda, or on the
development machine as the cross compiler (`<target>-gcc` for the
architecture's C target); the
toolchain's Rust compiles for Veda's target (`x86_64-unknown-veda` on
AMD64), and the cross compiler links ([C on Veda](C.md),
[Rust on Veda](RUST.md), which covers Cargo too).

```bash
target/toolchain/cross/bin/x86_64-veda-gcc -O2 -Wall -o hello hello.c
target/toolchain/rust/bin/rustc --edition 2024 --target x86_64-unknown-veda -C linker=target/toolchain/cross/bin/x86_64-veda-gcc -O -o hello hello.rs
```

For ARM64 the toolchain is in `target/arm64/toolchain`, and the compilers
are `aarch64-veda-gcc` and `aarch64-unknown-veda`.

A program that loads libraries at run time is linked dynamically instead,
with the C library's shared object: in C with `-fPIE -pie`, in Rust with
`-C target-feature=-crt-static`, and, for a program of the image's, as a
`Program::dynamic("<name>")` ([Linking and loading](LINKING.md)).

### Programs in Python

A script runs with `python3`, or as a program of its own when its first
line names the interpreter (`#!/system/bin/python3`), in images built
once Python is ([Python on Veda](PYTHON.md)). Packages of pure Python
install into a virtual environment (`python3 -m venv`) with its pip.

### Videos and its decoder

Videos (`implementation/applications/videos`) is a `ui` application;
its library, tested on the host, has its playback, clock, pacing,
choice of pictures, skipping, layout and memory, and the audio output that
outlives the audio service, which Music shares. It speaks `proto::media`
with its decoder (a heartbeat, a frame pool, a sound ring).

The decoder, `implementation/services/media-decoder`, is a C program: its Rust
half, built for the bare target (`x86_64-unknown-none` on AMD64), is
linked with its C shim, FFmpeg and dav1d by the cross compiler
(`media_decoder()` in `automation/source/toolchain.rs`), once `toolchain` has
built the media libraries (`doctor` says whether it has). Scripts that
need it say `requires media`. Without it, `validation/fakedec` stands
in: `videos --decoder /system/bin/fakedec FILE` plays a text file of
`/system/tests/videos/fake` (`validation/fakedec/source/clip.rs`) as a
timecode and a tone, crashing, hanging or falling behind when the clip
asks (`validation/ui/videos-fake.vts`).

`implementation/generation/components/videos` makes the sample videos
(`samples/Videos`, copied to `~/Videos`) with rav1e (AV1, on the build
machine only) and a FLAC encoder of its own, and writes
`/system/tests/videos/Countdown.md5`, every picture's MD5, for `systest`
to check the decoder against, with a truncated copy for the error
scripts. `VIDEOGEN_PREVIEW=DIR` adds PNGs of what was drawn and decoded.

## Performance notes

QEMU runs Veda on KVM where the host has it, and otherwise on its TCG
emulator, several times slower than native code. Keep per-frame work
proportional to what changed, avoid per-pixel floating point in hot loops,
and render 3D scenes at a modest internal resolution. The rules for hot
loops are in [Coding conventions](CODING.md#performance).
