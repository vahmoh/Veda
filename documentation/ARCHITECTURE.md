<!-- SPDX-FileCopyrightText: © 2026 Vahid Mohammadi -->
<!-- SPDX-License-Identifier: GPL-3.0-only -->

# Veda architecture

Veda is an operating system for AMD64 (x86-64) and ARM64 (AArch64), built
around a capability-based microkernel. The kernel implements only
isolation, scheduling, memory management and inter-process communication;
drivers, file systems, the window system and every application are
user-space processes that talk over kernel channels. This document describes the parts, how they talk and
who may call what, and links to each subsystem's own document.

**Contents:**

- **The core:** [Boot](#boot), [The kernel](#the-kernel),
  [User space](#user-space), [Accounts](#accounts)
- **Devices and data:** [Devices](#devices),
  [Storage and files](#storage-and-files), [Networking](#networking),
  [Packages](#packages)
- **Graphics:** [The window system](#the-window-system),
  [Displays and GPUs](#displays-and-gpus),
  [The shell](#the-shell), [The lock screen](#the-lock-screen),
  [The screensaver](#the-screensaver),
  [Graphics and the toolkit](#graphics-and-the-toolkit),
  [OpenGL ES and the GPU](#opengl-es-and-the-gpu)
- **Media and applications:** [Audio](#audio), [Video](#video),
  [Applications](#applications), [The voice agent](#the-voice-agent)
- **The code:** [Testing](#testing), [Architectures](#architectures),
  [Repository layout](#repository-layout)

## Boot

1. The firmware (under QEMU, OVMF on AMD64 and AAVMF on ARM64) loads the
   loader (`implementation/bootloader/`), an EFI program that the kernel is
   built into, from UEFI's boot path for the architecture
   (`\EFI\BOOT\BOOTX64.EFI` on AMD64, `\EFI\BOOT\BOOTAA64.EFI` on ARM64) on
   the EFI system partition; an installed Veda's, from its own boot entry
   (`\EFI\veda\vedax64.efi`,
   [Installing Veda](INSTALLING.md#the-loader-and-the-firmware)).
2. The loader reads `\VEDA\BOOT.CFG` (an installed Veda's loader, from
   Veda's system partition, which its `LOADER.CFG` names), shows the boot
   menu if it asks for
   one, asks for the password of the person's files if they are
   [encrypted](INSTALLING.md#encrypted-files), picks a GOP mode near
   `BOOT.CFG`'s size in the display's own shape, and clears the screen
   through a write-combining mapping. It loads the kernel and reads the
   system image, `\VEDA\INITRD.IMG`, which has to be of its own build. If
   reading it takes two seconds or more, a thin line in the splash's
   colours shows how far it is, from a second in until the image is read
   (`bootloader::progress`). The loader then builds the kernel's page
   tables (identity map, direct map at `0xFFFF800000000000`, kernel at
   `0xFFFFFFFF80000000`, each page with its segment's permissions), reads
   the firmware variables an operating system may read
   (`bootorder::variables`), exits boot services and enters the kernel with
   a `bootinfo::BootInfo`.
3. The kernel initialises memory, ACPI, the interrupt controllers, timers
   and the other CPUs, then starts `bin/init` from the initrd, the only
   program it loads itself.
4. `init` starts the system services in this order, each with only the
   capabilities it needs, and restarts those that may be restarted when
   they exit, at most three times a minute. Drivers reconnect to a
   restarted service through the registry, which queues connections until
   it registers again.

| Service | Role | Restarted if it exits |
|---------|------|-----------------------|
| `filesystem` | the file systems | no: it holds the user's files |
| `accounts` | the accounts, their passwords, who is signed in | yes: its accounts are on disk, and `init` keeps the session |
| `network`, `wlan` | the network and Wi-Fi services | yes |
| `bluetooth` | Bluetooth: adapters, pairing, headphones' audio | yes: its paired devices are on disk |
| `device-manager` | devices, drivers and the driver VM | no: it owns the running drivers |
| `compositor` | the window system | yes |
| `lock` | the lock screen | yes |
| `audio` | the sound mixer | yes |
| `agent` | the voice agent | yes |
| `shell` | the desktop shell | yes |
| `screensaver` | the screensaver | yes: it tells the window system again when to start it |
| `package-manager` | installed software: packages and their repositories | yes: it recovers the change it was making |
| `installer` | installs Veda on a disk; only in a Veda started to install ([Installing Veda](INSTALLING.md)) | no: an installation is not begun twice |

**One program, one build.** The loader's file holds the kernel, so the two
are always of one version, and what one hands to the other (`bootinfo`)
needs none. The system image is a file beside it. It names its build in
`/system/etc/build`: a digest of the kernel and of all the image's files,
apart from the copy of the loader that an installation puts on a disk. The
loader is built last, with that name in it, and starts no image with
another. A stick on which one of the two files was replaced, or an
installation that was cut short, says so instead of starting a system
whose parts do not fit together.

**The startup sequence**
(`implementation/services/compositor/source/startup.rs`).
The screen stays black, but for the loader's line while it reads from a
slow drive, until the screen the desktop will be on is ready: the driver
VM's display driver has shown its first picture, or `device-manager` says
no driver is coming (`displaydev::expect`). The splash (`splash`) then
fades in, and the desktop dissolves in with the startup
sound once the desktop and the taskbar have each presented a frame, the
splash has been up for 2.1 s and the shell has the sound ready (3 s at
most). Unless the computer's one account has no password (and is signed in
at once), the window system is still locked then, and the splash dissolves
into the lock screen instead, where an account signs in
([The lock screen](#the-lock-screen)). `init` asks for the sequence and
the sound only at system start: a window system or shell restarted after
a crash shows the desktop (or the lock screen) at once, silently.

**The live system** (`cargo automation iso`) is a hybrid ISO 9660 image
that starts the same way from a disc, or from a USB stick it is written to
or copied onto (as Rufus does). `live` on the kernel command line makes
`device-manager` start no disk driver and `filesystem` keep `/home` in
memory, so the computer's disks are never read or written; the stick keeps
the system's logs (see [the driver VM](DRIVERVM.md)). Its `BOOT.CFG` asks
for the boot menu (`menu=`, `implementation/bootloader/source/menu.rs`),
on the firmware's text console and keyboard: **Try without installing**
starts the live system, by itself once 10 seconds have passed without a
key, and **Install Veda** starts it with `install` on the command line
too: `device-manager` then starts the disk driver, `init` the `installer`
service and its window, and the computer's disks are read, and written
once the person has said so ([Installing Veda](INSTALLING.md)). Once a
Veda is installed, the menu also offers to start it, which the loader
installed with it then does. A disk image's system has no menu; an
installed Veda's loader has one of its own, of the computer's other
systems, where it is the first the firmware starts.

**The loader's library** (`implementation/bootloader/source/library.rs`),
tested on the host, is what the loader decides that takes neither the firmware
nor the hardware: what the firmware's memory map says to the kernel
(`memory`), whether the system image is of the loader's build (`check_image`),
Veda's place in the order the firmware starts systems in (`order`), the
installations it has told the firmware of (`record`), the partition a
person's files are on (`home`), their password as it is typed (`password`),
and the line that shows how far reading the system image is (`progress`).
What it reads that the installer or the file system service writes is in
`implementation/libraries/{bootorder,encryption}`, which they use too.

## The kernel

`kernel` (`implementation/kernel/`):

| Module | Responsibility |
|--------|----------------|
| `architecture` | the processor architecture and its platform, behind one interface (`source/architectures/mod.rs`, each architecture in a directory beside it); on AMD64 the GDT, TSS, IDT and entry paths, APICs, timers, SMP bring-up, TLB shootdowns, page tables, the context switch, VMX and EPT or SVM and nested paging, and the IOMMU (VT-d or AMD-Vi) |
| `memory` | frame allocator, page tables, kernel heap and its memory in pieces (`pieces`), kernel stacks and MMIO windows, VMOs, those whose pages a program supplies (`pager`) or the kernel can take back (`discardable`), the frames of large ones that wait to be freed (`freeing`), address spaces and their copies (copy-on-write, `cow`), user copies |
| `scheduler` | processes and threads, priority round-robin scheduling, blocking with timeouts, idle loop, what the kernel keeps for each CPU (`percpu`), and foreign code (`foreign`) |
| `capability` | handles, through which user space reaches kernel objects, and the objects' signals |
| `ipc` | channels, sockets, events, ports |
| `interrupt` | interrupt objects: devices' interrupts, and programs' own, delivered to drivers or to guests |
| `hardware` | what drivers are given of the hardware: resources, which authorise access to it, and I/O ports |
| `syscall` | the system call layer (numbers and types in `implementation/libraries/abi`) |
| `virtualization` | the hypervisor: guests and their virtual processors, for [the driver VM](DRIVERVM.md) |
| `synchronization` | the big kernel lock, spinlocks and futexes |
| `time` | the monotonic clock, from the processor's clock counter, and wall-clock time, from the firmware's RTC |
| `random` | the ChaCha20 random number generator behind the `random` system call |
| `firmware` | the firmware's ACPI tables, as far as the kernel reads them (`acpi`) |
| `boot` | the first process, `init`, which the kernel starts from the initrd (`loader`) |
| `diagnostics` | the kernel log, which user space reads and the serial console shows (`log`), and panics (`panic`) |

Parts of it that take neither the hardware nor the kernel's own state are its
library (`source/library.rs`), tested on the host: `firmware::sleep`, the
sleep types that turn the machine off, as its DSDT has them; `memory::frames`,
the searches of the frame allocator's bitmap, a word at a time, and the record
of discardable pages, which is kept in frames of theirs; `memory::slabs`, the
heap's small allocations; and `virtualization::mappings`, what is mapped in a
guest's memory, and what was unmapped that its devices may still reach. Those
of the hypervisor and the IOMMUs are in `implementation/libraries/{hv,iommu}`,
which other components use too.

- **Concurrency.** Kernel code runs with interrupts disabled under a big
  kernel lock (BKL): the kernel is effectively single-threaded while user
  code runs on all CPUs, and its operations are short, which keeps
  contention low. The BKL is a queue lock (MCS), taken in the order CPUs ask
  for it, so that none waits behind more than a turn of each other however
  busy they keep the kernel (a driver VM's processor needs it after each
  exit from its guest, and the window system for each frame), each waiter
  spinning on a word of its own, so that handing it over costs the same
  however many CPUs wait (with a ticket lock, all spun on its counter, and
  each handover took longer the more waited). Per-object
  spinlocks catch accidental recursion; TLB shootdowns are acknowledged
  without the BKL, so they cannot deadlock, and go only to the CPUs that
  have the changed address space's page tables loaded (with no PCIDs, no
  other holds its translations), never to idle CPUs or those running
  other processes and guests.
- **Capabilities.** Everything user space can touch is a kernel object
  reached through a per-process handle with rights (`abi::Rights`); there
  is no ambient authority. Hardware access needs *resource* handles:
  `init` holds the root resource and derives narrow ones (an I/O port
  range, one IRQ, one MMIO range) for each driver. A process handle with
  `MANAGE` ends the process alone or with its job: every process it
  started, those that these started, and so on, whichever of them have
  ended since (what a process leaves running as it ends becomes its
  parent's, up to the first process of the job). The kernel counts what a
  process made that is still there, whoever has it by then (`object_info`'s
  `MADE`: its memory objects, and the messages it wrote that no one has
  read), by which a process that acts for something it does not trust
  bounds it ([the driver VM](DRIVERVM.md#the-bridge)). A process can give up,
  for good, reading the
  kernel log, creating, listing and opening processes, and making memory
  executable (`process_restrict`). With its connection to the VFS and its
  registry channel confined (below), that is a sandbox: the browser's web
  processes give up all they do not need as they start
  (`<veda/sandbox.h>`; [the browser](BROWSER.md#security-and-privacy)).
- **Memory.** VMOs are the unit of memory. Anonymous ones are committed on
  page faults and may grow (`vmo_set_size`), never shrink, so that no
  mapping covers memory a VMO no longer has; one may be as large as 1 TiB,
  as only the pages committed cost memory (a JavaScript engine reserves
  some 112 GiB of address space and fills what it uses). A
  write-combining one (for a device that does not snoop the caches) is
  kept out of the caches whenever the kernel touches it; a physical one
  never covers RAM, and a slice of one (`vmo_create_slice`) is the same
  memory, as a program's pages are the system image's
  ([User space](#user-space)). `vm_protect` changes a mapping's
  permissions within the rights of the handle it was mapped with, and a
  mapping can take the place of what is mapped there in one step
  (`map_flags::REPLACE`), so that no other thread ever finds nothing
  there. *Private
  memory* (`vm_allocate`) is a VMO no handle reaches, for one mapping, whose
  pages are freed when unmapped or decommitted (`vm_decommit`). Frames are
  freed only after the TLB shootdown that makes them unreachable, waiting
  for it in chunks of a page, so that no allocation of the kernel's grows
  with what is unmapped. The kernel's heap takes an allocation over 2 KiB
  as physically contiguous memory. Memory fragmented by use may have none
  left, though plenty of it is free, and a channel's queue or a process's
  table of handles that grows has no way to fail: the allocation is then
  made of single frames, mapped one after another in a region of their own
  (`pieces`), which costs page-table work and a TLB shootdown when it goes.
  The heap's smaller allocations are blocks of slabs, frames
  each carved into blocks of one size (`slabs`): a slab whose blocks are
  all free goes back to the frame allocator, but for one of each size,
  kept for the next, so that a burst of them (the page maps of a hundred
  copies of a process) leaves its memory to programs once it is over.
  `vm_barrier` has every processor that runs a thread of the
  caller's process go through a full memory barrier before it returns, as
  Linux's `membarrier` does, by the shootdowns' IPI, which flushes nothing
  for it: the C library's dynamic linker orders with it what every thread
  sees of a library's thread-local storage. A large VMO that goes (a
  virtual machine's memory, hundreds of thousands of frames) is not freed
  in one go, which would keep every other processor out of the kernel for
  tenths of a second: its frames wait (`freeing`) and are freed a megabyte
  at a time, by idle processors, with each timer interrupt where none is
  idle, and by an allocation for a program that finds too little free.
  They count as free memory meanwhile, so a process that ends has given its
  memory back by the time it is seen to have terminated. The
  kernel keeps a reserve of memory (1/64 of it, 8 to 64 MiB) for itself:
  once nothing else is left, what a program asks for is refused
  (`NoMemory`), a kernel object or a message's buffer as well as a page.
  The system's own processes may take half of it, as everyone would fail
  with a disk's driver that could not send its answers, or a service that
  could not wait for its clients. `system_info` counts as free only what
  programs may still take.
- **Memory a program supplies.** Through a *pager* (`pager_create`) a
  program supplies a VMO's pages one by one, as they are first needed, as
  a file system does those of the files that programs map. The first
  thread to touch a page that is not there has the kernel ask the program
  for it, and whoever needs the page waits until it is supplied. If the
  program says that the page cannot be had, or ends, the access is a fault.
  A system call that reads such memory waits for it too, but in the
  program's own process, where it could be waiting for itself, it fails.
  Everyone else can read or run the memory, never write it, and all who
  have it share its pages, which stay until the last of them lets it go:
  the program is told of that. The program can change what is in them
  (`pager_update`), which all who have the memory see at once, as those
  who map a file see what is written to it. Whoever is handed such memory,
  a service too, depends on the program to answer, so making a pager needs
  a resource, which `init` gives the file system service alone (and the
  system's tests).
- **Memory that can be taken back.** A cache is best as large as the
  memory nothing else needs. *Discardable* VMOs (`vmo_flags::DISCARDABLE`)
  let it be: their pages count as free memory and as no process's, and as
  soon as anything needs the memory, the kernel takes them back, those
  written longest ago first. They are read and written by system calls
  alone, and reading a page that is gone says so.
- **Copies of processes.** A process can make a copy of itself
  (`process_fork`), as Unix's `fork` does, for POSIX programs' `fork`
  ([C on Veda](C.md#processes-and-signals), [Linux programs on
  Veda](LINUX.md#how-it-works)): one thread, which goes on from the call
  with the caller's registers (vector registers and thread pointer too),
  in memory that is the caller's as it was. Memory that is the process's
  own (private memory, and VMOs that nothing reaches but its mappings: no
  handle, no other address space, no guest, no device given its pages) is
  copied on write: each page is one frame for both until either writes
  it, which then has a copy, the others keeping the frame (the last to
  hold it takes it as it is). Either way no processor's TLB keeps the
  page read-only: the kernel writes the user memory it has checked
  without a fault to resolve, and one in kernel mode is fatal.
  `memory::cow` counts, for each frame, the VMOs beyond the first that
  hold it (a frame of counts for each 1024 frames of memory, made as the
  first of them is shared), and frees a frame as the last lets it go.
  Other memory is the
  same VMO in the copy, if the handle it was mapped with could have given
  it to the copy (`TRANSFER`), and is not there otherwise, so that a copy
  has no memory its parent could not have given it; POSIX's shared
  mappings, whose handles are closed, say they are shared
  (`map_flags::SHARED`). A process may keep a range from its copies
  (`vm_inherit`, for `madvise`'s `MADV_DONTFORK`), which have nothing
  mapped there, or wipe one of private memory for them
  (`MADV_WIPEONFORK`), which they have as new zero-filled memory, wiped
  for their own copies too; either stays with its range as mappings are
  split, as on Linux. A copy holds no frame of either: a VMO copied for it
  has only the frames its mappings reach, so that the parent's stay its
  own, written in place. The copy's handle table has the caller's names,
  none of which reaches anything but the handles the caller names, which
  move to it under the same names, so that what its memory says of them
  holds there. It has what the caller gave up (`process_restrict`), its
  memory class and its maximum priority. A page so shared counts in the
  memory of each process that has it, as Linux's resident sizes count
  it.
- **When memory runs out.** Memory is committed as it is touched, so it
  runs out at a page fault, which no call can return an error from. Once
  no discardable page is left to take back, the kernel ends a process to
  make room (`memory::oom`), by its *memory class*
  (`abi::memory_class`): never one of the system's (`init` and the
  services it starts), but, of the applications (what the launcher starts,
  the programs the kernel command line asks for, and what they start) and
  the *expendable* processes (a process may move itself, or one it
  manages, there, and never back: the browser's web processes do), the
  one of the most expendable class that holds the most, in the memory it
  has mapped and in that it only has handles to. The faulting
  thread waits until that process is gone, then makes its access again;
  one process is ended for memory at a time. Only when the faulting
  process is the one to go, or no other may, does it end itself. The log
  names the process ended (`out of memory: ending browser (process N,
  expendable, 979 MiB) to make room for ...`), or the faulting one and
  what holds the most (`out of memory: no page for its access`), and the
  process's exit code says it was ended for memory
  (`EXIT_CODE_OUT_OF_MEMORY`; `SIGKILL` for POSIX programs, as under
  Linux's OOM killer), which `<veda/memory.h>` tells a parent of its child
  (`veda_child_ended_for_memory`).
- **IPC.** Channels carry messages of up to 64 KiB plus 64 handles. An
  endpoint has one handle at a time unless its channel is shared
  (`channel_flags::SHARED`): then several processes can hold it, and each
  message goes to one of them. Bulk data travels in shared VMOs. *Sockets*
  are byte streams (pipes, terminals, the POSIX layer's stream sockets):
  256 KiB each way, all-or-nothing writes of up to 4096 bytes, and handles
  that travel with the bytes written with them. An endpoint can stop
  writing, or reading, while it is open (`socket_shutdown`): whoever waits
  to read the end of a stream that ends so, or to write to it, learns of
  it at once.
  No channel or socket may carry a handle that would keep it alive through
  what is queued (`ipc::would_cycle`).
- **Waiting.** `object_wait_many` waits on up to 1024 objects. A *port*
  keeps registrations (`object_wait_async`) and queues a packet for each
  that fires (`port_wait`), so a wait costs what is ready, not what is
  watched; it holds at most 65536 registrations, and its handle cannot
  leave its process. `ipc`'s
  `WaitSet`, the core of every service loop, uses one when it is kept from
  one wait to the next.
- **Interruptions.** A thread can be interrupted (`thread_interrupt`, by a
  thread of its process; `process_signal`, by a signal another process
  sends, which waits among the process's incoming signals): a wait it is
  in ends (`Interrupted`), and as it next returns to user code the kernel
  sends it to its process's *signal entry*, its registers saved on its
  stack, which `signal_return` resumes, as they were or as the entry left
  them. A thread inside its POSIX layer puts the interruption off
  (`signal_return_flags::DEFER`): until it takes its signals, the waits of
  its blocking calls end at once (`wait_flags::DEFERRED`). Of POSIX
  signals the kernel knows only that: the POSIX layer keeps the rest. A
  process without a signal entry has the signals it inherited as ignored
  and as blocked so (`process_signals_inherited`, which `posix_spawn`
  gives): an ignored one does nothing, a blocked one waits for the entry;
  another ends it if it ends a process by default (`abi::posix_signal`),
  and leaves it alone if not. A process whose program is replaced by one
  that only another process can run (a Linux program that executes one of
  Veda's: [Linux programs on Veda](LINUX.md)) starts that one in its place
  (`process_start_in_place`) and stands in for it from before it runs: the
  signals others send it are that one's, which ends as it does.
- **Foreign code.** A thread can run code of another system's ABI in
  *foreign mode* (`foreign_run`), as a virtual processor runs a guest: its
  system calls, the exceptions the kernel does not resolve and its
  interruptions come back to the code of the same process that ran it,
  with its registers, its thread pointer switched back too
  (`scheduler::foreign`). The kernel carries out nothing for it, so it can
  do nothing its process could not: how Linux programs run
  ([Linux programs on Veda](LINUX.md)).
- **Time.** On AMD64 the monotonic clock counts the TSC, calibrated against
  the HPET (or the PIT); on an Intel processor not under a hypervisor, the
  frequency the processor reports (CPUID leaves 0x15 and 0x16) wins over a
  measurement more than 5% off it (`dmesg time`). The kernel sets each
  processor's `IA32_TSC_ADJUST` to 0 as it starts and corrects any skew
  left (`dmesg smp`). The wall clock starts from the RTC, in UTC; the `tz=`
  boot option gives local time. Programs read the clocks themselves, with
  no system call: the TSC scaled as the kernel scales it, by values it sets
  as it starts and never changes (`clock_info`, which `runtime::time` asks
  for once), as programs read the time thousands of times a second. On
  ARM64 the counter is the generic timer's, which all processors share and
  which says its own frequency, so nothing is calibrated or corrected.
- **Processors and scheduling.** Each processor turns its caches on as it
  starts and, with Intel's hardware P-states, chooses its own speed, up to
  turbo. The scheduler has 32 priorities, round-robin within each, 10 ms
  slices, preemption when a higher-priority thread wakes, tickless one-shot
  timers and eager switching of FPU and vector state (XSAVE on AMD64). It arms a
  processor's timer only for the deadlines of the threads that sleep on
  it, which that processor wakes, so that no deadline interrupts every
  processor (each of which would then wait for the BKL). It runs the
  highest-priority threads ready, so a thread that never waits keeps those
  below it from its processor: a process's threads run at its *maximum
  priority* at most, which its creator gives it (`process_create`) and
  which is never above the creator's own. `init` gives the system's
  services and the programs the kernel command line asks for all there is
  (up to `REALTIME`; the sound mixer runs at `HIGH`), and what the
  launcher starts `NORMAL`, the services' own: an application's threads,
  and those of the processes it starts, take turns with the services
  instead of shutting them out. A thread that wakes outranking a running
  one takes the processor that woke it, an idle one, or the one running
  the least urgent thread; an idle processor that wakes a thread (its
  timer, a device's interrupt) runs it, and wakes no other to race it for
  the thread. Priorities above `NORMAL` buy latency, not
  processor time: a process's threads run above `NORMAL` for 50 ms of
  every 100 ms at most, together, and at `NORMAL` for the rest, so that a
  service gone wrong, or a guest's processors in a loop (the driver VM's
  run at `HIGH`), cannot starve the rest. Below `NORMAL` (thumbnailers
  and other background work), a thread that has waited a second for a
  processor runs a time slice at `NORMAL`: otherwise, while ordinary
  threads keep every processor busy, it would never run again, nor would
  a thread waiting for a lock it holds. A futex is the word in the memory
  that holds it: a VMO's, wherever the VMO is mapped, so that C programs'
  process-shared semaphores and locks wait on it together, or private
  memory's, the process's. A wake-up goes to a thread that still waits: one
  whose wait its deadline or a signal has just ended would not act on it.
  A thread can name an *exit
  futex*, which the kernel clears and wakes once the thread has left its
  stack, so that thread libraries can join it. A thread
  handle with `MANAGE` can stop the thread (`thread_suspend`, which
  returns once it runs no user code, a system call it was in finished),
  read its registers (`thread_read_state`) and let it go on: how a garbage
  collector scans other threads' stacks and registers.

## User space

Every program, and the kernel, is an ELF64 executable for the System V
ABI, linked statically but for the POSIX programs that load libraries at
run time ([Linking and loading](LINKING.md)); only the loader is PE/COFF,
the format UEFI starts. Programs are of two kinds (see
[Rust on Veda](RUST.md)); `automation/source/components.rs` says which
each is:

| Kind | Programs | Built |
|------|----------|-------|
| On Rust's standard library (`Program::std`) | the applications, and the services that gain from it (the shell, the agent) | for Veda's own Rust target, linked by GCC with the C library: POSIX programs, as C programs are |
| On `runtime` alone (`Program::native`, `#![no_std]`) | what the standard library stands on or runs before (`init`, the file system, the network stack), what drives hardware and what must answer in time (the window system, the sound mixer) | for Linux's musl target (hard-float SSE; the kernel is soft-float), linked by `rust-lld` with nothing of Linux's or musl's: position-independent, `DT_RELR`-packed, marked by a `elf::veda` note |

- **`runtime`** (`implementation/libraries/runtime`) is Veda's runtime:
  system calls and kernel objects, the heap (TLSF over private memory,
  returning pages that stay free to the system), threads with guard pages,
  futex locks that make no system call uncontended, time, logging and
  process creation. In a program on the standard library, the standard
  library is the runtime (entry point, panics, threads) and the POSIX layer
  holds the startup handles, but `runtime`'s heap stays the global
  allocator.
- **Process creation** happens in user space (`runtime::process::Spawn`):
  create a process, map the program's image, and start a thread with a
  bootstrap channel carrying the startup message (arguments, environment,
  working directory, role-tagged handles, where the main thread's stack
  is). A position-independent program is loaded at a random address (one
  of 2^28 pages). A program from the system image runs from the image's
  own pages where nothing writes them (its code and read-only data,
  through slices of the image's VMO), shared by every process that runs
  it; only the pages written are its own: those its writable segments
  touch, and read-only ones its loader relocates (Linux compatibility's,
  on ARM64). A
  dynamically linked POSIX program names the system's dynamic linker, the
  C library's shared object (`/system/lib/libc.so`, the only one started),
  which is loaded beside it, at a random address of its own, and links it
  with its shared libraries as it starts (GCC's runtime's among them, which
  every such program shares: one C++ library and one unwinder in a
  process). A crash's
  log line gives the failing address within the program's image
  (`target/` keeps Veda's programs with their symbols).
- **POSIX.** C programs and programs on the standard library run on musl,
  whose system calls go to `posix` (`implementation/libraries/posix`), a
  POSIX layer in Rust: files and their locks are the VFS's, pipes and
  terminals kernel sockets, network sockets `network`'s, Unix domain sockets
  named by the VFS, `epoll` a kernel port, memory files VMOs, `timerfd`
  and `alarm`'s timers the layer's own, which a thread of its expires, and
  threads kernel threads, which the kernel interrupts for the signals the
  layer keeps; `posix_spawn` starts processes, and `fork` copies one
  (see [C on Veda](C.md)).
  Python is such a program too, CPython with its modules built in
  ([Python on Veda](PYTHON.md)).
- **Linux programs** run as they were built for Linux: any executable
  that is not Veda's own (by its note or its dynamic linker) starts with
  Linux compatibility (`implementation/compatibility/linux`) in its
  process, which loads it, runs its threads in foreign mode and carries out
  its system calls with the POSIX layer, in a tree of its own whose `/` is
  a Linux root ([Linux programs on Veda](LINUX.md)).
- **Services** register by name with the registry in `init`, and clients
  connect by name; a connection to a service not registered yet, or that
  has no room for it now, waits (up to 64 per process). `init` makes a
  connection's channel and gives each side its end, so that a service's end
  never was a client's. Protocols are declared with `ipc`'s macros,
  which generate typed client stubs and server dispatch code; every
  request is answered, and events travel on a channel of their own. A
  registry channel can be confined, for good, to a few services
  (`registry::confine`), as are the channels cloned from it then: it
  connects to no other, lists only them and registers none.
- **No client has a service to itself.** A service is one loop for all its
  clients, so none of them may stop it. It answers at most 32 requests of
  one before the others have their turn (`ipc::turn`). A handle in a
  message must be one to what the protocol names, with the rights its
  receiver counts on, or the message does not decode: a handle that cannot
  be waited on would fail the service's wait on everyone. What a service
  sends a client that reads nothing, and what it keeps for one, is bounded,
  and a client beyond a bound loses its connection, not the others theirs.
  So are the connections, waiting ones and names that programs have at
  `init` (`implementation/services/init/source/connections.rs`), each with
  the programs it started, and all together.
- **Identity.** With each connection the registry gives the service the
  client's identity (`proto::init::ClientIdentity`: process, program name,
  whether it is a system service, an application or a program the kernel
  command line asked for, and the account it runs as, with its home and
  whether it is an administrator), which no process can forge; services
  decide who may do what by it. A program that a process starts itself
  speaks for that process (the Terminal's programs speak for the
  Terminal). System services may register any name and keep it; other
  programs register only names of their own (`music`, `music/...`), so
  that none can stand in for a service not registered yet.
- **The launcher** in `init` starts programs of the system image and
  installed applications, whose threads run at `NORMAL` at most
  ([The kernel](#the-kernel)), as the account of the session at the
  computer's screen ([Accounts](#accounts)), lists the running ones and
  ends them with their jobs. For the agent alone it starts an application in the
  background (`launch_headless`), handing it the window system's token
  among its startup handles (`proto::startup::application::HEADLESS`),
  which makes its windows headless once it presents it
  ([The window system](#the-window-system)). Applications may end applications; only system services, Task
  Manager, the Terminal's `kill -f` and programs the kernel command line
  asked for may end the system's processes. Only system services shut the
  machine down or restart it, and hear of crashes and of the applications
  changing (`launcher::watch`).
- **Applications** are described by `.app` manifests: the system image's
  (`/system/apps`), and the installed packages' (`/home/packages/apps`).
  `init` reads the packages' through a connection of its own to the VFS,
  confined to reading `/home/packages`, as it reads their programs when
  they start: it sends its requests and takes the answers in its loop,
  never waiting for the VFS, as every process's registry is `init`'s. It
  reads them once the VFS has registered, and again whenever the packages
  service has changed what is installed (`launcher::refresh_apps`). A
  package's application starts as one of the system's does, its id its
  identity's name; it never has a name of the system's (a system
  application's id, or the name of a program of the system image, by which
  services know a program), runs no program outside `/home/packages` and
  `/system`, and stays out of the start menu's pinned grid and off the
  taskbar. `init`'s library (`implementation/services/init/source/library.rs`)
  holds these rules, tested on the host.

## Accounts

Several people may share a computer, each with an account of their own:
its home, its settings, its password. [Accounts](ACCOUNTS.md) has it all.

- **The accounts service** (`implementation/services/accounts`) alone keeps
  the accounts and their passwords (salted Argon2id hashes, in its private
  directory), checks passwords, counting the wrong ones against their
  account, and decides who may change which account: an account changes its
  own full name, and its password with the one set now; an administrator,
  giving their password, every account.
- **Sessions.** One account at a time is signed in at the computer's
  screen. The lock screen signs it in, through the accounts service, which
  asks `init` to begin its session (`launcher::begin_session`); `init`
  holds the session, starts every application in it as its account, with
  its `HOME`, `USER` and `LOGNAME`, and puts the account in the identity of
  every process the application starts in turn. Signing out (the shell)
  ends the session with every process of it, and the accounts service
  empties `/tmp` and `/dev/shm`, which every account's programs share.
- **Homes.** Each account's home, `/home/<name>`, is its own: the VFS gives
  a program that runs as an account its home and the installed packages,
  and nothing else of `/home`; only the accounts service makes and removes
  homes.
- **The first account** is the one Veda had before it had accounts
  (`user`, home `/home/user`), and keeps what that had: the lock screen's
  password is handed over to the accounts service as it first starts.

## Devices

`device-manager` (`implementation/services/device-manager`) owns the PCI bus
and the firmware's ACPI tables. It starts Veda's drivers for the disks and
gives every other device to Linux in [the driver VM](DRIVERVM.md).

- **PCI.** A driver gets a `pcidev` channel for exactly its device (matched
  by its class): its configuration space, its memory
  BARs, its MSIs or INTx line, and DMA memory. A BAR reaches its driver as
  the pages it is on, so one that shares a page with another function's BAR
  reaches none. `device-manager` places the BARs the firmware left unplaced,
  and puts back those a function loses (waking from D3hot, or reset alone).
- **Devices are not trusted.** The drivers' helpers (`proto::pci`) check
  every offset a device reports against the memory it is in, and refuse a
  device that describes itself wrongly.
- **ACPI.** Some devices exist only in the ACPI tables (a laptop's touchpad
  and speaker amplifiers, the GPIO pins wired to them). `device-manager`
  runs the code in them on the `acpi` library's AML machine
  (`implementation/libraries/acpi`), for a bounded time, and initialises
  the devices as ACPICA does. The code reads memory and PCI configuration
  space, but no I/O port or embedded controller, and changes nothing: what
  it writes, only it reads back. A driver can ask for the devices described
  below its PCI function, with their resources. What the tables say is
  worked out in the device manager's library (`acpi`), tested on the host,
  where `cargo automation acpi` shows what it makes of a machine's tables.
- **A driver that ends**, however it does, has its device reset before
  anything else, or at least its DMA turned off: what it had its device do
  would go on otherwise, in memory that is others' by then.
- **GPIO.** `device-manager` drives the GPIO pins of a driver's devices on
  its behalf, and no others (its library's `gpio`, tested on the host:
  Intel's Tiger Lake-LP pads, which Alder Lake-P kept), refusing pads the
  firmware owns or locked. It raises each pin's interrupt from its
  controller's line with `irq_raise`: an interrupt a program raises, which
  reaches a driver or a guest's processor as a line's does.
- **The IOMMU.** Where there is one (VT-d or AMD-Vi), the kernel remaps
  every interrupt, so a device raises only its own MSIs (`msi_create` takes a
  resource naming the PCI function, which `device-manager` holds). Devices
  reach memory untranslated until one is given to a guest; one whose
  reserved memory (an RMRR, or an IVMD block) is not whole pages stays the
  host's. A device that is refused can go on asking, without end, and each
  refusal is recorded and interrupts the kernel. So the kernel looks at 256
  records a second of a unit (`iommu::allowance`); the rest wait in it, and
  its interrupt with them, until there is time for them again (an AMD-Vi
  unit, which would raise one for each, has it turned off until then).
- **The driver VM.** `driver-virtual-machine` gives its Linux guest every
  device but the disks and the platform's own functions, whole, their DMA
  confined by the IOMMU. It starts when the processors run virtual machines,
  an IOMMU confines devices and the system image has its Linux. When it ends
  without Linux powering it off, `device-manager` resets its devices and
  starts it again, later after each failure in a row, and not after a few.
- **The GPU VM.** NVIDIA's graphics cards go to a second virtual machine,
  whose Linux has NVIDIA's driver and the C library programs for Linux are
  built against (glibc): programs that compute on a card (CUDA's) run
  there, started from Veda with the person's files and terminal. The
  `compute` service starts it for the first program and stops it when
  nothing runs; the driver's files come from NVIDIA when an administrator
  asks. See [NVIDIA's graphics cards and CUDA](NVIDIA.md).
- **Language models.** The `models` service runs language models on the
  computer itself: it knows the models Veda offers and which of them suit
  the computer's memory, processors and graphics card, fetches one and
  keeps it on a disk of its own (the model disk), and runs it in an
  engine that holds the model and nothing else, on the processors, or in
  the GPU VM for a card. The agent thinks with one where its settings say
  so, and is then a conversation in writing. See
  [Language models](MODELS.md).
- **USB** is Linux's: input devices reach the window system through `input`
  (`implementation/guests/linux/input`), network adapters reach `network`
  through `net`, Bluetooth adapters reach the Bluetooth service through
  `bluetooth`. Veda has no driver for USB disks yet.

## Storage and files

- **Disks.** `nvme` (NVM Express) serves each disk
  through the `block` protocol as `block/<serial>`, so the VFS finds a disk
  by its serial number whatever the controller, and each of Veda's own
  partitions on a disk with a GUID partition table as a service of its
  own, named after the partition's GUID: a connection to one reaches that
  partition's sectors and no others, and no other system's partition is
  served at all. One service loop
  (`proto::block::serve`) checks every request (whole sectors, on the
  disk or the partition), has the disk work on those of every connection
  at once, and answers each when it is done. A request carries at most 32
  KiB, or names up to 128 KiB in memory that the client shares with the
  disk, which nothing then copies. Each has one user
  (`proto::block::may_use`): a home is the VFS's alone, since raw sectors
  would bypass its access rules, the language models' partition the
  models service's, and a disk whole the installer's, which runs only
  while Veda is being installed ([Installing Veda](INSTALLING.md)). A
  disk that does not answer in time is reset, so that no command left to
  it writes into memory a later one uses. (The device manager resets the
  disk whose driver ends, for the same reason.) What waited too long
  fails, and so does the next flush, as the disk may have lost what was in
  its cache; the other requests are given to it again. An answer that the
  kernel has no memory for just then is sent again until it has: a client
  goes by its answers, and the VFS gives up a disk that stops giving them.
- **The VFS** (`filesystem`) serves `/system` read-only from the initrd,
  `/home` and `/tmp` from the home disk, and has `null`, `zero`, `full`,
  `random` and `urandom` in `/dev`, and in `/dev/shm` shared memory objects:
  memory with names (a VMO each), which its files read and write and hand
  out to map (`file::memory`), shared by every process that maps one, and
  which get further names (`vfs::link`), as `sem_open` gives a semaphore
  its name. A file of `/system` is given out as the image's own pages
  (`file::pages`, a slice of the initrd's VMO), which programs run from and
  map read-only, shared and never copied. A file of the home disk is given
  out as memory whose pages the VFS reads as they are first touched (a
  pager's), shared by all who map it, which shows what is written into the
  file (`filesystem::mapped`). Once the file is given other contents whole,
  or another file has its name, the memory keeps what it had.
- **The home disk** has a format of Veda's own ([The file
  system](FILESYSTEM.md)). It is the home partition of an installed Veda,
  which its boot configuration names by its GUID (`home=`), or a disk whose
  serial is `veda-home`. A file is read when a program asks for it, through
  a cache. What changed is saved half a second after changes stop, and five
  seconds after the first at most: only what changed is written, never over
  what the last save wrote, so a power cut leaves that whole. While a
  request waits for the disk, others are answered. A live system keeps
  `/home` and `/tmp` in memory. So does a session whose home cannot be
  opened: the disk is left as it is, and nothing is kept. The log and a
  notice on the desktop say so (`vfs::trouble`). The key to encrypted files
  never leaves the VFS, so it is the VFS that changes their password too
  (`vfs::change_password`), for an administrator in Settings. The file
  systems and the access rules are the VFS's library
  (`implementation/services/filesystem/source/library.rs`), tested on the
  host.
- **Links, permission bits, owners and times** are kept as Linux's programs
  expect them ([The file
  system](FILESYSTEM.md#links-permissions-and-owners)). The bits decide what
  can be run, and nothing else: who reaches a file goes by whose home it is
  in, and a link leads nobody to what they do not reach without it.
- **Private directories.** `/home/.private/<service>` belongs to the system
  service of that name: only it sees and changes what is inside, where
  the compute service keeps NVIDIA's driver
  ([NVIDIA](NVIDIA.md#the-driver)). The VFS makes `/home/.private` at every
  start, before any service, and moves the directories of services renamed
  since the home was made (`netd`, `packages`) to their new names, where
  nothing would be lost (`filesystem::renamed`). A connection can give up
  that access for good (`renounce_private`), as the agent's worker does.
  `/tmp/.private/<service>` is the same service's in the same way, for
  what it does not keep: like all of `/tmp` it is gone at the next start.
  And `/system/.private/<service>` is what a build of the system has for
  that service alone, in the image whose other files everyone reads: the
  agent's keys in an image for development ([The
  agent](AGENT.md#a-key-that-comes-with-the-system)). The root, `/home`,
  `/tmp`, `/home/.private`, `/tmp/.private` and `/home/packages` cannot be
  removed, moved or replaced.
- **Homes.** Each account's home, `/home/<name>`, is its own
  (`filesystem::access`): a program that runs as an account (as its
  identity says) reaches that home and the installed packages, and nothing
  else of `/home`, which listings show it alone; the system's services
  reach every home. Only the accounts service makes, moves and removes a
  home, or anything else directly in `/home`. A new home is the first
  account's, `/home/user`, with the samples.
- **Installed packages.** `/home/packages` holds the files of the packages
  installed: every program reads them and runs the programs among them,
  and only the package manager (`package-manager`, a system service that has
  not renounced its private access) changes what is there, so that no
  application can change what another runs ([Packages](#packages)).
- **Confined connections.** A connection can give up, for good, all of the
  file system but a few places, each to read or to change too
  (`vfs::confine`, as OpenBSD's `unveil`): it then reaches what is inside
  them, and the directories on the way to them, whose listings show only
  what leads on to a place; nothing else is there for it, nor are
  abstract socket names (`filesystem::view`), and its `sync` returns at
  once, what it changed being saved as anything is. A sandboxed program
  confines its connection and leaves the VFS out of its registry
  channel's services, so that it opens no other. The VFS logs the first
  paths each such connection was refused where there is something.
- **Loans.** A connection that is not confined can lend a confined one a
  place to read (`vfs::lend`, `vfs::borrow`, `filesystem::loans`;
  `veda_lend_files` and `veda_borrow_files` in `<veda/sandbox.h>`), as a
  sandbox extension does on Apple's systems, and take it back
  (`vfs::take_back`, `veda_take_back_files`): the browser lends its
  network process the folder of a page the user opens, while a page open
  needs it ([the browser](BROWSER.md#pages-from-the-users-files)). The
  loan is a secret, 16 bytes from the kernel's random generator, which the
  lender hands to the one it lends to over a channel of their own; whoever
  has it may take the loan, once, naming the place it was made for, and
  the place joins the taker's view, to read. What keeps it narrow:
  - only a connection that is not confined lends, and only what it
    reaches itself (another service's private directory stays private), so
    a sandboxed program widens no view: its own grows only by a loan that
    an unconfined program chose to make it;
  - a loan is of one place, to read, never to change, and never of the
    user's home folder whole, nor of `/home` or the root, which hold it;
  - the place joins the view without anything leaving it: none of the
    view's own places held it (one they reach already takes nothing),
    and every borrowed place is read, so what is inside the view's other
    places is reached as before;
  - a place lent is its lender's to take back, with the loan's secret or
    as its connection closes, and no one else's: it leaves the view, and
    nothing else does, nor is anything reached more wholly after (no own
    place of the view holds a borrowed one, and borrowed places are
    read); only what the borrower has open there stays open. Each loan
    adds a place of its own, so taking one back leaves the others, the
    same place or inside it. Nor can the borrower keep one: confining
    itself again is checked against its own places, the borrowed ones
    staying borrowed (named, one is refused, not made its own) and
    counting towards its 64. So the browser's network process reaches
    the folders of the pages still open, and keeps none of the others,
    compromised or not;
  - a guess at a secret is right one time in 2^128, and secrets are
    compared in constant time, so that no refusal tells how near a guess
    came; a loan is for the place named, and taken once; one not taken
    lapses after a minute, or as its lender's connection closes, and a
    connection holds at most 16 untaken; a view holds at most 64 places,
    lent or not.

  The VFS logs each place it adds to a view so, and takes out of one, and
  the first loans it refused a confined connection.
- **Open files** are connections of the `file` protocol, each an open file
  description with its own offset, which duplicates share, as POSIX
  descriptors do; a file removed while open stays usable until its last
  connection closes. Copies (`copy_file`) share contents until one changes.
- **Unix domain sockets** bound to paths are nodes of the file system
  (`bind_socket`) that the home disk does not keep; abstract names live in
  the VFS while the socket is open. The VFS passes a socket its connections
  and datagrams through an inbox channel; a connection's bytes then go
  between the two programs, past the VFS. A connection is passed on only
  with what its listener can wait on, and a program has only so many
  sockets bound at once (`filesystem::sockets`).
- **Locks.** The VFS arbitrates advisory locks between processes, as
  Linux keeps them (`file::lock`, `filesystem::locks`): `flock`'s, held
  by an open file description, and locks on bytes, held by a process
  (POSIX's record locks) or by an open file description (OFD locks). A
  process owns its locks by a secret that the VFS drew for its connection
  (`vfs::lock_owner`), and they go as that connection closes, as the
  process ends; it takes them away itself as it closes a descriptor of the
  file, as POSIX has it, the VFS not knowing which process holds a
  connection. A request that would wait for ever is refused (`Deadlock`),
  as Linux finds that; one that waits has a channel of its own, on which
  the VFS says when it is granted.
- **Limits.** A path is at most 4096 bytes (`MAX_PATH`), and a move that
  would take one beyond it is refused. Files grow while there is room on
  the home disk; those in memory (a live system's, shared memory objects)
  only while memory is left for the rest of the system. The VFS waits on
  all its connections at once, so they stay within the 1024 handles of one
  kernel wait, and a program holds at most a quarter of them (`TooMany`).
- **`files`** is how applications use files: paths, formatting,
  thumbnails, tree walks of any depth (which take a symbolic link for what
  it is, and never go where it leads), and a VFS client whose calls have
  deadlines, so that a VFS that stops answering fails calls rather than
  freezes programs. Its table of file types is the system's only list of
  which application opens which file.
- **The Trash** (`files::trash`) is freedesktop.org's home trash. An
  item's `.trashinfo` is created first, as a file that must not exist yet,
  to reserve its name; then the item is renamed in. Items are restored only
  into the home folder or `/tmp`, whatever their info says, since any
  program can write an info file and the agent restores with a system
  service's access.
- **Archives and checksums.** `files::zip` writes ZIP archives a piece at
  a time: files, folders and symbolic links under relative names, with
  their permission bits, deflated, each with its CRC-32, then the
  directory that lists them. Names are relative
  paths with no `..` in them, so what is made here unpacks inside the
  folder it is unpacked in. An archive holds at most 10,000 entries and
  2 GiB of contents, and the same items and times make the same bytes.
  `files::sums` writes lists of SHA-256 checksums as `sha256sum` writes
  and checks them, a file to a line under its path from the list's
  folder, at most 1,000 files to a list. Files does both on its
  operations' thread (an item's menu: "Pack into an archive", "Write
  checksums"), reading each file a piece at a time: it makes one new
  file under a name nothing has, and an archive that fails or is stopped
  is removed again. Veda does not unpack archives yet.

## Networking

Networking is three layers of processes; [Networking](NETWORKING.md) has
the detail.

| Layer | Processes | Does |
|-------|-----------|------|
| Drivers | `net`, `wifi` (`implementation/guests/linux/`), in the driver VM | move Ethernet frames through shared-memory rings (`proto::netring`) that neither side trusts; `wifi` offers Linux's radios as *managed* radios, which scan, join and encrypt on `wlan`'s commands |
| Wi-Fi | `wlan` | chooses networks, authenticates (open system or SAE), runs the key handshakes and gives the radio only the session keys, keeps saved networks, reconnects and roams; each radio is `wlan0` to `network` |
| Network | `network`, on smoltcp | interfaces, DHCP, IPv6 autoconfiguration, routes, a caching DNS resolver, sockets, the firewall |

What `wlan` and `network` do apart from radios, network cards and clients
(802.11's frames, handshakes and station; the stack around smoltcp, with
its firewall) is in their libraries (`source/library.rs`), tested on the host.

- **Sockets.** Each `net` socket is a channel with credit-based flow
  control both ways, so a slow client holds back only its own sockets; the
  POSIX layer's sockets, which processes share, carry TCP bytes on kernel
  sockets instead.
- **The firewall** in `network` judges every packet from another machine
  before smoltcp does: replies come in, and new connections and datagrams
  only where a port rule, or the rule of the application on the port, lets
  them; in stealth mode closed ports give no answer. When an application no
  rule covers starts listening, `network` asks the user through the desktop
  shell, which alone answers (see [the firewall](NETWORKING.md#the-firewall)).
- **Who may do what**, by identity: network devices attach only from
  `device-manager` (and `wlan`), radios only from `device-manager`; only
  Settings changes the network's configuration; Settings, the Terminal, the
  shell and the agent change Wi-Fi; what tells where the machine is or has
  been, and the firewall's settings and log, go only to Settings and the
  Terminal. Every process has limits on its connections, sockets, lookups
  and watchers, with a share of each kept for system services.
- **TLS** is not a service: `tls` (rustls with a pure-Rust cryptography
  provider) runs inside each application, so keys and plaintext never
  leave its process.
- **Failures.** Calls from a service to a driver have timeouts, and drivers
  report their state with one-way events, so a hung driver cannot block a
  service.

## Bluetooth

Linux drives the adapters in the driver VM and is the host's lower layers
(HCI, the links, L2CAP, the controller's pairing); Veda's `bluetooth`
service decides and speaks the profiles above them. [Bluetooth](BLUETOOTH.md)
has the detail.

| Layer | Processes | Does |
|-------|-----------|------|
| Driver | `bluetooth` (`implementation/guests/linux/`), in the driver VM | offers each controller (`bluetoothdev`), carries out the service's commands through Linux's management interface and L2CAP sockets, and makes each L2CAP channel a channel of Veda's; keeps no keys |
| Service | `bluetooth`, on the `bluetooth` library | the switch, finding devices, pairing and its prompts, the keys (on disk, loaded at every attach), connecting and reconnecting, SDP, AVDTP and A2DP; a connected sink is an output of the audio service, in SBC |

- **Who may do what**, by identity: only `device-manager`'s drivers offer
  controllers; the desktop shell, the agent, Settings and the Terminal
  change Bluetooth; only Settings and the Terminal answer pairing's
  prompts, make the computer visible and see addresses.
- **Failures.** Every call to the driver has a deadline, and a driver that
  misses one is dropped rather than freezing the service; everything a
  device sends is parsed with bounds.

## Packages

Software beyond the system image installs as packages, from repositories
whose keys sign their indexes ([Packages](PACKAGES.md) has it all). The
package manager (`implementation/services/package-manager`) alone changes
what is installed, in `/home/packages`, which the VFS lets no one else
change; the `pkg` command (`implementation/applications/pkg`) asks it to, in
the Terminal, whose `PATH` has `/home/packages/bin` after `/system/bin`.
What it decides is `packages` (`implementation/libraries/packages`),
tested on the host.

- **Who may do what**, by identity: anyone lists what is installed and
  offered; only the Terminal (and the programs it runs) and Settings, in
  an administrator's session, and the programs the kernel command line
  asks for install, remove, update and
  change the repositories.
- **Repositories.** A repository's index is taken only signed by a key it
  is trusted with, naming the repository, not expired and not older than
  the last one taken; its packages are bound to it by their sizes and
  SHA-256s. Every system image has a repository of its own, `system`, in
  `/system/packages`, read from the image at every start.
- **Changes** are planned and shown first, then made by the plan's
  digest: staged, journalled, moved into place, and committed by putting
  the database in place in one step. A change cut short is rolled back or
  finished when the service starts again. No package runs anything as it
  installs.
- **Applications.** A package may install applications, each a manifest
  in `/home/packages/apps` and its program, which the start menu lists
  beside the system's and the launcher starts from where they are
  installed ([User space](#user-space)).

## The window system

The compositor (`implementation/services/compositor`) owns the screen and
serves `display` to applications, `input` to input drivers and
`displaydev` to a display driver. What it decides (windows, stacking,
focus, input, who may do what, limits) is its library (`source/library.rs`),
tested on the host.

- **Surfaces.** A client draws into the back one of two buffers in a
  shared VMO (or of three, to draw a frame while the last is on its way,
  as a game does) and `present`s it. `FrameDone` comes once the compositor
  has taken the frame, freeing the buffer before it, pacing every client
  to the display without copying pixels, and says when the frame is seen.
  The frames of a window that cannot be seen (minimised, or behind the
  lock) are neither composed nor acknowledged until it is shown again. Clients' memory is checked when attached and never
  borrowed as a Rust slice, since the client may be writing it.
- **Subsurfaces.** A window may show pictures of its own in parts of it,
  which their client presents apart from the window's frames: a process
  makes one for its window from any of its connections (the browser's
  engine thread presents its pages), attaches buffers in memory objects of
  their own (WebKit's memory files), each once, and presents one at a time
  with what changed. The answer gives back the buffer shown before, which
  the compositor reads no more, and a `FrameDone` of their own paces them.
  The window's frames place them, and say where the window's buffer is
  drawn over them (its overlays: a menu, a bar), blended; elsewhere the
  window's buffer is not read there. The processor copies a subsurface's
  rows in place of the window's; the GPU samples its buffer in place, a
  texture over the client's memory, where the renderer can (else it keeps
  a texture of its own for it): a buffer presented over while a frame the
  GPU has yet to finish reads it goes back once that frame's fence has
  passed (`SubsurfaceEvent::Released`). A page's frames thus reach the
  screen without the browser copying them or drawing its window, and on a
  PC without anything copying them ([The web browser](BROWSER.md#in-place)).
- **Headless windows** (`compositor::headless`). The applications the
  agent works in for the user without the user watching run headless: the
  agent asks the window system for a token (an event, known by its kernel
  object's id, which no process can forge; one use, lapsing after a
  minute), the launcher hands it the application it starts, and the
  application presents it before it makes a window (`ui::run` does). Its
  process's windows are then headless: configured and presenting frames as
  any, but not drawn, and reached by neither the focus, the pointer, the
  keyboard nor the clipboard; they open no popups, keep nothing awake and
  are on neither the taskbar nor the switcher, and their frames are
  acknowledged as a mirror of them is drawn (below), and otherwise once a
  second at most, so that what an application does as it draws still
  happens. Activating one
  (the user, the agent through the shell, or the application itself)
  brings the process's windows on the screen, and minimising one (the
  shell's) puts them on the taskbar: it is the user's from then on. Since
  only the agent has tokens, every headless window is the agent's work,
  which its window shows.
- **Mirrors** (`compositor::mirrors`). The shell may show a live picture of
  a window in one of its own: a mirror, a subsurface whose pictures the
  window system makes from its source's frames as they are shown (its
  subsurfaces too), scaled down to fit where the shell's frames place it,
  by a box filter that keeps text legible, centred over the placement's
  background. A picture is made again where its source changed, at most
  twenty times a second, and only while it is seen; a headless source's
  frames are acknowledged as its pictures are made, so an application in
  the background draws a few frames a second while its preview is seen,
  and one a second at most otherwise. The shell never reads the pixels it shows so, as the
  processor makes the pictures, which both the processor and the GPU
  compose.
- **The workspace** (`compositor::workspace`). The shell may put a
  workspace under the applications' windows (`WindowKind::Workspace`): the
  whole screen, over the desktop, which it hides. It is what
  [Agentic Mode](AGENTIC.md) shows. Unlike the desktop it takes the
  keyboard, when it is pressed and whenever no application's window has
  it, so that what the user types with nothing in front goes to the agent;
  and the shell names a part of it as its stage (`set_stage`), which is the
  work area while the workspace is on the screen: where windows open, what
  they fill maximised, whose halves they snap to. The windows the window
  system placed, maximised or snapped move as the stage is set, and back
  as the workspace goes. The shell hears its keys there, as its taskbar
  hears them on the desktop.
- **Composition** is damage driven, at most once per display frame. Where
  a display flips and the GPU can draw into its pictures, the GPU composes
  every frame with OpenGL ES straight into the next picture (`gpu.rs`):
  each window and subsurface is a texture, and the effects are shaders
  from the processor's formulas. A picture the GPU has no memory for is
  left out of the frame, which is drawn again a quarter of a second later,
  until it is whole (`compositor::redraw`). If the GPU fails a read-back
  check, or later takes two seconds over a frame, the processor composes
  again (the GPU is set up again once its service is back, three times at
  most).
  Elsewhere the processor composes into a back buffer and copies it to the
  screen.
- **The screen** (`screen.rs`) is the firmware's framebuffer, written in
  place at 60 Hz, until a display driver that can flip attaches (see
  [Displays and GPUs](#displays-and-gpus)). Then each frame goes into a
  picture that is not on the screen, shown from the next vertical blank,
  and the next is composed once it is shown: no frame is seen half drawn,
  and frames come at the display's pace. Only drivers that `device-manager`
  started may attach; if one goes away or leaves a flip undone for a second,
  frames go into all its pictures and the firmware's framebuffer. Whenever
  it starts, the compositor leaves that framebuffer alone until it knows the
  memory is still the screen's (no driver is coming, a driver for which it
  stays plain pixels attaches, or 20 s pass), since a driver may use it for
  its own (an Intel GPU's aperture).
- **Windows** form layers: the desktop, normal and borderless windows,
  panels (which reserve screen space), popups and notifications. A popup
  opens only for its application's focused window, at most half the
  screen, and goes with the focus. The compositor draws decorations, so a
  hung client's window can still be moved; a client that leaves a request
  to close unanswered for 5 s is shown as not responding, and asking again
  closes its connection.
- **Who may do what**, by identity: the desktop, panels, notifications,
  managing other windows, mirrors and the start menu's, agent's and
  volume keys are the shell's; listing the windows is the shell's and
  the agent's, headless tokens the agent's; the
  clipboard is the focused window's process's (the shell may set it too),
  and goes with the session (the lock service says it ended);
  lock screens, unlocking and the idle timeout are the lock service's,
  locking is the shell's, the agent's and the lock service's, and saying
  that the user is there the agent's; the screensaver's windows, when it
  starts, starting and ending it and hearing whether it is on are the
  screensaver service's; a client keeps the screen awake only from its own
  windows. Only drivers
  (`device-manager`'s, and the driver VM's programs, which speak as
  `device-manager`) report input or attach a display. A process has at most
  64 windows and 16 screens' worth of buffers, and 256 subsurfaces and 64
  screens' worth of theirs.
- **Questions of consent** (`compositor::guard`). The shell says where one
  of its windows asks the user to allow something (`display::guard`), and
  hears whether another program's window lies over any of it
  (`WindowEvent::Covered`), before what is pressed there since. A click
  there answers only once the same question has been in its place, with
  nothing over it, for a second (`ui`'s `guard`): so none is taken from the
  user that they meant for something else, a window that a program puts
  over the question and takes away between two clicks, say.
- **The lock** (`compositor::lock`). While the screen is locked,
  the compositor draws only the lock service's windows (`WindowKind::Lock`,
  above every other layer), over a backdrop of its own until one has drawn
  itself; only they take the focus and the pointer (the media keys still
  reach what plays), and the window keys do nothing. It locks at once
  when asked (`display::lock`) or on Super+L, ending a move, the switcher
  and popups; it unlocks only for the lock service (`display::unlock`),
  the focus going back to the window that had it. With the lock screen
  installed, `init` starts it locked (`locked`), after a crash too. System
  services watch the lock (`display::watch_lock`): each hears how it is,
  then every change.
- **The idle lock** (`compositor::idle`). The compositor also locks
  once no input has come for the time the lock service sets
  (`display::set_idle_timeout`, 0 for never, as until it is set). The time
  counts from the last input from a driver, the last unlock, or the moment
  the screen stopped being kept awake, so that a film that ends leaves the
  user the whole time; setting it again does not start it again, so that a
  lock service that keeps restarting cannot hold the lock off. A window
  keeps the screen awake while its client asks (`display::keep_awake`:
  Videos while a video plays, Photos during a slideshow, Interceptor while
  a game is in play) and while it can be seen: neither minimised nor
  hidden whole by a window above it. Being full screen is not enough, so
  that a film paused and left full screen, or a picture, does not keep an
  unattended computer unlocked; as with Android's `FLAG_KEEP_SCREEN_ON` and
  Wayland's idle inhibitors, the application says when something plays.
  The agent alone may say that the user is there (`display::user_active`,
  doing nothing while the screen is locked), which counts as input: it
  does while the user talks with it, so that a conversation held
  hands-free does not end as the screen locks, and never for what it
  overhears ([The voice agent](#the-voice-agent)).
- **The screensaver** (`compositor::saver`). Once no input has come for
  the time the screensaver service sets (`display::set_saver_timeout`, 0
  for never, as until it is set), and no window keeps the screen awake,
  the screensaver comes on: the service's windows (`WindowKind::Saver`,
  above every other layer, the lock screen's too), whose opaque pictures
  the compositor fades in over 1.2 s from the first it composes, and out
  in 280 ms from wherever the fade was. The time counts as the idle
  lock's, and not before a whole timeout since the screensaver last ended,
  so that a service that ends it or keeps restarting does not bring it
  straight back; it comes on only while the service is connected, whose
  last connection going ends it. It takes neither the focus nor the
  pointer, and everything under it stays as the user left it (popups
  open, the keyboard where it was), but for the Alt+Tab switcher, which
  closes. The compositor takes the first press of a key or a button, a
  turn of the wheel or the pointer moving more than 8 pixels: the
  screensaver ends, and the press goes no further, nor its repeats or its
  release, so that waking the screen types nothing, clicks nothing and
  opens no start menu. The media keys are the player's and leave it on.
  The pointer is hidden while it is on. Once it has faded in, the windows
  behind it are neither composed nor acknowledged, as behind the lock,
  but for the lock screen, which draws rarely and so is ready as it goes.
  The service may start it at once (`display::start_saver`, a preview, which
  the pointer moving does not end in its first second) and end it
  (`display::stop_saver`), and hears whether it is on
  (`display::watch_saver`). The agent saying that the user is there ends it
  (but a preview, which the agent may start at the user's word and then
  talk over); the idle lock locks beneath it on time, and the screensaver
  ending then shows the lock screen.
- **Events and input.** Events to a client that falls behind wait in the
  compositor, merged so that nothing that carries state is lost (a press is
  dropped only with its release). One loop serves the input drivers first,
  then the clients, a few requests at a time. Keys go through a keymap (US
  layout) to the focused window, pointer events to the window under the
  pointer or to the one a held button was pressed in; the window keys
  (Super+arrows, Super+D, Alt+Tab, Alt+F4, tapping Super for the start
  menu) are the compositor's. A window whose client area moves or changes
  size under a resting pointer (maximised with Super+Up, say) hears where
  the pointer is in it now, at most once a frame: what it highlights and
  what the wheel scrolls go by the last place it heard. It hears too when
  the pointer leaves that area, for another window or for its own title
  bar or edges. The volume keys (Mute, Volume Down and Up) are the sound's
  whichever window has the focus, as on Linux's desktops and Windows: the
  shell hears them (`WindowEvent::VolumeKey`), Volume Down and Up
  repeating while held, and no window does; while the screen is locked,
  the lock screen hears them as it hears every key. Keys and buttons that
  an input driver held when it went away are released.
- **The media keys** (`compositor::media`): Play/Pause, Play, Pause, Stop,
  Next and Previous are the player's, whichever window has the focus, as
  Linux's desktops (MPRIS) and Windows (its media sessions) give them to
  it. A window's client says what it plays (`display::set_media`: playing
  or paused, from the moment it has something to play; Music and Videos
  do, through `ui::App::media`). A key goes to the player that began
  playing last, of those playing; else to the focused window, if it is a
  player; else to the one that played last, as it stopped
  (`WindowEvent::MediaKey`, a press, which `ui::run` gives the application
  between frames). A player hears them minimised, headless and behind the
  lock. With no player they are keys like any other, the focused
  window's (the browser gives them to its pages), and on the lock screen
  nobody's.

## Displays and GPUs

Displays and GPUs are Linux's, in [the driver VM](DRIVERVM.md), as are
their drivers' quirks and firmware.

- **Displays.** `kms` (`implementation/guests/linux/kms`) drives the
  display whose memory holds the firmware's framebuffer, through Linux's
  KMS, and attaches it to the compositor through `displaydev`. The
  compositor draws into write-combining VMOs that Linux shows as they are
  (as dma-bufs), flipped at the vertical blank, the flips' times on Veda's
  clock, and scaled on a display that has no mode of their size.
- **GPUs.** The renderer (`implementation/guests/linux/renderer`) carries
  out applications' OpenGL ES on Mesa's Gallium driver of the GPU (see
  [OpenGL ES and the GPU](#opengl-es-and-the-gpu)). Under QEMU the driver
  VM gets QEMU's VGA (Linux's bochs driver) and a virtio-gpu (Mesa's
  virgl), whose virglrenderer renders on the host's GPU.

## The shell

What the user sees of the system, apart from the applications, is
`implementation/shell/`'s: the splash's picture, the desktop and the lock
screen, each trusted by the window system for different things, and what
they share.

| Component | What it is |
|-----------|------------|
| `components/welcome` (`splash`) | the startup splash's picture (a dark gradient and the Veda ring), which the compositor draws as the system starts, by the processor and the GPU alike |
| `components/desktop` (`shell`) | the desktop shell: the system service `shell` |
| `components/lock` (`lock`) | the lock screen: the system service `lock`, and what it decides, its library, tested on the host |
| `components/screensaver` (`screensaver`) | the screensaver: the system service `screensaver`, and the screensavers and what is decided of them, its library, tested on the host |
| `libraries` (`shell-common`) | what the desktop and the lock screen share: the wallpaper and its blurred copy, OS1's ring and coil, and what the volume keys do and show |

### The desktop shell

The shell (`implementation/shell/components/desktop`) is an ordinary
process that the compositor trusts as the system service `shell`. Its
surfaces (the desktop, the taskbar, the start menu and calendar,
notifications) are `ui::Host`s that draw from one shared model and change
it through actions the main loop performs. Windows come from the compositor
(`list_windows`, refreshed on `WindowsChanged`), installed applications
from the launcher (taken again when it says they changed, as packages add
or remove some).

- **Two modes** (`proto::shell::Mode`). The shell shows the computer as the
  traditional desktop described here, or in [Agentic Mode](AGENTIC.md),
  where its workspace (`workspace`) takes the desktop's and the taskbar's
  place: the conversation with the agent, what the agent does, and the
  applications it works in. Super+A switches, as do a button on the
  taskbar and one in the workspace, and the agent when asked
  (`shell::set_mode`, the agent's alone). A mode is a view: the same
  applications run and the same popups, notifications and questions show
  in both. The windows on the screen are set aside as Agentic Mode comes
  and return as they were when it goes, and each account's mode is kept
  (`~/.config/shell-mode`). What all of that decides without a window is
  the shell's library (`shell::agentic`), tested on the host.

- **The `shell` protocol** lets applications change the wallpaper and post
  notifications, which show the application's own tile and name, at most
  five in ten seconds a process.
- **Notifications** also report crashes (`launcher::watch`) and carry the
  firewall's questions, whose buttons, like those of the agent's, take a
  click only once the question can have been read
  ([The window system](#the-window-system)).
- **Applications in the background** (headless windows) are left off the
  taskbar, whose agent ring has a running mark under it meanwhile; the
  agent's window previews them (`background`), as mirrors, and a click on
  one brings it to the front. Opening such an application (the start menu,
  the taskbar) brings it to the front rather than starting it again.
  Restart and Shut down ask them to close too, and bring those still there
  to the front with the card, where what they ask shows.
- **Restart and Shut down** ask every application window to close, as its
  close button would, and power off once none is left. **Sign out**, in the
  menu of the account signed in (its picture and name, at the foot of the
  start menu), does the same, then locks the screen and has the accounts
  service end the session. **Lock**, in the start menu beside Settings and
  the power button, asks the compositor to lock the screen.
- **The account signed in** is the desktop's (`account`): its desktop
  folder, Trash, wallpaper and choices, followed as the accounts service
  says the session changed; with no one signed in, the system's wallpaper
  shows behind the lock screen.
- **The volume keys** move the master volume through the audio service
  (`shell_common::volume`), as Linux's desktops and Windows do, GNOME's
  rules where they differ: Mute mutes or unmutes; Volume Down and Up move
  the volume 5% (1% with Shift) and unmute it, Volume Up bringing muted
  sound back as it was before it raises it, Volume Down to the bottom
  muting it. An indicator above the taskbar, over full-screen windows too,
  shows the volume for a moment after each press, unless the volume
  control is open. The taskbar looks at the volume every two seconds, as
  the agent and the lock screen set it too.
- **Timeouts.** The shell waits at most ten seconds for a service it calls
  (two minutes for the disk to be written before power-off), so that a
  hung service cannot freeze the desktop.

### The lock screen

The lock service (`implementation/shell/components/lock`) shows the lock
screen while the screen is locked, signs accounts in and unlocks the
session's, and alone unlocks the screen. The compositor keeps the lock
([The window system](#the-window-system)); the service watches it and shows
its window whenever it is locked.

- **Who it is for** is the accounts service's to say (`lock::signin`,
  [Accounts](ACCOUNTS.md)): with an account signed in, the lock screen asks
  for its password and unlocks its session; with none, it offers the
  accounts that may sign in, most recently signed in first, and when there
  are several the user chooses one (Up and Down, Enter, or a click), then
  types its password.
- **Passwords** are the accounts service's: it keeps their hashes, checks
  what the lock screen sends it on a thread of its own and counts the wrong
  ones against their account (the first four cost nothing; each one after
  that makes the next wait, 30 s, then 1, 5 and 15 minutes). The lock
  service keeps none: it asks from a thread of its own, so that the screen
  keeps drawing (a light runs round the ring) meanwhile. What was typed is
  wiped from memory once sent. The field takes the keyboard alone: nothing
  is copied from it or pasted into it (`ui`'s `secret_input`).
- **At start**, a computer whose one account has no password signs it in
  at once, and the desktop appears as it would without a lock; otherwise
  the lock screen asks. Locked later, the lock screen shows either way;
  for an account with no password, Enter unlocks it. The password the lock
  screen kept before Veda had accounts is handed over to the accounts
  service as the service starts, and becomes the first account's.
- **Locking by itself.** Settings chooses how long the screen waits without
  input before it locks: never, or 1, 5, 15 or 30 minutes
  (`lock::set_idle_timeout`; Settings alone reads and chooses it, and only
  those times are taken), kept in the private directory. Until a time is
  chosen it follows the password of the account signed in (`lock::idle`):
  5 minutes while it has one, never while it has none. A password says the computer is to be kept
  from others, which an unattended unlocked screen defeats, and the major
  desktops lock an idle one by default; without one, the lock screen keeps
  nothing from anyone, and locking it unasked would only interrupt. The
  service tells the compositor the time (`display::set_idle_timeout`)
  whenever it reaches it, after a restart of either, and whenever the time
  changes; the compositor keeps it, and what holds it off
  ([The window system](#the-window-system)).
- **Failing safe.** A lock service that crashes leaves the screen locked,
  showing the compositor's backdrop, until `init` starts it again; a
  compositor that crashes starts again locked; with the accounts service
  away, or an account's password record not to be read, no password signs
  in or unlocks. The agent stops listening while the screen is locked
  ([The voice agent](#the-voice-agent)).
- **The volume keys** work as on the desktop, and raise nothing: the
  volume they set shows for a moment where the hint is.
- **What it shows.** Resting, the wallpaper (the account signed in's, the
  system's with none) under a veil, the time large and the date; a key or
  a click raises the card, over the wallpaper blurred: the account's
  picture in the ring of Veda's figure, its full name, the password field
  and a line for what the user should know (a wrong password, the wait,
  Caps Lock), or the accounts to choose from. Unlocking, the ring swells and fades and
  the screen fades out over the desktop. Its states, timings and layout
  are its library's, tested on the host on screens from 640x480 to 4K.

### The screensaver

The screensaver service (`implementation/shell/components/screensaver`)
draws the screensaver while the window system shows it
([The window system](#the-window-system)), and keeps which one shows and
when.

- **The choice** is Settings' alone to read and change, through the
  `screensaver` protocol (`proto::screensaver`): which screensaver, or a
  different one each time (never the one shown last); how long the screen
  waits without input before it starts, never or 1, 2, 5, 10, 15 or 30
  minutes; and whether the time shows over it. The service keeps it in its
  private directory (`/home/.private/screensaver`), written whole and read
  back, a part that cannot be read counting as not chosen. Until the user
  chooses, the ribbons, after 10 minutes: after the lock screen's 5 while the
  account signed in has a password, so that a locked screen rests on the
  lock screen first.
  The service tells the window system the time as it reaches it, after a
  restart of either, and whenever it changes.
- **Drawing.** While the screensaver is on, the service draws it whole in
  a window that covers the screen, about thirty frames a second, each as
  the screensaver is at the moment the frame will be seen
  (`FrameDone`'s time), and presents it whole, uncompared; it draws on
  while the window system fades it out, then closes the window. With the
  time chosen, it shows the time large and the date under it, in a place
  that changes each minute (`screensaver::clock`), fading between
  minutes.
- **A preview** (`screensaver::preview`, Settings' too) has the window
  system start the screensaver at once (`display::start_saver`), showing
  the one asked for. The agent chooses and previews screensavers through
  Settings' actions (`set_screensaver`, `start_screensaver`).
- **Failing safe.** Should the service crash, the screensaver ends with its
  windows and does not start again until `init` has started the service
  again and it has said when; should it fail to make its window, it ends
  the screensaver (`display::stop_saver`) rather than leave the screen
  holding input for nothing.

**The screensavers** (`screensaver`'s library) grow out of the system's own
pictures: the light of its wallpapers set moving, and its figure. Ribbons
(the desktop's ribbons of light, three twisting bands of silk under stars
and auroral rays), Halo (OS1's coil turning into the ring and back on the
splash's night), Ridges (hills at dusk scrolling past at the pace of their
distance, mist moving in the valleys), Waves (the pastel wallpaper's
layers of paper, rising and falling), Nebula (the nebula wallpaper's gas,
turning and changing shape) and Drift (soft lights out of focus, rising at
three depths). Each is a function of the time alone (`Saver::draw`), so
that a frame drawn late shows what it should then, and Settings' small
previews move as the screen would; phases are worked out in `f64`, so that
one left running for days moves as smoothly as in its first minute.

- **Soft light** (glows, skies, clouds) is worked out in a coarse picture
  (`field`), one point in 4 to 8 of the screen's across and down, as fine
  for the screensaver's shapes on any screen (they grow with it), and
  spread over the screen by linear interpolation with eight bits of
  fraction carried to the end, dithered by an 8x8 ordered pattern as the
  splash is: dark gradients show no bands. The nebula's gas, which changes
  slowly, is worked out at moments half a second apart, a few rows each
  frame, and shown between them blended (`field::Slow`).
- **What has edges** (stars, the ribbons' edges, the ring, the hills and
  the waves) is drawn at the screen's resolution over it: light added to
  what is under it, column by column for the ribbons, and the hills and
  waves column by column too, each pixel once (only what the nearer layers
  leave showing), dithered, the waves' bulk in integers.
- **Cost.** A frame of 1280x800 takes 2 to 10 ms on a processor of today
  (1920x1200: 5 to 14 ms), its loops over pixels scalar, as `gfx`'s are.

## Graphics and the toolkit

| Library | Role |
|---------|------|
| `raster` | paths (lines, quadratic and cubic curves, arcs), transforms, strokes, anti-aliased scanline rasterisation with coverage spans |
| `font` | fonts on `ttf-parser` (TrueType and CFF outlines, character maps, names): metrics, kerning, rasterised glyphs, a glyph bitmap cache, text layout |
| `image` | images on proven libraries: JPEG, PNG and BMP decoding by zune's decoders and QOI by the `qoi` crate, into Veda's pixel layout with limits, EXIF orientation and errors to show the user; scaling by `fast_image_resize`; encoding, for Paint and the build machine's tools: PNG and BMP by Veda's writers (PNG's deflate by `miniz_oxide`), JPEG by `jpeg-encoder`, QOI by `qoi` |
| `gfx` | `Canvas` drawing on pixel buffers: fills, gradients, rounded rectangles, paths, bitmaps and pictures with rounded corners, shadows, text layout and rendering; downscaling and blurring; the damage between two frames, and where drawing touches an area |
| `ui` | the immediate-mode toolkit: windows, frame pacing, input, widgets (buttons, toggles, sliders, text boxes, lists, scroll areas, tabs), menus, modal dialogs, the file dialog, vector icons and the tray's status glyphs, the dark theme; the places of a window's subsurfaces, which its frames keep clear but for what they draw over them |

In `ui`, the application's `update` lays out and draws the widgets each
frame, and they report their interactions in the same call; state that
outlives a frame lives in a per-window `UiState` keyed by widget ids.
Frames are drawn only when input arrives or an animation asks for one.

- **Only what changed is presented.** A window compares each frame with
  the one on screen and presents only the bands of rows that differ.
- **One text context per process** (`ui::SharedText`): the fonts are
  parsed once, and their glyphs rasterised into one cache. The
  interface's fonts are Latin, Greek and Cyrillic, a character drawn
  after the one before it; a program that shows text in the world's other
  scripts brings the fonts and the order for it (`gfx::Scripts`: the
  browser, for its pages' titles).
- **Drawing costs what shows.** Paths are rasterised against the clip
  rectangle alone, and what drawing keeps lasts from frame to frame
  (`gfx::DrawCache`). The loops over pixels stay scalar, since QEMU's TCG
  emulates SSE's integer multiplications and shuffles with slow helpers
  (`gfx::color` says how to check the generated code).
- **Icons.** Line icons (`ui::Icon`) are paths on a 24-unit grid; the
  tray's status glyphs (`ui::status`) sit on a 20-pixel grid, their edges
  on whole pixels.

## OpenGL ES and the GPU

Applications get OpenGL ES 3.0, with GLSL ES 1.00 and 3.00, from `gl`
(`implementation/libraries/gl`), in pure Rust. `gl::veda::context`
renders on the GPU when the `gpu` service exists and its renderer has at
least the draw buffers, vertex attributes and uniform blocks `gl` offers,
and in software on every CPU otherwise (saying why, where there is a GPU
service); `gl::veda::gpu_context` renders on the GPU or says why it
cannot (`NoGpu`: no service, its limits reached, no answer).

- **Shaders.** `glsl` (`implementation/libraries/glsl`) parses, checks and
  links shaders and lowers each stage to an SSA form, which it optimises
  and verifies; `glsl::ops` defines every operation once, for constant
  folding and the interpreter alike. Its back ends emit bytecode for the
  software renderer and TGSI for virglrenderer. Shader source is hostile
  input: everything it can grow is bounded and every index clamped, so no
  shader can make the compiler panic or work without bound, or a back end
  read outside its storage.
- **The API.** `gl::Context` has every OpenGL ES 3.0 entry point, as a
  method named after the C function, checked as the specification
  requires. Vertex and index data always come from buffers (as in
  WebGL 2), and a draw that would read past one draws nothing. Contexts
  that share objects are one `Context` with a `Local` of each one's own
  state (bindings, current program, vertex arrays, framebuffers), swapped
  in as each draws. Below it, a `Backend` with Gallium's shape renders, and
  a new resource always reads as zero, as does a buffer specified anew.
- **C.** `egl` (`implementation/libraries/egl`) gives C code linked into
  a program EGL 1.5 and OpenGL ES 3.0's C functions over `gl`: one
  surfaceless display, contexts that draw into framebuffer objects or
  pbuffers, each thread's current context, share groups whose calls take
  turns and which render on the GPU or not at all (`eglCreateContext`
  fails rather than render in software), fences, and every function by
  name through `eglGetProcAddress`, which is how libepoxy finds them for
  WebKit ([The web browser](BROWSER.md#drawing-pages)).
- **The software renderer** (`gl::soft`) bins triangles into 64-pixel
  tiles, rasterises the tiles in parallel and shades 16 fragments at a
  time, with 4x multisampling, every ES 3.0 format, ETC2 and exact sRGB.
- **The GPU renderer** (`gl::virgl`) speaks virglrenderer's protocol: it
  caches state objects, sends only what changed, moves data through a
  shared staging buffer and reuses released buffers once the GPU has
  passed their fence. A buffer specified anew (`glBufferData`) keeps its
  storage where it fits, zeroed or written in the command stream, which
  the host carries out in order, so the draws before it read what it held:
  making a resource and destroying one each take a call to the renderer.
  Before it reads an image back (a frame it presents,
  pixels a program reads) it waits on its own fence, so that the renderer
  serves its other clients meanwhile. Renderbuffers have 4 samples in the
  formats the host multisamples, and `GL_MAX_SAMPLES` is 4 only where
  those are all OpenGL ES 3.0 requires. It
  works around what virglrenderer's hosts get wrong (QEMU renders on the
  host's desktop OpenGL, or on ANGLE's OpenGL ES when headless):

| Host behaviour | What `gl::virgl` does |
|----------------|------------------------|
| ANGLE gives up the context on a draw that reads past a buffer | drops such draws, checking indices against a copy of the index buffer in guest memory |
| virglrenderer gives it up on fixed-point vertices (`GL_FIXED`) | makes floats of them, from the copy of their buffer in guest memory |
| virglrenderer gives it up on a draw into no image, though its samples count | binds an image, which the draw leaves alone |
| virglrenderer has no more levels of a 3D texture than its width and height ask for, and one more, however deep it is | gets no such texture of the renderer, and reports `GL_OUT_OF_MEMORY` |
| The host's compiler flushes integer constants as denormal floats | builds integer constants at run time |
| Capturing into several transform feedback buffers needs `gl_NextBuffer`, which OpenGL ES lacks | gives each buffer a vertex shader variant and a pass of its own |
| On OpenGL ES, binding a 3D texture's slice to a framebuffer aborts virglrenderer | only samples and writes 3D textures there, handling their slices through 2D images |
| Hosts without `glCopyImageSubData` copy images through framebuffers, not in formats they cannot render to | copies images by blits, or through guest memory |
| Intel's driver on Windows records only zeros as transform feedback from a shader that writes `gl_ClipDistance` (as virglrenderer's all do), and does not order `glCopyImageSubData` after draws into its source | checks the host with a known point at the first capture, shading captured vertices in guest memory where it fails; gives blits a scissor, so that virglrenderer does not turn them into image copies |
| On desktop OpenGL, virglrenderer reads a 3D texture's later slices as they were before earlier writes in a submission | reads images back one per transfer |
| virglrenderer's new resources may hold another context's frames | zeroes them itself (`Transport::zeroes_new_resources` says whether the host does), and buffers reused from its pool |
| Stencil-only attachments are incomplete | keeps stencil in a depth-stencil format |

**The renderer** (`implementation/guests/linux/renderer`) serves the `gpu`
protocol from the driver VM on Mesa's Gallium drivers: iris on i915 or xe
(Intel's GPUs), virgl on virtio-gpu (QEMU's), or softpipe for tests
(`driver-virtual-machine.renderer=softpipe`). It is Mesa's build of a
decoder (`decoder/`, C) around a Rust half that serves the protocol, built
by `cargo automation linux`.

- **Sessions.** Each connection gets a context and a block of shared memory
  (commands, staging, query results, the fence word), laid out as
  `proto::gpu::Session` states, which `gl` checks before mapping it: the
  renderer is not trusted with a client's memory.
- **Waiting.** The renderer waits for its clients and for the GPU in one
  `poll` of Linux's files: a bridge watch (`runtime::guest::Watch`) for
  connections and one for each connection's requests, and for each
  context's oldest pending fence the GPU driver's sync_file of it
  (`vr_fence_fd`, from Gallium's `fence_get_fd`), readable once the fence
  has signaled. So it writes the fence word and signals the client's event
  as soon as the GPU signals, and wakes for nothing else; only on a device
  that gives no such files does it look at pending fences every
  millisecond.
- **Checking.** Commands are copied out of the shared memory and checked
  word by word before Gallium's calls carry them out: a client can fail its
  own context, never the renderer. A shader is checked instruction by
  instruction (`decoder/shaders.c`), as Mesa takes the text of one at its
  word: what `gl` writes passes, and nothing else. Gallium's state cache
  (`cso_context`)
  sees that an object a client deletes leaves nothing behind that the
  driver still uses, and every resource reads as zero before a client has
  it, since the drivers recycle memory between clients.
- **Memory** that images, buffers and shaders take is counted
  (`decoder/memory.c`), as the drivers refuse none and end the renderer,
  for every client, when the guest runs out of it. So is what the GPU may
  still be at work with: images their client destroyed, and what the
  drivers copy through for the GPU to read, until a fence says it is done,
  also of a client that is gone. Of what is free as the renderer starts, a
  program's process may take half, all programs together five eighths, and
  they and the system's services seven; an image beyond that is refused as
  OpenGL has it (`GL_OUT_OF_MEMORY`). A context without memory for its
  next object or copy has lost everything, so each has a little set aside
  for both (5 MiB with the driver's own), whatever others take. It waits
  only for work of its own, a second at most: the renderer serves every
  client with one thread. For an image it waits for nothing, but refuses
  it. So `gl` gives up the buffers it keeps for new ones, waits for the
  GPU to be done with all it let go of, and asks once more, before a
  program hears of it: a window's image, made anew as its size changes,
  finds the room of the one before.
- **Formats** are virgl's (depth in the upper bits of
  `S8_UINT_Z24_UNORM`); on iris, which keeps depth in the lower bits, the
  renderer turns texels round as they are copied (`VR_DEPTH_LOW=1` does so
  on softpipe too, for tests). What it reports of a format (sampled,
  rendered, multisampled) is what the driver says of the format it keeps
  it as. It also draws into memory it is given
  (`gpu::import`), such as the compositor's display pictures, which a GPU
  reaches as dma-bufs; virgl cannot, as its host draws into memory of its
  own. On i915 it maps a display's pictures uncached, as a display reads
  them: i915 maps memory from outside as its own by default, on Gen12
  (Tiger Lake to Raptor Lake) cached in the processor's last-level cache,
  which a display engine does not read, so that the screen would show
  stale lines where the GPU drew. Where it cannot (i915 on Meteor Lake and
  later, or xe), it refuses the memory, and the compositor draws on the
  processor. Memory processors read too (a page WebKit draws into the
  memory file the window system shows it from, which the compositor
  samples in place) keeps i915's mapping, coherent with them through the
  cache they share; the renderer takes it only where that holds (i915 with
  that cache, and softpipe), as `gpu::open` says (`Session::imports`).
  Memory a client may only read (the window system's view of a page) is
  only sampled: the guest maps it for reading, and the decoder refuses to
  draw into it, copy to it or write it.

## Audio

- **Devices** are Linux's, in [the driver VM](DRIVERVM.md). `alsa`
  attaches a card to the audio service's private `audiodev` protocol, as a
  native driver would, and the Bluetooth service attaches connected
  headphones and speakers as *wireless* outputs. The latest wireless
  output plays, else the latest card, so the sound moves to headphones as
  they connect and back as they go; without a device, a null output
  consumes audio in real time.
- **Who may attach.** A device attached hears everything the computer plays
  or becomes every program's microphone, so only drivers that
  `device-manager` starts and the Bluetooth service (outputs) may attach
  one, and the test microphone
  (`testmic`, which the kernel command line starts) an input device. Only
  the voice agent may duck the other sound.
- **Mixing and recording.** The `audio` service mixes every stream with
  exact rational resampling (polyphase windowed sinc in integer
  arithmetic), ramped gains, click-free pause and seek, master volume and
  mute. It converts the input for each capture stream, cancelling the echo
  for a stream that asks (the agent's microphone) with the mixed output as
  reference. For a minute after the last sound, the output then goes on in
  silence, as each start of the card would change the echo's delay. The
  device records only while a capture stream is open.
- **Rings.** PCM never travels in messages: each stream, and the device
  link, is a single-producer, single-consumer ring of 16-bit frames in a
  shared VMO, with an event for back-pressure and a play position stamped
  with the device's time under a seqlock, so that players extrapolate
  progress smoothly. Each side clamps the other's counters, so a
  misbehaving client can only garble its own audio. Mixing and recording
  allocate nothing once they run.
- **The `audio` library** holds the formats (WAV, QOA), resampling,
  mixing, an FFT, the synthesiser and sequencer with which
  `implementation/generation/components/music` renders the album and the
  startup sound, and voice processing:

| Part | What it does |
|------|--------------|
| `aec::EchoCanceller` | removes the loudspeakers' sound from the microphone: a partitioned-block frequency-domain adaptive filter (tails up to 1 s) that holds still during double talk and re-converges when the echo path changes, a bulk delay estimator (0 to 500 ms) and a residual echo suppressor; 16 ms of latency at 16 kHz |
| `reference::Reference` | what the speakers play, in one piece and a little ahead of the microphone: the devices' clocks, which are late by more or less at each period, only watch over it, as an adaptive filter cannot follow a reference that jumps by 10 ms |
| `vad::Vad` | flags speech every 10 ms: minimum-statistics noise floors, a likelihood ratio test, click rejection, hysteresis per utterance |
| `level` | RMS and peak levels in dBFS, which the agent's animation uses |

## Video

Videos (`implementation/applications/videos`) plays videos with FFmpeg and
dav1d, decoded in a sandboxed process, `media-decoder`
(`implementation/services/media-decoder`), over `proto::media`. In the app,
the window shows pictures, an engine thread runs the decoder, an audio
thread feeds the audio service and keeps the clock, and a second decoder
makes thumbnails. In `media-decoder`, a Rust half serves the protocol and a
C shim is the only code that calls FFmpeg.

- **The sandbox.** `media-decoder` starts with one handle, its control
  channel, and no registry: it reaches nothing but a read-only channel to
  the one file it is sent. Before it reads anything, it gives up the kernel
  log, processes and new executable memory, for good.
- **A decoder that fails** is killed and started again at the picture on
  the screen: one that crashes, does not answer a call in time, stops
  counting its *heartbeat* (a shared page) for 5 s, or takes more than half
  the machine's memory (256 MiB to 1.5 GiB). Twice at the same place,
  playback goes on 10 s further; three times in a minute, the video is
  given up. A watchdog thread ends a decoder whose app has gone, even while
  FFmpeg is stuck.
- **Pictures** are converted by swscale straight into slots of a *frame
  pool* shared with the app, at the window's size (each slot FREE, WRITING,
  READY or HELD, changed by compare-and-swap); **sound** by swresample into
  a ring of records that say when each is heard. What the output has played
  is the clock pictures follow (the system clock without sound, or while
  the audio service is away).
- **Timing.** From `FrameDone` the app knows when each frame will be seen,
  and shows the newest picture due by then, presenting only when the
  picture or the controls change. A decoder that falls behind is asked to
  leave out the loop filter, then pictures nothing refers to, then all but
  key frames. Every 10 s the app logs how playback went
  (`videos: playback:`).
- **Seeking** starts a new *generation* of the pool and the ring, so that
  what the decoder made for an older one is passed over.
- **Playback** is a state machine in Videos' library, tested on the host.
  `validation/fakedec` stands in for `media-decoder`, crashing, hanging or
  falling behind when asked; `systest` checks the real decoder (`checkasm`,
  and a sample video against its encoder's MD5s).

## Applications

Applications keep their logic in `no_std` libraries tested on the host,
their packages' (`source/library.rs`, beside the program's `source/main.rs`:
`editor`, `paint`, `calculator`, `videos`, `interceptor`...); the program
around each has the window, the files and the agent's actions, which run
the same code as the keyboard and mouse.

- **The Calculator** works in fractions of 128-bit integers
  (`num-rational`), fractions times π, or 64-bit floats where nothing exact
  will do (most roots, logarithms and sines), so 0.1 + 0.2 is 0.3; a result
  that would not fit gives the float, never a wrong fraction.
- **Paint**'s undo keeps only the 64x64 tiles each step changed, within an
  eighth of the machine's memory (32 MB to 512 MB), and draws an edit under
  way afresh from them. Its oil brush is a tip of bristles that each run dry
  in their own time. The agent paints with up to 2000 strokes in one call
  (`paint_strokes`), each with its own colour, size, opacity and hardness,
  as one step to undo: a picture is a few hundred calls, not one a stroke.
- **The Text Editor**'s library is its editing model: the line buffer,
  selections, grouped undo, search, soft-wrap layout and syntax
  highlighting.
- **Text Editor and Paint** keep how the file was as they read or wrote it.
  Saving over one that another program has changed since asks first, as
  does saving a text of which parts could not be read: neither is lost
  without the user's word, nor by the agent, which has an action of its
  own to replace a file (`replace_file`), one that asks the user.
- **The Browser** (`implementation/applications/browser`) is WPE WebKit,
  ported to Veda with the libraries it stands on and linked into one
  program, which is also WebKit's web and network processes; the window,
  the tabs and what the browser decides (addresses, search, history,
  bookmarks, the session) are Rust, the latter host-tested in the
  browser's library. Pages are composited on the GPU through `egl` when
  there is one, and painted on the CPU otherwise
  ([The web browser](BROWSER.md)).
- **Interceptor** (`implementation/applications/interceptor`), police
  pursuits through a bay city, is the largest OpenGL ES program. Its game
  (`game/`) is everything but the window, the keyboard and the speakers,
  so that its world, physics, drivers, pictures and sounds are tested on
  the host. The bay (a 6.2 km loop of road, 400 buildings, about 1900
  trees) is made at start-up from control points and a seed. It is lit
  physically in half floats with 4x multisampling and drawn instanced
  (about 130 draws a frame); in software it gets less of everything, at a
  resolution that adapts to the frame rate. The simulation steps at 120 Hz
  whatever the frame rate, on libm's floating point everywhere, so that the
  host's tests play the same chases Veda plays.

## The voice agent

The agent service (`implementation/services/agent`) holds the conversation
with its language model: one the models service runs on the computer, or
one of a service's that it asks itself over HTTPS (`web` and `tls`). It
hears and speaks through the models service's listener and voice, on the
computer, and listens for its name while asleep (a voice detector, then
that listener). A
worker thread runs what the language model calls: system functions and
the actions every `ui` application offers over the `agentapp` protocol
(describe, state, invoke). [The agent](AGENT.md) describes it in full.

- **Consent, by identity.** Actions that need consent wait for an approval
  that only the shell may give; only Settings may change the agent's
  settings. The arguments of a call are read before anyone is asked, so
  that what the user allows is what is done, by the copy of the application
  that they were asked about.
- **In the background.** An application the agent needs that is not open
  starts headless, unless the action is for the user to see
  (`proto::agent::Presentation`) or the call asks to show it; one that is
  comes to the front for it. Once no conversation has needed it for three
  minutes, the agent asks it to close, or hands it to the user on the
  taskbar if it would lose work (`agent::background`). Every headless
  window being the agent's, it finds them again when it starts again.
- **The lock.** While the screen is locked, the agent neither listens for
  its name nor holds a conversation ([The lock screen](#the-lock-screen)).
  While it is unlocked, the agent tells the window system that the user is
  there as they talk with it (`agent::presence`), which counts as
  input for the idle lock: in a conversation they asked for (a click,
  Super+Space, its name), when the listener hears them start to speak
  and writes their words, and while its voice answers. Nothing it hears while
  it only listens for its name counts, its name included, nor anything in
  a conversation that a notice started (a reminder that came due): the
  microphone hears whatever is said near the computer (a television,
  people in the room), and if that counted, an unattended computer would
  stay unlocked while anyone talked near it.
- **One account's.** The agent serves the first account, whose settings,
  key, memory and permissions it keeps: in another account's session it
  neither listens nor talks, as while the screen is locked, nor does it
  anything there, or work with that account's applications, so that nothing
  of the first account's reaches another ([Accounts](ACCOUNTS.md)).
- **Private store.** The settings, the keys for language model services,
  memory and permissions live in `/home/.private/agent`; a key may have come
  with the system, in `/system/.private/agent`. The worker reaches the user's files
  through a connection of its own, which has given up private access, and
  checks every path.
- **On the screen.** The agent tells the shell the conversation as it
  goes (`proto::agent`): what was said, in words, and each function it
  calls as a step in plain words (`agent::activity`, `agent::feed`), from
  when it starts to how it ends. The shell may write to it for the user
  (`agent::say`), stop it, and turn its voice off; its instructions follow
  the mode the shell shows. [Agentic Mode](AGENTIC.md) is made of these.
- **The agent's library** (`implementation/services/agent/source/library.rs`)
  holds the decisions that need no I/O (the protocol, the tools and their
  risks, the paths file actions may reach, the prompt, memory, the approval
  policy, the wake word, how each call reads as a step, the conversation
  as the interface is told it), tested on the host.

## Testing

[Developing](DEVELOPING.md) has the commands in full.

| Command | Runs |
|---------|------|
| `cargo automation test` | the host's unit tests, the driver VM programs' tests on Linux, the `gl` tests on the host's GPU through virglrenderer and through the renderer's decoder where the machine has them, then `systest` inside Veda |
| `cargo automation test --ui` | also every GUI and agent script |
| `cargo automation script validation/real/...` | by hand: the scripts that need the Internet, real models or a service's key |

- **Host unit tests** (`validation/unit/`, each crate's at its path in
  `implementation/`) cover every library with platform-independent logic,
  in one Cargo run (`runtime`'s in one of its own, and in another as the
  driver VM's programs use it), and a test of the build
  tool's fails if a crate with tests is left out. The network's check
  802.11 and its cryptography against published vectors, a station against
  an access point, two TCP/IP stacks over a simulated cable, and TLS
  against a rustls server and real certificate chains.
- **`systest`** runs inside Veda: kernel objects, threads, memory (pages
  a process unmaps gone at once for its threads on every processor; a
  mapping put in another's place, which no thread ever finds missing; pages
  a program supplies as others need them, and changes; discardable pages
  taken back, the oldest first, before any process is ended; allocations of
  the kernel's in memory left in single frames),
  copies of processes (copy-on-write: each side's writes its own, however
  early in a program it is made, shared memory shared, a copy costing
  memory only as it is written, the handles that move to it, memory kept
  from it or wiped for it), the
  clocks programs read themselves, the file system, the launcher and what
  it lets an application do (an application spinning on every processor,
  as high as it may, asking without end, sending handles that are not what
  they should be or taking all the memory there is, while the services must
  go on answering), virtual machines whose guests misbehave, crash
  reports, the window system's restart, memory running out (an expendable
  process ended before an application that holds more, then the
  application that holds the most, never the process whose access found
  no page), and the C, C++ and Rust test programs, linked statically and
  dynamically, with the libraries they load (`validation/c`,
  `validation/rust`, `validation/stdcrates`, `validation/plugins`),
  and curl's and Python's checks where the image has them
  (`validation/curl`, `validation/python`).
  `nettest` checks DNS,
  UDP, TCP, HTTP, HTTPS and ping, against a server on the host in the
  network cards' scripts (`nettest local`).
- **GUI scripts** (`validation/ui/*.vts`, in the language of
  `automation/source/script.rs`) drive QEMU through QMP (mouse, keyboard,
  waits on log lines, screenshots) and fail on panics. All are checked
  before the system is built, once, and each boots an overlay of the disk
  image within a deadline. QEMU's machine has an IOMMU, so the driver VM
  runs in every script. The agent's scripts (`validation/agent/*.vts`)
  play the agent's language model themselves, with a test microphone
  fed from the host.
- **Simulated hardware.** `device_manager::gpio::sim` is a GPIO controller
  as its registers behave, which `device-manager` drives when a test's ACPI
  table describes one (`drivervm-gpio.vts`).

## Architectures

Veda runs on AMD64 (x86-64) and ARM64 (AArch64); `cargo automation`
builds for one at a time ([Developing](DEVELOPING.md#architectures)). What
depends on the architecture or its platform is in each component's
`architectures/<architecture>/` directory (a crate's in its `source/`),
reached through its `architecture` module
([Coding conventions](CODING.md) has the rules). On AMD64:

| Component | What is AMD64's (`architectures/amd64/`) |
|-----------|------------------------------------------|
| `implementation/bootloader/` | the kernel's page tables, the framebuffer's memory type, COM1, the TSC, the jump into the kernel (through 32-bit code, `levels`, where the firmware pages with five levels: the kernel does with four) |
| `implementation/kernel/` | see `architecture` in [The kernel](#the-kernel) |
| `implementation/libraries/bootinfo` | the address space the loader hands over, and how the kernel is entered |
| `implementation/libraries/abi` | the calling convention of system calls, the user address space, a virtual processor's registers |
| `implementation/libraries/runtime` | the entry points, the system call instruction, the C runtime's helpers; the driver VM's programs' Linux system calls |
| `implementation/libraries/posix` | Linux's system call numbers and the calls only x86-64 has, the thread pointer |
| `implementation/libraries/elf` | the executables' machine type and relative relocation (on every host, for the tools) |
| `implementation/libraries/build` | the user programs' target |
| `implementation/libraries/{hv,iommu}` | the guests' local APIC, CPUID, memory map, platform discovery, Linux's boot protocol and SVM's formats; the tables of VT-d and AMD-Vi (on every host, for the tests) |
| `implementation/services/{device-manager,driver-virtual-machine,init}` | the PC's own devices (keyboard controller, DMAR or IVRS), the guest's memory map and boot, the I/O ports and IRQs `init` hands out |
| `validation/{systest,c,ui}` | what the tests expect of the architecture, and the GUI scripts that hold only on QEMU's PC |
| `automation/` | the Rust and C targets, the loader's boot path, QEMU's PC (q35, OVMF), its ACPI test tables |
| `.cargo/`, `implementation/ports/` | Cargo's settings of the targets; the ports' settings, patches (binutils, GCC, musl, Linux) and the driver VM kernel's options |

ARM64 has the same parts. Its machines are those of Arm's standards for
operating systems: UEFI with ACPI tables, a GICv3 with an ITS, PSCI, and,
to give devices to guests, an SMMUv3. QEMU's `virt` machine is one. How it
differs from AMD64, beyond names:

| Subject | On ARM64 |
|---------|----------|
| Start | The loader enters the kernel with the MMU off, at the exception level firmware left the processor in, and the kernel sets all its processors up itself, the first as the others (`start`). On AMD64 it is entered with paging on, on the loader's page tables |
| Privilege | One kernel, which runs at EL2 with the Virtualization Host Extensions where firmware leaves it there, and otherwise at EL1, where it has no virtual machines. Its code does not tell them apart: under `E2H`, the `*_EL1` registers name EL2's |
| Address spaces | As on AMD64, but for the two tables: `TTBR1` holds the kernel's half and `TTBR0` a program's, tagged with an ASID, so a switch flushes nothing. When ASIDs run out, processes share one that is flushed as it is loaded. The direct map covers RAM only, as a processor may fetch from anything mapped as memory |
| Page tables | An entry that is valid is replaced in two steps (break before make), and written tables are made visible to the walkers with a barrier. A page fault does not drop a stale translation, so the kernel cleans up after itself |
| TLBs | Invalidated by broadcast (`tlbi ...is`), with no interrupts; only `vm_barrier` sends any |
| Interrupts | GICv3: SGIs are the kernel's inter-processor interrupts, each line of the firmware's an SPI, and a device's MSIs reach the ITS, which tells devices apart: a function given to a guest cannot raise another's interrupts |
| Timer | The virtual timer at EL1, EL2's physical timer at EL2 (`GTDT`), the guest's virtual timer being the guest's |
| Processors | Started through PSCI. The one the firmware boots is the kernel's first, wherever the firmware's tables list it. Floating point and SIMD are switched eagerly; SVE and SME stay off. `PAN` keeps the kernel out of programs' memory but where it means to reach it |
| Instruction caches | New code is made ready to run by what holds for every processor of the machine, which may differ (`CTR_EL0`): the smallest lines, and all of the instruction caches where one of them finds lines by virtual addresses |
| Faults in the kernel | All fatal, on a stack of each processor's own, so that the stack overflow that caused one can be told |
| PCI configuration | ECAM, from the firmware's `MCFG` |
| Programs | Linux's AArch64 system call numbers in the POSIX layer; programs may read the counter, zero cache lines and make their own code run (`DZE`, `UCI`, `UCT`), as compilers' run times expect. As they cannot read the ID registers, `AT_HWCAP` and `AT_HWCAP2` tell them what they can use by themselves (`abi::arm64::hwcap`); a fault is not a signal here, so a probe by `SIGILL` cannot work |
| Memory order | Weak: see [Coding conventions](CODING.md#memory-order) |

## Repository layout

Libraries are crates named after their directory
(`implementation/libraries/runtime` is `runtime`).
[Libraries](DEPENDENCIES.md) lists the third-party ones Veda builds on.

| Path | Contents |
|------|----------|
| `implementation/bootloader/` | UEFI loader (`bootloader`), which the kernel is built into |
| `implementation/kernel/` | microkernel (`kernel`) |
| `implementation/libraries/{abi,bootinfo,initrd,elf}` | shared formats and the kernel ABI |
| `implementation/libraries/{runtime,build}` | user runtime and its allocator, build helper |
| `implementation/libraries/entropy` | the ChaCha20 random number generator and BLAKE2s entropy pool |
| `implementation/libraries/posix` | the POSIX layer under the C library, and under Linux compatibility |
| `implementation/compatibility/linux` | Linux compatibility (`linux-compatibility`): Linux programs, as they were built, run in foreign mode ([Linux programs on Veda](LINUX.md)) |
| `implementation/libraries/{ipc,proto}` | message encoding and the service protocols |
| `implementation/libraries/{raster,font,image}` | vector rasterisation, fonts, images |
| `implementation/libraries/{gfx,ui}` | 2D drawing, the GUI toolkit |
| `implementation/libraries/files` | files for applications: paths, file types and the apps that open them, formatting, VFS access, archives, checksums, thumbnails |
| `implementation/libraries/{glsl,gl,egl}` | the GLSL ES compiler (with its TGSI back end), OpenGL ES 3.0 with its software and GPU (virgl) renderers, and EGL and OpenGL ES's C functions over it |
| `implementation/libraries/audio` | audio formats, resampling, mixing, FFT, the synthesiser, echo cancellation, voice activity detection and level metering |
| `implementation/libraries/acpi` | ACPI: the tables, AML and the machine that runs it, devices and their resources, and a compiler for ASL |
| `implementation/libraries/{hv,iommu}` | what the hypervisor and the IOMMU driver know that touches no hardware: the guests' platform, its ACPI tables and the bridge's ABI, and each architecture's virtual devices, boot protocol and IOMMU tables |
| `implementation/libraries/net` | the networking API for applications |
| `implementation/libraries/tls` | the TLS client for applications: rustls and its pure-Rust cryptography provider |
| `implementation/libraries/web` | URLs, and an HTTP/1.1 client over TCP or TLS |
| `implementation/libraries/bluetooth` | Bluetooth above L2CAP: SDP, AVDTP, the A2DP source, the SBC encoder, the paired devices' file, and the client API ([Bluetooth](BLUETOOTH.md)) |
| `implementation/libraries/{disks,bootorder}` | what an installed Veda shares a computer by: GUID partition tables and where an installation goes on a disk, and the firmware's boot entries and Veda's loader's configuration, as the loader and the installer read and write them ([Installing Veda](INSTALLING.md)), with the firmware's variables, as the loader hands them on to [the driver VM](DRIVERVM.md) |
| `implementation/libraries/encryption` | the encryption of a home: its blocks, its key locked with a password, and what a password can be ([Installing Veda](INSTALLING.md#encrypted-files)) |
| `implementation/libraries/packages` | packages: versions and dependencies, the package and index formats and their signatures, the resolver, and the transactions that install and remove packages and recover ([Packages](PACKAGES.md)) |
| `implementation/services/`, `implementation/drivers/`, `implementation/applications/` | system services (the accounts among them, [Accounts](ACCOUNTS.md)), drivers and applications (the applications with their manifests, `<name>.app`, and what they share in `common`) |
| `implementation/shell/` | the shell ([The shell](#the-shell)): the splash's picture (`components/welcome`), the desktop shell (`components/desktop`), the lock screen (`components/lock`), the screensaver (`components/screensaver`) and what they share (`libraries`) |
| `implementation/guests/linux/` | the driver VM's Linux programs: its `init`, Veda's drivers for Linux (`input`, `alsa`, `net`, `wifi`, `bluetooth`, `kms`), the renderer, and `logkeeper` (the system's log on the live system's stick) |
| `implementation/ports/` | third-party software built from source, most of it with a small patch of Veda's (see its `README.md`): the C toolchain (GCC, binutils, GMP, MPFR, MPC, musl), Rust for Veda's target, FFmpeg and dav1d, curl (with OpenSSL, nghttp2, zlib, Brotli, Zstandard, libpsl and libidn2, built by `curl/build.sh`), the driver VM's Linux (with zlib and elfutils for its build), its own toolchain (the same GCC, binutils and musl, unpatched) and Mesa, the crates Veda changes (smoltcp, zune-jpeg, libc, getrandom, rustix, errno, socket2, mio, tokio), the web engine (WPE WebKit, the libraries it stands on, and the tools their builds run, built by `wpewebkit/build.sh`), and the fonts and certificate authorities, unmodified |
| `implementation/generation/` | host programs that make the system image's media at build time: wallpapers and sample pictures, music and the startup sound, sample videos |
| `validation/` | the unit tests of `implementation/` (`validation/unit`), in-system tests, C and C++ test programs (`validation/c`), Rust's on its standard library (`validation/rust`, `validation/stdcrates`), Linux's (`validation/linux`), the driver VM's (`validation/guests/linux`), GUI and agent scripts |
| `automation/` | build automation, disk image creation, driving QEMU |
| `documentation/` | documentation |
