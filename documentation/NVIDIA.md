<!-- SPDX-FileCopyrightText: © 2026 Vahid Mohammadi -->
<!-- SPDX-License-Identifier: GPL-3.0-only -->

# NVIDIA's graphics cards and CUDA

How Veda computes on NVIDIA's graphics cards: which cards, NVIDIA's own
driver in a virtual machine of its own (the GPU VM), how the driver gets
onto the computer, how a program runs on a card, who may do what, what is
not there yet, and the tests.

**Contents:** [Where it stands](#where-it-stands) · [Components](#components) · [For a person](#for-a-person) · [The parts](#the-parts) · [The cards](#the-cards) · [The driver](#the-driver) · [The GPU VM](#the-gpu-vm) · [Programs](#programs) · [Who may do what](#who-may-do-what) · [What is trusted](#what-is-trusted) · [Limits](#limits) · [Testing](#testing)

## Where it stands

Everything here but the driver itself runs and is tested in QEMU, on a
machine with no card: finding the cards, fetching and checking the
driver's files, the GPU VM, programs in it with their files and their
terminal, the C library and GCC's libraries that programs built for Linux
are linked against, stopping, removing.

* **The driver on a card** has run on one, by hand: the build machine's
  RTX 3060 (a laptop's, chip 176, Ampere), given to QEMU and by Veda to
  its GPU VM ([Testing](#on-a-card)). The GPU VM loaded NVIDIA's kernel
  modules, the driver started the card on its firmware (620.73.04), and
  NVIDIA's own `nvidia-smi` and CUDA programs ran on it: a language model
  answers there at 51 to 56 tokens a second ([Models](MODELS.md)). No
  test repeats it, as a test machine has no card: the tests use stand-ins
  for NVIDIA's programs and libraries, and nothing of NVIDIA's is fetched
  without a person's agreement to its licence. No other card has been
  tried, and Veda has not run on a PC with one outside QEMU.

NVIDIA's installer itself has been read, on the build machine, by the
code the service reads it with ([Testing](#testing)): it is the file
Veda fetches by, the reader takes it to its end, it holds every file the
service keeps, and every library those files say they need is kept or the
GPU VM's own. Every symbol they ask of the C library and of GCC's is one
the GPU VM's have (the newest they ask for is glibc 2.26's), which was
checked once with `readelf`, by reading them, not by running them.

## Components

| Path | What it is |
|------|------------|
| `implementation/libraries/nvidia` | `nvidia`: what Veda knows of NVIDIA's cards that touches no hardware. Which PCI functions are graphics processors, what a chip says it is and whether the driver drives it, the driver's release (its file, size and SHA-256), and the reader of NVIDIA's installer |
| `implementation/ports/nvidia-modules` | NVIDIA's open kernel modules (`nvidia.ko`, `nvidia-uvm.ko`), built against the GPU VM's Linux |
| `implementation/ports/glibc` | the GNU C Library, which the GPU VM's programs are linked against; with GCC's runtime libraries, built by a toolchain of its own (`implementation/ports/linux/build.sh`) |
| `implementation/services/device-manager/source/gpu.rs` | the device manager's part: the cards, and the GPU VM for the compute service (`gpuvm`) |
| `implementation/services/driver-virtual-machine` | the monitor of both of Veda's virtual machines ([the driver VM](DRIVERVM.md) and, as `gpu-virtual-machine`, the GPU VM) |
| `implementation/services/compute` | `compute`, the service: the driver's files, the GPU VM's life, the programs |
| `implementation/guests/linux/compute` | `compute`, the GPU VM's program: starts the driver and the programs (`computevm`) |
| `implementation/guests/linux/files` | `guest-files`: a home or the driver's files in the GPU VM, as a file system of Linux's (FUSE) over Veda's file system protocol |
| `implementation/libraries/proto/source/compute.rs` | the protocols (`compute`, `gpuvm`, `computevm`, a program's stream) |
| `implementation/applications/gpu` | the Terminal's `gpu` command |
| `implementation/applications/settings/source/graphics.rs` | Settings → Graphics cards |
| `implementation/services/models` | the models service, whose engine for a card runs in the GPU VM, with NVIDIA's CUDA libraries it fetches itself ([Language models](MODELS.md#on-a-graphics-card)) |

## For a person

**Settings → Graphics cards** shows the cards, whether NVIDIA's driver
drives each, the driver (not here, being fetched, here) and the GPU VM.
An administrator fetches the driver there, and removes it. Fetching asks
first: the page shows where NVIDIA publishes its licence, and nothing is
fetched until the person chooses "I agree, fetch it". Where the driver
would have no card to drive, it is not offered. The driver stays after a
restart where the computer has a home disk, which the page says ([The
driver](#the-driver)).

**The Terminal's `gpu` command** does the same, and runs programs:

```text
gpu status                the cards, NVIDIA's driver and the GPU VM
gpu licence               NVIDIA's licence for the driver
gpu install               fetch the driver from NVIDIA (asks whether you agree to
                          NVIDIA's licence; --agree says you have read it and do)
gpu run PROGRAM [ARGS]    run a Linux program on the card, in this directory,
                          with the files of your home (-e NAME=VALUE sets a
                          variable of its environment)
gpu stop                  stop the GPU VM, ending the programs on it
gpu remove                remove the driver, and stop the GPU VM (-y: do not ask)
```

`gpu run` behaves as a program of Veda's does: what the program writes
comes to the terminal, what is typed goes to it, pipes and redirections
work, its exit status is the command's, and Ctrl+C interrupts it. The
first program takes a few seconds longer, while the GPU VM starts and the
driver starts the card.

The voice agent can show the Settings page. It cannot fetch the driver,
remove it, or answer the question about NVIDIA's licence: agreeing is the
person's own act.

## The parts

```text
  Settings · Terminal (`gpu`)                     (the `compute` protocol)
              │
       compute service ──── file system (`vfs`): the driver's files, a home
   the driver's files, the GPU VM's life, programs
        │ `gpuvm`                    │ `computevm`, and a stream per program
  device manager                     │
   the cards, the monitor            │
  ───────────────────────── GPU VM (Linux) ─────────────────────────
        `compute`: loads the modules, starts the cards, runs the programs
        `guest-files` (FUSE): the driver's files, read-only; the home
        NVIDIA's kernel modules  ·  NVIDIA's libraries  ·  the program
                          │  PCI, confined by the IOMMU
                     the card
```

NVIDIA's driver is two halves. The kernel modules have their source
published (MIT and GPL-2.0), and are built as a port into the system
image. The rest (the firmware a card's own processor runs, CUDA's driver
library, `nvidia-smi`) is NVIDIA's own, under NVIDIA's licence: it is no
part of Veda, is not in the image, and comes from NVIDIA to the computer
when its administrator asks for it. All of it runs in the GPU VM, a
virtual machine beside the driver VM, on Veda's hypervisor. The card
reaches that machine's memory and no other.

A CUDA program is a Linux program, and runs in the GPU VM beside the
driver, as on Linux. Veda starts it there with the person's files and
terminal; nothing of CUDA crosses into Veda.

## The cards

The device manager finds the cards at the system's start: every PCI
function that is a display controller of NVIDIA's (VGA or 3D). A card is
all the functions of its PCI device (its sound function, a USB controller
on some): they share a reset and a supply of power, and go together.

What a card is it says itself, in a register (`NV_PMC_BOOT_42`), which is
read once. By it the `nvidia` library decides whether the driver drives
the chip:

* **Driven**: Turing and later (the GeForce 16 and RTX 20 series onwards,
  and their workstation and data-centre siblings). These have the
  processor (GSP) the open kernel modules need.
* **Too old**: everything before. NVIDIA's open kernel modules do not
  drive them, and Veda says so.
* **Too new**: a chip later than the release this version of Veda has.

Nothing is decided by a list of PCI device numbers: a card released
after this version of Veda, of a family the driver drives, is driven.

Cards go to the GPU VM where one can run: on AMD64, with hardware
virtualisation and an IOMMU that confines the card to the machine's
memory. Elsewhere `gpu status` and Settings say why not.

**The card the screen is on** is not given to the GPU VM. The picture the
firmware left, which Veda draws on, is in that card's memory, and a
driver that starts the card must leave it be. NVIDIA's does where it is
told of the picture, and the GPU VM's Linux is then told (the monitor
puts it in the kernel's screen information, at the address the guest has
the card's memory). That has been tried on no computer yet, so it is not
what happens unasked: `gpu-virtual-machine.screen` on the kernel command
line gives that card too. Until then a computer whose only card of
NVIDIA's has the screen on it computes on none, and says so.

## The driver

One release, named in `nvidia::release` and the same as the kernel
modules' port (a test holds them together): the two halves of NVIDIA's
driver refuse to work with another release of each other.

**Fetching.** The service fetches NVIDIA's installer for Linux
(`NVIDIA-Linux-x86_64-VERSION-no-compat32.run`, 393 MiB) from
NVIDIA's own server, over HTTPS, and goes on from where it stopped when
the connection fails. What arrives is checked against the size and the
SHA-256 this version of Veda was built with before anything is read from
it: a file that is not the one NVIDIA published is discarded. The
service then reads the installer itself (it is never run: it is a shell
script before an archive) and keeps what the GPU VM uses:

* the firmware, for the families of cards this computer has;
* the libraries programs compute through: CUDA's driver library and what
  it compiles with (from NVVM's code, from PTX and from CUDA Tile's), the
  management library, OpenCL, the video codecs;
* `nvidia-smi` and CUDA's multi-process service;
* NVIDIA's licence, as it came.

What draws on a screen (OpenGL, Vulkan, X, Wayland) is not kept, nor ray
tracing (OptiX): the GPU VM computes. Of the 1.2 GiB the installer
unpacks to, that is 668 MiB on a computer with today's cards (625 MiB
with only cards of the GeForce 16 and RTX 20 series, whose firmware is
smaller).

**Where the files are.** Under `/home/.private/compute/driver/`, the
service's private directory ([Architecture](ARCHITECTURE.md), Private
directories), with a record of the installer they came out of and of each
file's size, by which the service knows that the driver is here, whole. On
a computer with a home disk the driver stays across restarts. Without one,
as on a live system, `/home` is in memory: the driver is fetched again
after a restart, on the person's word as the first time. The service
fetches it only where the computer has the memory for a GPU VM at all
(4 GiB) and the room for the driver. On a home disk, the disk needs room
for the files (twice the installer's size: 787 MiB for NVIDIA's), and
memory has to be free for their unpacking and Veda's own share (1.1 GiB).
Without one, memory has to be free for all of it (1.9 GiB). A computer
without is told so before anything is fetched.

**The licence.** The service fetches nothing unless the caller says the
person has read NVIDIA's licence and agrees to it. Settings and the `gpu`
command ask the person, and say so only on their answer; `gpu licence`
and the page show the licence before. Veda agrees to nothing for anyone.

**Removing** stops the GPU VM, ends the programs on it, and deletes the
files. The kernel modules stay in the image, and do nothing without the
rest.

## The GPU VM

It does not run until a program is to. For the first program the service
asks the device manager for it, with the memory and processors it is to
have:

* **Memory**: half the computer's, no more than what is free but for
  1 GiB, at most 32 GiB, and not less than 2 GiB (below that the computer
  cannot spare it now, and the program is refused with that reason). A
  card writes to the machine's memory without Veda in between, so the
  memory is the machine's own from its start to its end.
* **Processors**: half the computer's, at least one, at most sixteen.

Its Linux starts in about a second. Its program, `compute`, is handed the
driver's files by the service (a connection to Veda's file system that
reaches the driver's directory and nothing else, read-only), mounts them,
gives the kernel the firmware's place, loads the modules, and starts each
card. A card counts as started when the driver has brought it up, which
is when its firmware runs.

**Stopping.** When no program has run for five minutes, the service stops
the GPU VM, and its memory is Veda's again; the next program starts it
again. `gpu stop` and removing the driver stop it at once. Before it is
stopped, its program ends what still runs and has the driver stop the
cards, so that a card is left as the driver's next start expects it; then
the machine is ended and the device manager resets the cards. A GPU VM
that does not answer is ended all the same. If its Linux crashes, the
device manager starts it again when it is next asked for, and programs
that were on it end with a failure.

**What a program finds there.** The GPU VM is no Linux distribution. It
has Veda's two programs, NVIDIA's kernel modules, and what a program
built for Linux is linked against, by the names every distribution has
them under, in `/lib64`:

| | |
|---|---|
| glibc 2.44 | the dynamic linker (`/lib64/ld-linux-x86-64.so.2`), `libc.so.6`, `libm.so.6`, `libmvec.so.1`, and the libraries older programs still name (`libpthread.so.0`, `libdl.so.2`, `librt.so.1`, `libutil.so.1`), `libresolv.so.2`, `libanl.so.1` |
| GCC 16.2's runtime | `libgcc_s.so.1`, `libstdc++.so.6`, `libgomp.so.1` (OpenMP), `libatomic.so.1` |

Both are built from their authors' releases, as released, by a toolchain
made for it (`implementation/ports/linux/build.sh`); glibc is built
hardened, for Linux 5.15 and later. A program built on a Linux
distribution against a glibc of this release or an older one finds the C
library it was built for; NVIDIA's libraries come from the driver's
files, and whatever else it needs from the home it runs in.

Around them is as little as they need. `/etc` says that names are looked
up in its files and nowhere else, and names two accounts: root, and the
person whose programs run, under the name of their home. There is no
shell and none of a distribution's tools. Time is UTC.

**Locales.** glibc has two there, made from its own source by its own
`localedef`: `C.UTF-8`, which programs get, and `en_US.UTF-8`, the one
programs and scripts for Linux name themselves. Text is UTF-8 and
messages are English. Veda's own language does not reach a program as a
locale: a C library that is told of a locale it has no files for falls
back to plain ASCII, so a locale the GPU VM does not have is replaced by
`C.UTF-8`. A program that brings its own locales says where they are
(`LOCPATH`), and keeps the locale it names.

## Programs

`gpu run PROGRAM` has the service start a Linux program in the GPU VM:

* **As the person.** It runs as the account's user and group, with no
  other groups, and can gain no privileges (`no_new_privs`). The account
  is the one the registry says the caller is, whatever the caller says.
* **With the account's home, and nothing else of Veda's.** The command
  hands over a connection to the file system narrowed to the home. The
  GPU VM mounts it at the home's own path, so a path means the same file
  on both sides, and so does a symbolic link; the program starts in the
  directory the command was started in. Files are read and written
  through Veda's file system, with its permissions. What a program writes
  to a file it has open reaches that file or none: where a program of
  Veda's has put another in its place meanwhile (an editor that saves), it
  is told so (`ESTALE`).
* **In a place of its own.** Each program has its own process namespace
  (it sees no other program's processes, and whatever it leaves behind
  ends with it), and its own `/tmp` and `/dev/shm`. The driver's files
  are read-only. The channel to Veda is closed to it.
* **With NVIDIA's libraries found.** `LD_LIBRARY_PATH` names the
  directory with the names programs load them by (`libcuda.so.1`), and
  `PATH` the driver's programs, so `gpu run nvidia-smi` runs NVIDIA's.
  `HOME`, `USER` and `LOGNAME` are the account's where the command's own
  environment names none, and the locale is one the GPU VM has
  ([Locales](#the-gpu-vm)).
* **With the terminal.** Standard input, output and error travel as
  messages on one channel between the command and the program, which the
  service hands on and does not read. Ctrl+C, and the terminal closing,
  reach the program as signals; a program that ignores them is ended by
  `gpu stop`.

One account's programs run at a time: another account's are refused
while they do, as the GPU VM has one home mounted. Up to 64 programs run
at once.

## Who may do what

| | |
|---|---|
| See the cards, the driver and the GPU VM | every program |
| Fetch the driver, remove it | Settings and the Terminal, in an administrator's session |
| Run a program | a program of an account that is signed in |
| Run the engine of a language model, as a user of its own beside the accounts' programs | the models service ([Language models](MODELS.md#on-a-graphics-card)) |
| Stop the GPU VM | an administrator; an account whose programs are the only ones on it |
| Ask the device manager for the GPU VM | the compute service |
| Serve the GPU VM's side | the GPU VM's monitor |

The registry says who a caller is; `compute::policy` decides.

## What is trusted

* **NVIDIA's code runs in the GPU VM only.** The kernel modules, the
  firmware's loader and the libraries are there, behind the hypervisor;
  the card's DMA is confined to that machine's memory by the IOMMU. A
  fault in the driver ends the GPU VM, not Veda.
* **What comes from the GPU VM is not trusted.** The service and the
  command parse it with bounds; the file system serves it only the
  driver's files (to read) and the home of the account whose program it
  runs.
* **The installer is not trusted until it is the file NVIDIA published**
  (its SHA-256), and is read, never run.
* **A program in the GPU VM is the account's**, confined as above; it
  cannot become the GPU VM's root, which is what holds the cards.
* **The kernel command line is the owner's**, as the system image is: its
  options below are for testing.

## Limits

* One card has been run on, inside QEMU
  ([Where it stands](#where-it-stands)). On it the driver says two
  things of the GPU VM that Veda leaves as they are, with no harm seen:
  it finds no host bridge beside the card (the GPU VM's PCI bus has the
  card and nothing else), and it cannot read the card's configuration
  beyond its first 256 bytes.
* The GPU VM has a C library and GCC's libraries, and no more of a Linux
  distribution ([The GPU VM](#the-gpu-vm)): no shell (a program that
  runs commands through one finds none), no Python, no locales but
  `C.UTF-8` and `en_US.UTF-8`, no time zones, and no conversion between
  character sets other than Unicode's own. What else a program needs it
  brings with it, in the home.
* The card the screen is on is not computed on unless the kernel command
  line gives it, which is untried.
* The cards are for computing. Veda draws on none of NVIDIA's: its
  desktop on an NVIDIA card is the firmware's picture.
* A card's memory and how much is in use are known once the driver has
  started the card, and are some seconds old: NVIDIA's own tool is asked
  for them (`nvidia-smi`, run in the GPU VM as a user that is no one's)
  when someone asks and what it last said is five seconds old, and when
  a program on the card has ended, as the driver says them nowhere else.
* Without a home disk the driver's files (668 MiB, with today's cards)
  are fetched again after a restart ([The driver](#the-driver)).
* CUDA's libraries are kept; OptiX (ray tracing) is not, nor what shares
  a picture with OpenGL or Vulkan, nor the encryption of confidential
  computing, which needs OpenSSL.
* Programs have pipes for a terminal, not a terminal of Linux's: ones
  that ask for one (full-screen programs, a Python prompt) do not get it.
* Programs in the GPU VM have no network.
* One account at a time.
* A card is not powered down while the GPU VM is off.
* AMD64 only.

## Testing

**Without a card**, in QEMU, everything but the driver:

* `validation/ui/gpu.vts`: the `gpu` command, start to end. The service
  is told to do without a card (`compute.without-card`) and to fetch a
  stand-in for NVIDIA's installer from the test's web server (`{driver}`,
  made by `automation/source/drivertest.rs` in NVIDIA's format: the same
  reader, the same checks). It covers the refusal without the agreement,
  fetching, the driver still there after a restart, a program as its
  person in their home with their files (`validation/linux/gpujob.rs`
  checks its own surroundings), a C++ program linked dynamically against
  the GPU VM's glibc and GCC's libraries (`validation/linux/gpudynamic.cc`:
  exceptions, threads, OpenMP, its account by name, the locales, and the
  stand-ins for NVIDIA's libraries loaded by name), a program found by
  name, input and output, what a program leaves behind, Ctrl+C, the GPU VM
  stopping when idle and starting again, and removing.
* `validation/ui/settings-graphics.vts`: Settings → Graphics cards, the
  agreement (Enter alone agrees to nothing) and removal.

The kernel command line's options, for tests:

| Option | What it does |
|--------|--------------|
| `gpu-virtual-machine` | keeps a GPU VM on a computer with no card |
| `gpu-virtual-machine=off` | no GPU VM: the cards go the way of any display controller |
| `gpu-virtual-machine.memory=MIB`, `.cpus=N` | what it is given, whatever the service asks |
| `gpu-virtual-machine.screen` | gives it the card the screen is on too |
| `compute.without-card` | the service goes on as if it had a card; the GPU VM starts no driver |
| `compute.installer=URL`, `compute.size=BYTES`, `compute.sha256=HEX` | another file than NVIDIA's installer, still checked against that size and SHA-256 |
| `compute.idle=SECONDS` | how long the GPU VM runs with no program |

The parts that decide without I/O have tests on the build machine
(`cargo automation test`): the chips and the release (`nvidia`), the
installer's reader, what is kept, the record, the sizing, the policy, the
download that goes on after a failure (`compute`), the programs'
surroundings and the libraries' names (`guest-compute`), and the file
system bridge (`guest-files`).

### NVIDIA's installer itself

The tests fetch nothing of NVIDIA's. A person who has fetched the
installer (`nvidia::release` says from where), under NVIDIA's licence,
has Veda's own code read it on the build machine:

```sh
cargo automation nvidia NVIDIA-Linux-x86_64-620.73.04-no-compat32.run
```

Nothing of the file is run, and nothing is written. The command says
whether it is the file Veda fetches by (its size and SHA-256), what its
script says and its archive holds, which files the service keeps and how
much room they take, the names the GPU VM makes for each library, what
the kept files need of the GPU VM's own libraries, and which of the
installer's libraries the kept ones name and are left out, with the
reason for each. It fails where the service would refuse the file, where
the installer lacks a file Veda's list names, where a kept file needs a
library that is neither kept nor in the GPU VM's image, where more is
kept than the service reckons with, and where a kept library names one of
the installer's that Veda neither keeps nor leaves out knowingly. That
last is how a part of CUDA that is new in a release is found when the
release is taken up (CUDA Tile's compiler was), and not by the first
program that needs it.

**Moving to a later release** of the driver is changing
`nvidia::release::RELEASE` and the port `nvidia-modules` together (a test
holds them to one release), then running this command on the new
installer and deciding, for each library it does not know, whether it is
kept (`compute::keep`) or left out (`automation/source/nvidia.rs`).

### On a card

QEMU emulates no card of NVIDIA's. The build machine's own card is given
to QEMU's guest (Veda), which gives it to its GPU VM as on a PC:

```sh
cargo automation run --memory 16384 --pci-host 01:00.0
```

with the card's display function as `lspci` shows it (alone: QEMU takes
one function of those Linux keeps together, and the card's sound
function is not needed to compute), after the build machine
is set up for it once ([Developing](DEVELOPING.md): `vfio-pci` has the
card from the start, Linux takes a mapping for every page of the
machine's memory, and a restart). The machine needs the memory of a
computer that computes: the driver's files are kept in it and the GPU VM
takes half of it, so QEMU's usual 2 GiB are too few, and the service says
so. The card must not be the one the
build machine's own screen is on. In Veda, `gpu status` then shows the
card, `gpu install` fetches NVIDIA's driver, and `gpu run` starts the GPU
VM and the driver on it.

This has been done on one card, an RTX 3060 in a laptop, on 2026-12-10:
`gpu run nvidia-smi` showed the card as NVIDIA's own tool does (its
name, 6144 MiB of memory, its temperature and power), `gpu status` its
memory in use, and a language model ran on it ([Models](MODELS.md)).
What it took, beyond what QEMU's own devices had needed, is in Veda
since:

* **A card below a bridge.** A graphics card is behind a root port, on
  a bus of its own. The firmware's table of IOMMUs (the DMAR) names such
  a device only through its bridge, and the kernel took a device it did
  not find named for one behind no IOMMU. It now takes every unit the
  device may be behind (`iommu::Dmar::units_for`).
* **Its interrupt line.** NVIDIA's driver refuses a card that has no
  legacy interrupt line, though it uses none. Where the firmware says
  nothing of a bridge's own lines, a device behind it has the line the
  bridge's slot gives it on the bus above, turned by its own slot
  (`acpi::device::pci_interrupt`).
* **The card's memory**, which the GPU VM's program reads from NVIDIA's
  tool ([Limits](#limits)).

QEMU stands between two IOMMUs here, which costs what a PC does not pay:
every change to what the card may reach has QEMU walk all of it again
(a third of a second each time, with 8 GiB mapped a page at a time), so
the GPU VM takes some ten seconds longer to start.
