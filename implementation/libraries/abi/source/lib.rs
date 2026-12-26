// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The Veda kernel ABI.
//!
//! This crate is the single source of truth for the interface between the
//! microkernel and user space: system call numbers and calling convention,
//! status codes, handle rights, object signals, and the plain-data structures
//! exchanged through system calls. It contains no code that depends on being
//! in the kernel or in user space.
//!
//! What depends on the processor's architecture is in [`amd64`] and
//! [`arm64`]
//! (`implementation/libraries/abi/source/architectures/<architecture>/`),
//! that of the architecture compiled for in [`architecture`], and
//! re-exported here: how system calls are made, the page size, the user
//! address space, how threads start, and the registers and exits of virtual
//! processors.
//!
//! # Calling convention
//!
//! A system call takes a call number (see [`nr`]) and up to six arguments,
//! all of them machine words, in the registers [`architecture`] names. It
//! returns a status: non-negative values are success results, negative
//! values are `-(error code)` (see [`Error`]). Some calls return a second
//! value.
//!
//! # Objects and handles
//!
//! Kernel objects (processes, threads, channels, sockets, events, memory
//! objects, interrupts, I/O port ranges, resources, virtual machines and
//! their processors) are only reachable through *handles*: per-process
//! 32-bit names that carry a set of [`Rights`].
//! Handles are capabilities — the only way to gain access to an object is to
//! be given a handle to it (through a channel message or at process start).
//!
//! # Waits and interruptions
//!
//! The calls that wait (`sleep`, `object_wait_one`, `object_wait_many`,
//! `port_wait`, `futex_wait`) end early with [`Error::Interrupted`] when
//! the thread is interrupted ([`nr::THREAD_INTERRUPT`]): how a POSIX
//! signal reaches a thread that waits. Only the threads of a process with
//! a signal entry ([`nr::SIGNAL_ENTRY_SET`]) that have a thread pointer
//! are. Each of those calls takes [`wait_flags`] as its last argument.
//!
//! # Foreign code
//!
//! A thread can run code of another system's ABI, such as a Linux
//! program's, in *foreign mode* ([`nr::FOREIGN_RUN`]): the kernel carries
//! out none of its system calls and handles none of its exceptions, but
//! gives each back to the code that ran it, the *host*, with the
//! registers the foreign code left (a [`ForeignState`]), as a virtual
//! processor's exits go to its monitor. The host is code of the same
//! process, in its own registers and thread pointer, which carries out
//! what the foreign code asked with the process's handles, and runs it
//! again. So foreign code can do nothing its process could not, and
//! no less is checked of it: it reaches the kernel only through its
//! host.

#![no_std]

#[path = "architectures/amd64/mod.rs"]
pub mod amd64;
#[path = "architectures/arm64/mod.rs"]
pub mod arm64;
pub mod startup;

/// The architecture this code is compiled for: what the kernel and programs
/// use. Each architecture's is public on every host, for what describes
/// another's guests (`hv`) and for its tests.
#[cfg(target_arch = "x86_64")]
pub use amd64 as architecture;
#[cfg(target_arch = "aarch64")]
pub use arm64 as architecture;

pub use architecture::barrier;
pub use architecture::{
    ForeignState, PAGE_SIZE, PROGRAM_BASE, PROGRAM_SPAN, ThreadState, USER_SPACE_END, USER_SPACE_START, VcpuState,
    entry_stack_pointer, vcpu_exit,
};

use core::fmt;

/// Where a position-independent program whose image takes `len` bytes is
/// loaded, for the random number `random`: a page of [`PROGRAM_SPAN`]
/// bytes above [`PROGRAM_BASE`] that leaves room for it.
pub fn program_base(len: usize, random: u64) -> usize {
    let pages = (PROGRAM_SPAN.saturating_sub(len.next_multiple_of(PAGE_SIZE)) / PAGE_SIZE).max(1);
    PROGRAM_BASE + (random % pages as u64) as usize * PAGE_SIZE
}

/// A handle value as seen by user space. `0` is never a valid handle.
pub type RawHandle = u32;

/// The invalid handle.
pub const INVALID_HANDLE: RawHandle = 0;

/// Deadline value meaning "wait forever".
pub const DEADLINE_INFINITE: u64 = u64::MAX;

/// Maximum number of data bytes in one channel message.
pub const CHANNEL_MAX_BYTES: usize = 64 * 1024;
/// Maximum number of handles in one channel message.
pub const CHANNEL_MAX_HANDLES: usize = 64;
/// Maximum number of items in one `object_wait_many` call.
pub const WAIT_MANY_MAX: usize = 1024;
/// Maximum number of handles one `process_fork` moves to the process it
/// makes.
pub const FORK_MAX_HANDLES: usize = 4096;
/// Maximum number of registrations a port holds: those waiting, and those
/// done whose packets are not yet taken (`object_wait_async`).
pub const PORT_MAX_REGISTRATIONS: usize = 1 << 16;
/// Maximum number of packets one `port_wait` call takes.
pub const PORT_WAIT_MAX: usize = 256;
/// Maximum length of process and thread names.
pub const NAME_MAX: usize = 32;

/// System call numbers.
pub mod nr {
    // --- misc ---------------------------------------------------------
    /// `debug_write(ptr, len)`: append text to the kernel log.
    pub const DEBUG_WRITE: usize = 0;
    /// `log_read(offset, buf, len) -> bytes` (second value: the next offset).
    pub const LOG_READ: usize = 1;
    /// `clock_get(clock_id) -> nanoseconds`.
    pub const CLOCK_GET: usize = 2;
    /// `sleep(deadline_ns, flags)`: until `deadline_ns`, unless
    /// interrupted.
    pub const SLEEP: usize = 3;
    /// `yield()`.
    pub const YIELD: usize = 4;
    /// `system_info(buf: *mut SystemInfo)`.
    pub const SYSTEM_INFO: usize = 5;
    /// `system_power(resource, action)`.
    pub const SYSTEM_POWER: usize = 6;
    /// `random(buf, len)`: fill a buffer (at most 4096 bytes) with output of
    /// the kernel's cryptographically secure generator.
    pub const RANDOM: usize = 7;
    /// `clock_info(out: *mut ClockInfo)`: how the clocks follow the
    /// processor's clock counter.
    pub const CLOCK_INFO: usize = 8;

    // --- handles and objects ------------------------------------------
    /// `handle_close(h)`.
    pub const HANDLE_CLOSE: usize = 10;
    /// `handle_duplicate(h, rights) -> h2`.
    pub const HANDLE_DUPLICATE: usize = 11;
    /// `handle_replace(h, rights) -> h2` (closes `h`).
    pub const HANDLE_REPLACE: usize = 12;
    /// `object_info(h, topic, buf, len) -> bytes`.
    pub const OBJECT_INFO: usize = 13;
    /// `object_signal(h, clear_mask, set_mask)`: user signals only.
    pub const OBJECT_SIGNAL: usize = 14;
    /// `object_wait_one(h, signals, deadline, flags) -> observed`.
    pub const OBJECT_WAIT_ONE: usize = 15;
    /// `object_wait_many(items: *mut WaitItem, count, deadline, flags) ->
    /// satisfied`.
    pub const OBJECT_WAIT_MANY: usize = 16;

    // --- channels -----------------------------------------------------
    /// `channel_create(out: *mut [RawHandle; 2], flags)` (see
    /// [`channel_flags`](crate::channel_flags)).
    pub const CHANNEL_CREATE: usize = 20;
    /// `channel_write(h, bytes, n_bytes, handles, n_handles)`. The handles
    /// are consumed once their list is read, closed if the write fails.
    /// Neither end of the channel may travel on it, nor a channel that
    /// could reach it through queued messages (`NotSupported`).
    pub const CHANNEL_WRITE: usize = 21;
    /// `channel_read(h, bytes, bytes_cap, handles, handles_cap, out: *mut [u32; 2])`.
    pub const CHANNEL_READ: usize = 22;

    // --- sockets ------------------------------------------------------
    /// `socket_create(out: *mut [RawHandle; 2])`.
    pub const SOCKET_CREATE: usize = 23;
    /// `socket_write(h, buf, len, handles, n_handles) -> bytes written`
    /// (see [`SOCKET_ATOMIC_WRITE`](crate::SOCKET_ATOMIC_WRITE)). The
    /// handles (at most [`CHANNEL_MAX_HANDLES`](crate::CHANNEL_MAX_HANDLES),
    /// none for `n_handles` 0) go with the first byte, which there must be,
    /// as a channel's message carries them: consumed once their list is
    /// read, closed if no byte goes. Neither endpoint of the socket may go,
    /// nor what could reach it through what is queued (`NotSupported`); a
    /// direction holds at most 1024 handles waiting (`LimitReached`).
    pub const SOCKET_WRITE: usize = 24;
    /// `socket_read(h, buf, len, handles, handles_cap, out: *mut [u32; 2])
    /// -> bytes read`; `PeerClosed` at the end of the stream. A read takes
    /// the handles of one write at most (those of the write whose first
    /// byte it reads) and ends before the next write's; up to `handles_cap`
    /// of them go into the caller's table (their values at `handles`), the
    /// rest are closed (all of them for `handles_cap` 0). `out` (if not 0)
    /// gets how many went in and how many were closed.
    pub const SOCKET_READ: usize = 25;
    /// `socket_shutdown(h, what)`: this endpoint writes no more, or reads no
    /// more, or both ([`shutdown_flags`](super::shutdown_flags)). The rest
    /// of a stream that ends so is still read; the writes to it fail with
    /// `BadState`. Whoever waits for either at once waits no more.
    pub const SOCKET_SHUTDOWN: usize = 26;
    /// `socket_peek(h, buf, len) -> bytes`: what `socket_read` would read,
    /// left to be read (the handles stay with it).
    pub const SOCKET_PEEK: usize = 27;

    // --- events -------------------------------------------------------
    /// `event_create() -> h`.
    pub const EVENT_CREATE: usize = 30;

    // --- memory objects -----------------------------------------------
    /// `vmo_create(size, flags) -> h`.
    pub const VMO_CREATE: usize = 40;
    /// `vmo_read(h, offset, buf, len)`.
    pub const VMO_READ: usize = 41;
    /// `vmo_write(h, offset, buf, len)`.
    pub const VMO_WRITE: usize = 42;
    /// `vmo_get_size(h) -> size`.
    pub const VMO_GET_SIZE: usize = 43;
    /// `vmo_create_physical(resource, paddr, size, cache_policy) -> h`.
    pub const VMO_CREATE_PHYSICAL: usize = 44;
    /// `vmo_create_contiguous(resource, size, flags) -> h` (DMA memory;
    /// flags from [`dma_flags`](crate::dma_flags)).
    pub const VMO_CREATE_CONTIGUOUS: usize = 45;
    /// `vmo_phys_addr(h, offset) -> paddr` (contiguous/physical VMOs only).
    pub const VMO_PHYS_ADDR: usize = 46;
    /// `vmo_pages(resource, h, offset, count, out) -> count`: the physical
    /// addresses of `count` pages of a VMO from `offset` (page-aligned),
    /// committed first, written to `out` (a `u64` each), for a device to
    /// reach them (a DMA resource). They stay the VMO's while it lives:
    /// pages never move, and only private memory gives pages back.
    pub const VMO_PAGES: usize = 47;
    /// `vmo_set_size(h, size)`: grows a VMO of anonymous memory to `size`
    /// bytes (rounded up to pages), which read as zeros. VMOs never shrink:
    /// no mapping of one ever covers memory it no longer has. Needs
    /// `WRITE`.
    pub const VMO_SET_SIZE: usize = 48;
    /// `vmo_create_slice(h, offset, size) -> h`: a VMO for `size` bytes
    /// (rounded up to pages) of a physical VMO's memory from `offset`
    /// (page-aligned), with the handle's rights: the same memory, which
    /// neither VMO owns, as a program shares the pages of the system image
    /// it runs from; or of a pager's memory ([`PAGER_CREATE_VMO`]), which
    /// either keeps in use. Needs `DUPLICATE`; `NotSupported` for a VMO that
    /// owns its pages, `OutOfRange` past its end.
    pub const VMO_CREATE_SLICE: usize = 49;

    // --- address spaces -----------------------------------------------
    /// `vm_map(process, vmo, vmo_offset, len, addr, flags) -> addr`.
    pub const VM_MAP: usize = 50;
    /// `vm_unmap(process, addr, len)`.
    pub const VM_UNMAP: usize = 51;
    /// `vm_protect(process, addr, len, flags)`.
    pub const VM_PROTECT: usize = 52;
    /// `vm_allocate(process, len, addr, flags) -> addr`: maps `len` bytes
    /// of new zero-filled memory that belongs to the mapping alone (no VMO
    /// handle reaches it), so its pages are freed as soon as they are
    /// unmapped or decommitted. `addr` and `flags` as for `vm_map`.
    pub const VM_ALLOCATE: usize = 53;
    /// `vm_decommit(process, addr, len)`: frees the pages of
    /// `[addr, addr+len)`, which `vm_allocate` memory must cover completely;
    /// they read as zeros from then on. The mappings stay.
    pub const VM_DECOMMIT: usize = 54;
    /// `vm_barrier()`: every processor running a thread of the calling
    /// process goes through a full memory barrier before the call returns,
    /// as Linux's `membarrier` has them (`MEMBARRIER_CMD_PRIVATE_EXPEDITED`):
    /// the memory accesses of each of those threads are in program order
    /// on either side of the call, so that a thread that publishes data
    /// needs no barrier of its own in the threads that read it (C
    /// libraries' dynamic linkers giving every thread a library's
    /// thread-local storage, garbage collectors, read-copy-update).
    pub const VM_BARRIER: usize = 55;
    /// `vm_inherit(process, addr, len, set, clear)`: changes what a process
    /// `process_fork` makes has of `[addr, addr+len)`, which must be mapped
    /// completely (`NotFound`), splitting mappings at its ends as needed:
    /// the [`inherit_flags`](crate::inherit_flags) of `set` are set there,
    /// and those of `clear` cleared (`InvalidArgs` for one in both, or one
    /// unknown). Setting [`ZERO`](crate::inherit_flags::ZERO) needs private
    /// memory (`vm_allocate`'s) throughout (`NotSupported`). A call refused
    /// changes nothing.
    pub const VM_INHERIT: usize = 56;

    // --- processes and threads ----------------------------------------
    /// `process_create(name, name_len, max_priority) -> h`: a process whose
    /// threads run at `max_priority` at most (see
    /// [`priority`](crate::priority)), or at the caller's maximum if that is
    /// lower; 0 gives it the caller's (`InvalidArgs` above
    /// [`REALTIME`](crate::priority::REALTIME)).
    pub const PROCESS_CREATE: usize = 60;
    /// `process_start(process, thread, entry, stack, arg_handle, arg1)`:
    /// `BadState` once the process has terminated (killed before it
    /// started, say). The bootstrap handle `arg_handle`, which needs
    /// `TRANSFER`, is consumed, closed if the start fails.
    pub const PROCESS_START: usize = 61;
    /// `process_exit(code) -> !`.
    pub const PROCESS_EXIT: usize = 62;
    /// `process_kill(h, flags, signal)`: ends the process (flags from
    /// [`kill_flags`](crate::kill_flags)): as if by POSIX signal `signal`
    /// (1 to 64), its exit code [`EXIT_CODE_SIGNALED`](crate::EXIT_CODE_SIGNALED)
    /// less the signal; with 0, killed ([`EXIT_CODE_KILLED`](crate::EXIT_CODE_KILLED)).
    pub const PROCESS_KILL: usize = 63;
    /// `thread_create(process, name, name_len) -> h`: a thread of the
    /// process at [`priority::NORMAL`](crate::priority::NORMAL), or at the
    /// process's maximum if that is lower; `BadState` once the process is
    /// ending (killed) or has terminated.
    pub const THREAD_CREATE: usize = 64;
    /// `thread_start(thread, entry, stack, arg0, arg1)`: `BadState` for a
    /// thread that has started, or whose process has terminated.
    pub const THREAD_START: usize = 65;
    /// `thread_exit() -> !`.
    pub const THREAD_EXIT: usize = 66;
    /// `thread_set_priority(h, priority)`; `h` 0 is the calling thread.
    /// `priority` is from 1 to [`priority::REALTIME`](crate::priority::REALTIME),
    /// and at most the maximum of the thread's process and of the caller's
    /// (`AccessDenied` above it, see [`process_create`](PROCESS_CREATE)).
    pub const THREAD_SET_PRIORITY: usize = 67;
    /// `thread_set_tls(value)`: the calling thread's thread pointer, through
    /// which it finds its thread-local storage (see
    /// [`architecture`](crate::architecture)).
    pub const THREAD_SET_TLS: usize = 68;
    /// `process_list(buf: *mut ProcessInfo, cap) -> total`.
    pub const PROCESS_LIST: usize = 69;
    /// `process_open(resource, koid) -> h`.
    pub const PROCESS_OPEN: usize = 70;
    /// `thread_set_exit_futex(addr)`: when the calling thread ends with
    /// `thread_exit`, the kernel stores zero to the 32-bit word at `addr`
    /// and wakes one `futex_wait`er on it (0 = nothing to do). Thread
    /// libraries join with this: the word changes only once the thread no
    /// longer runs on its stack.
    pub const THREAD_SET_EXIT_FUTEX: usize = 71;
    /// `process_restrict(flags)`: takes abilities from the calling process,
    /// for good ([`restrict`](crate::restrict)). What it holds already
    /// (handles, mappings) stays.
    pub const PROCESS_RESTRICT: usize = 72;
    /// `thread_suspend(h)`: stops a thread, which runs no user code from
    /// then on until as many `thread_resume`s as suspensions; returns once
    /// it is stopped (signal [`SUSPENDED`](crate::signals::SUSPENDED)), its
    /// user registers saved for `thread_read_state`. Not the caller itself
    /// (`InvalidArgs`); needs `MANAGE`. A thread stopped in a system call
    /// finishes the call first.
    pub const THREAD_SUSPEND: usize = 73;
    /// `thread_resume(h)`: undoes one `thread_suspend` (`BadState` if none
    /// is in force); the thread runs again once none is.
    pub const THREAD_RESUME: usize = 74;
    /// `thread_read_state(h, buf: *mut ThreadState)`: the user registers of
    /// a thread `thread_suspend` stopped (`BadState` otherwise), as it left
    /// user code: the architecture's [`ThreadState`](crate::ThreadState).
    /// Needs `MANAGE`.
    pub const THREAD_READ_STATE: usize = 77;
    /// `thread_self() -> h`: a handle to the calling thread, with `MANAGE`
    /// (a thread library keeps its threads' handles; this gives one to the
    /// thread the process started with).
    pub const THREAD_SELF: usize = 78;
    /// `process_fork(handles: *const RawHandle, count) -> h`: a process
    /// that is a copy of the calling one, as Unix's `fork` makes, and a
    /// handle to it (with the rights of one to a process it started); in
    /// the copy, the call returns 0. The copy has one thread, which goes on
    /// from the call as the calling thread does, with its registers, its
    /// vector registers and its thread pointer. Its memory is the caller's
    /// as it is at the call, each mapping in its place:
    ///
    /// * memory that is the caller's own is copied: anonymous memory that
    ///   nothing reaches but the caller's mappings (its private memory, and
    ///   VMOs mapped through handles closed since), unless mapped with
    ///   [`map_flags::SHARED`](crate::map_flags::SHARED). Each page is one
    ///   for both until either writes it, which then has a copy of its own
    ///   (copy-on-write);
    /// * other memory (that a handle or another process reaches, physical
    ///   memory, `SHARED` mappings) is the same VMO, shared, if the handle
    ///   it was mapped with may be transferred (`TRANSFER`), as the caller
    ///   could have given it the VMO; it is not there otherwise;
    /// * but for what [`VM_INHERIT`] says: a range kept from the copy
    ///   ([`inherit_flags::OMIT`](crate::inherit_flags::OMIT)) is not
    ///   there, and one wiped for it ([`ZERO`](crate::inherit_flags::ZERO))
    ///   is new zero-filled memory (wiped for its own copies too): the copy
    ///   holds nothing of what either holds here.
    ///
    /// Its handle table has the caller's names, none of which reaches
    /// anything (each is closed), but the `count` names at `handles` (at
    /// most [`FORK_MAX_HANDLES`](crate::FORK_MAX_HANDLES)), each the
    /// caller's, with `TRANSFER`, and once: those handles move to it, under
    /// the same names, so that what its memory says of them holds there.
    /// Nothing moves if the call fails. It has the caller's name, maximum
    /// priority, memory class, restrictions and signal entry (its thread
    /// taking the signals other processes send it), no signal sent it yet,
    /// and the caller for its parent. Needs what `process_create` needs;
    /// `BadState` from a process that is ending.
    pub const PROCESS_FORK: usize = 111;
    /// `process_set_memory_class(h, class)`: what the system ends first
    /// when memory runs out ([`memory_class`](crate::memory_class)); `h` 0
    /// is the calling process, another needs `MANAGE`. A process starts in
    /// its creator's class, and only moves on towards
    /// [`EXPENDABLE`](crate::memory_class::EXPENDABLE) (`AccessDenied`
    /// back): no process can shield one it starts, or itself, more than it
    /// is shielded.
    pub const PROCESS_SET_MEMORY_CLASS: usize = 79;

    // --- futexes ------------------------------------------------------
    /// `futex_wait(addr, expected, deadline, flags)`: waits on the futex of
    /// the 32-bit word at `addr` while the word holds `expected`
    /// (`ShouldWait` at once if it does not), until a `futex_wake`, the
    /// deadline or an interruption. A futex is the word in the memory that
    /// holds it: a word of a VMO is one futex in every mapping of the VMO,
    /// in every process that maps it (what process-shared locks and
    /// semaphores wait on); one of private memory (`vm_allocate`) is the
    /// process's.
    pub const FUTEX_WAIT: usize = 75;
    /// `futex_wake(addr, count) -> woken`: wakes up to `count` threads
    /// waiting on the futex of the word at `addr`.
    pub const FUTEX_WAKE: usize = 76;

    // --- hardware access (requires resources) -------------------------
    /// `resource_create(parent, kind, base, size) -> h`.
    pub const RESOURCE_CREATE: usize = 80;
    /// `ioport_create(resource, base, count) -> h`.
    pub const IOPORT_CREATE: usize = 81;
    /// `ioport_read(h, port, width) -> value`.
    pub const IOPORT_READ: usize = 82;
    /// `ioport_write(h, port, width, value)`.
    pub const IOPORT_WRITE: usize = 83;
    /// `irq_create(resource, irq, flags) -> h`.
    pub const IRQ_CREATE: usize = 84;
    /// `irq_ack(h)`: re-arm an interrupt after handling it.
    pub const IRQ_ACK: usize = 85;
    /// `msi_create(resource, device, limit, out: *mut MsiInfo) -> h`: an
    /// MSI of PCI function `device` (its requester id: bus << 8 | device <<
    /// 3 | function, on segment 0), which the resource must name
    /// ([`resource_kind::PCI`](crate::resource_kind::PCI)). When the IOMMU
    /// remaps interrupts, only that function can raise it. `LimitReached`
    /// if the function has `limit` MSIs already (one whose last handle is
    /// closed no longer counts), or no vector is free.
    pub const MSI_CREATE: usize = 86;
    /// `irq_create_software(flags, ended) -> h`: an interrupt the caller
    /// raises (`irq_raise`), for the lines of an interrupt controller it
    /// drives itself (a GPIO controller's pins): an edge, or with
    /// [`irq_flags::LEVEL`](crate::irq_flags::LEVEL) a level-triggered
    /// one, raised until it is ended (`irq_ack`, or a guest's
    /// end-of-interrupt while it is bound to a virtual processor), which
    /// signals event `ended` (a handle with [`Rights::SIGNAL`]; 0 for
    /// none). The handle has `SIGNAL`, which raising takes: a duplicate
    /// without it is for whoever the interrupt is for.
    pub const IRQ_CREATE_SOFTWARE: usize = 87;
    /// `irq_raise(h)`: raises an interrupt made by `irq_create_software`, as
    /// a line raises its own.
    pub const IRQ_RAISE: usize = 88;

    // --- virtual machines (requires a hypervisor resource) ------------
    /// `guest_create(resource, cpus) -> h`: a virtual machine with an
    /// empty guest-physical address space, which will have `cpus`
    /// processors, numbered 0 to `cpus` - 1 (what the processors tell the
    /// guest).
    pub const GUEST_CREATE: usize = 90;
    /// `guest_map(guest, vmo, vmo_offset, len, gpa, flags)`: makes `len`
    /// bytes of a VMO the guest's memory at guest-physical address `gpa`
    /// (page-aligned), with the access `flags` give (READ, WRITE,
    /// EXECUTE of [`map_flags`](crate::map_flags)), cached as the VMO is.
    /// Every page is committed and stays so while it is mapped;
    /// `NotSupported` for a pager's memory.
    pub const GUEST_MAP: usize = 91;
    /// `guest_unmap(guest, gpa, len)`: removes the guest's memory in
    /// `[gpa, gpa+len)`; no processor or device reaches it afterwards.
    pub const GUEST_UNMAP: usize = 92;
    /// `vcpu_create(guest, id, state: *const VcpuState) -> h`: virtual
    /// processor number `id` of the guest (as its interrupt controller
    /// knows it), in `state`.
    pub const VCPU_CREATE: usize = 93;
    /// `vcpu_run(vcpu, exit: *mut VcpuExit)`: runs the virtual processor
    /// until it needs its virtual machine monitor (see [`VcpuExit`]), on
    /// the calling thread.
    pub const VCPU_RUN: usize = 94;
    /// `vcpu_interrupt(vcpu, vector)`: raises an interrupt at the virtual
    /// processor's interrupt controller (from any thread).
    pub const VCPU_INTERRUPT: usize = 95;
    /// `vcpu_read_state(vcpu, out: *mut VcpuState)`: the virtual
    /// processor's registers, while no thread runs it.
    pub const VCPU_READ_STATE: usize = 96;
    /// `guest_attach_device(guest, resource, device)`: gives the guest PCI
    /// function `device` (a requester id, which the resource must name):
    /// its DMA reaches the guest's memory from now on, translated as the
    /// guest's processors' accesses are, and nothing else; when the guest
    /// ends, it reaches nothing. Needs the IOMMU (`NotSupported`); `Busy`
    /// if another guest has the function.
    pub const GUEST_ATTACH_DEVICE: usize = 97;
    /// `vcpu_bind_interrupt(vcpu, interrupt, vector)`: the interrupt
    /// raises `vector` (an interrupt's, not an exception's) at the virtual
    /// processor's interrupt controller from now on, instead of
    /// signaling: an edge (an MSI, an
    /// edge-triggered line) as an edge; a level-triggered line as a
    /// level-triggered interrupt, the line masked from when it fires until
    /// the guest's end-of-interrupt of the vector (if it is still bound
    /// then; `irq_ack` unmasks it too). Binding it again moves it; vector
    /// 0 unbinds it (it signals again).
    pub const VCPU_BIND_INTERRUPT: usize = 98;
    /// `port_create() -> h`: a port, where the signals of many objects are
    /// waited for at once ([`super::PortPacket`]). Its handle cannot be
    /// transferred: what it hears of is its process's.
    pub const PORT_CREATE: usize = 99;
    /// `object_wait_async(h, port, key, signals)`: once any of `signals`
    /// is active on `h`'s object (at once, if one is), the port gets a
    /// packet with `key` and the signals active then, and the
    /// registration is done: one packet each, registered again for more.
    /// `h` needs `WAIT`, the port `WRITE`. `LimitReached` if the port holds
    /// [`super::PORT_MAX_REGISTRATIONS`] already; a port cannot be waited
    /// for so (`NotSupported`).
    pub const OBJECT_WAIT_ASYNC: usize = 100;
    /// `object_wait_async_cancel(h, port, key)`: undoes the registrations
    /// on `h`'s object with `key`, and drops the packets of `key` the port
    /// holds. It is not an error that there are none.
    pub const OBJECT_WAIT_ASYNC_CANCEL: usize = 101;
    /// `port_wait(port, packets: *mut PortPacket, max, deadline, flags) ->
    /// count`:
    /// waits until the port holds a packet, or `deadline`; takes up to
    /// `max` (at most [`super::PORT_WAIT_MAX`]), oldest first. The port
    /// needs `READ`.
    pub const PORT_WAIT: usize = 102;

    // --- pagers (making one requires a resource) ----------------------
    /// `pager_create(resource) -> h`: a pager, through which the calling
    /// process supplies memory a page at a time, as each is first touched
    /// (a file system the files that programs map). Whoever touches that
    /// memory waits for the process, so not every program may: `AccessDenied`
    /// if `resource` is for something else than
    /// [`PAGER`](super::resource_kind::PAGER). `READABLE` while requests
    /// wait for it ([`PAGER_TAKE`]). Its handle cannot be transferred:
    /// requests are taken and memory opened with `READ`, the rest done with
    /// `WRITE`. As its last handle closes, whoever waits for a page of its
    /// memory, or touches one that is not there, faults.
    pub const PAGER_CREATE: usize = 112;
    /// `pager_create_vmo(pager, size, key) -> h`: a VMO of `size` bytes
    /// (rounded up to pages) whose pages the pager supplies: none is there
    /// at first. Its handle reads and maps, to read or to execute, and
    /// writes nothing; a slice of it (`vmo_create_slice`) is the same
    /// memory. A thread that touches a page that is not there waits until
    /// it is supplied; a call that reads one waits so too, but in the
    /// pager's own process, which would wait for itself, it fails with
    /// `ShouldWait`. `key` names the memory in the pager's requests:
    /// `AlreadyExists` if memory of it is still used, `LimitReached` if the
    /// pager has [`super::PAGER_MAX_MEMORIES`] keys.
    pub const PAGER_CREATE_VMO: usize = 113;
    /// `pager_open_vmo(pager, key) -> h`: another handle to the memory of
    /// `key`, as `pager_create_vmo` gave it; `NotFound` once no handle to
    /// it and no mapping of it is left.
    pub const PAGER_OPEN_VMO: usize = 114;
    /// `pager_take(pager, requests: *mut PagerRequest, max) -> count`:
    /// takes up to `max` (at most [`super::PAGER_TAKE_MAX`]) of the
    /// requests that wait, oldest first, without waiting for one
    /// ([`super::PagerRequest`]).
    pub const PAGER_TAKE: usize = 115;
    /// `pager_supply(pager, key, offset, buf, len)`: the bytes at `buf` are
    /// those of the memory of `key` from `offset` (page-aligned), whole
    /// pages, but for the last page of the memory, whose rest is zeros. A
    /// page that is there already stays as it is ([`PAGER_UPDATE`] changes
    /// it), and more may be supplied than was asked for. `NotFound` if the
    /// memory is no longer used.
    pub const PAGER_SUPPLY: usize = 116;
    /// `pager_fail(pager, key, offset, len)`: the pages cannot be had: the
    /// threads that wait for one of them fault, the calls that do fail with
    /// `Io`. Whoever touches one later asks for it again. `NotFound` if the
    /// memory is no longer used.
    pub const PAGER_FAIL: usize = 117;
    /// `pager_update(pager, key, offset, buf, len)`: the bytes of the memory
    /// of `key` from `offset` on are now those at `buf`, or zeros if `buf`
    /// is 0. In its pages that are there they change, for all who have
    /// them; those that are not are supplied with what they are by then.
    /// `NotFound` if the memory is no longer used.
    pub const PAGER_UPDATE: usize = 118;

    // --- signals ------------------------------------------------------
    /// `signal_entry_set(entry)`: where the calling process's threads go
    /// when they are interrupted (`thread_interrupt`, or a signal another
    /// process sends: `process_signal`), as the architecture's "Signal
    /// entry" says ([`architecture`](crate::architecture)); the calling
    /// thread becomes the one that other processes' signals interrupt
    /// (another of the process's, once it has ended), and is interrupted
    /// at once if signals wait for it. Until a process has an entry, a
    /// signal another sends it does as [`PROCESS_SIGNALS_INHERITED`] says
    /// of it, or else ends it if it ends a process by default
    /// ([`posix_signal::ends_process`](crate::posix_signal::ends_process)),
    /// and does nothing otherwise.
    pub const SIGNAL_ENTRY_SET: usize = 103;
    /// `process_signal(h, signal, flags)`: sends the process POSIX signal
    /// `signal` (1 to [`posix_signal::MAX`](crate::posix_signal::MAX)); `h`
    /// needs `SIGNAL`, and `MANAGE` with
    /// [`kill_flags::DESCENDANTS`](crate::kill_flags::DESCENDANTS), which
    /// sends it to the processes it started too, and those they started.
    /// A process with a signal entry finds it among the signals it takes
    /// (`signal_take`), and its receiving thread is interrupted; one
    /// without is ended or not as [`SIGNAL_ENTRY_SET`] says.
    /// [`posix_signal::KILL`](crate::posix_signal::KILL) ends a process
    /// whatever it has.
    pub const PROCESS_SIGNAL: usize = 104;
    /// `signal_take(out: *mut SentSignals) -> count`: takes the signals
    /// other processes sent the calling process since it last took them
    /// ([`super::SentSignals`]), and says how many; an interruption the
    /// calling thread deferred is over.
    pub const SIGNAL_TAKE: usize = 105;
    /// `thread_interrupt(h)`: interrupts a thread of the calling process
    /// (`MANAGE`): the wait it is in or begins ends with
    /// [`Interrupted`](crate::Error::Interrupted), and once it has a
    /// thread pointer, its next return to user code runs its process's
    /// signal entry. Interruptions until then are one.
    pub const THREAD_INTERRUPT: usize = 106;
    /// `signal_return(registers, flags) -> !`: resumes the user registers
    /// at `registers`, which the signal entry was given (as they were, or
    /// changed), every one as it is: the architecture's
    /// [`ThreadState`](crate::ThreadState), whose thread pointer is not
    /// taken. `InvalidArgs` for registers user code cannot have. With
    /// [`signal_return_flags::DEFER`](crate::signal_return_flags::DEFER),
    /// the thread could not act on its interruption where it was.
    pub const SIGNAL_RETURN: usize = 107;
    /// `process_self() -> h`: a handle to the calling process, with the
    /// rights of one to a process it started.
    pub const PROCESS_SELF: usize = 108;
    /// `process_signals_inherited(h, ignored, blocked)`: the signals a
    /// process not started yet (`MANAGE`; `BadState` once started) has
    /// from the one starting it as ignored and as blocked, as a program
    /// keeps them over `exec`: until it has a signal entry, another
    /// process's signal of `ignored` does nothing to it, and one of
    /// `blocked` waits among the signals it takes. Bit `n - 1` is signal
    /// `n`; [`posix_signal::KILL`](crate::posix_signal::KILL) is never
    /// ignored or blocked.
    pub const PROCESS_SIGNALS_INHERITED: usize = 109;
    /// `process_start_in_place(process, thread, entry, stack, arg_handle,
    /// arg1)`: starts a process as [`PROCESS_START`] does, one the caller
    /// made (`SIGNAL` and `MANAGE`), whose program takes the place of its
    /// own as `exec` has it: the caller stands in for it, for good, from
    /// before it runs. A signal another process sends the caller goes to
    /// that one, `KILL` among them, and one sent to a job goes to it once;
    /// and it ends as the caller does, if it has not ended by then.
    /// `AccessDenied` for a process another made, `BadState` for a caller
    /// that stands in for one.
    pub const PROCESS_START_IN_PLACE: usize = 119;

    // --- foreign code ---------------------------------------------------
    /// `foreign_run(state: *mut ForeignState, flags) -> exit`: runs the
    /// calling thread's foreign code (see "Foreign code" above) from the
    /// registers and thread pointer at `state`, until it makes a system
    /// call or takes an exception the kernel does not resolve (a page
    /// fault where nothing is mapped, say); then its registers as it left
    /// them are at `state`, with the exception's details, and the call
    /// returns which it was ([`foreign_exit`](crate::foreign_exit)). The
    /// calling thread's own registers and thread pointer are as they were.
    /// It ends as a wait does when the thread is interrupted
    /// ([`Interrupted`](crate::Error::Interrupted), the registers at
    /// `state` as the foreign code left them): at once if it was, or with
    /// [`wait_flags::DEFERRED`](crate::wait_flags::DEFERRED) if it
    /// deferred an interruption, without running the foreign code.
    /// `InvalidArgs` for registers user code cannot have: an instruction
    /// or stack pointer outside user space, or a thread pointer the
    /// processor does not take (on AMD64 a non-canonical one; any other
    /// is foreign code's own, as user code can set it). A thread killed
    /// meanwhile ends there, as it would in a wait.
    pub const FOREIGN_RUN: usize = 110;
}

/// Error codes returned (negated) by system calls.
#[repr(i32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// An argument was invalid.
    InvalidArgs = 1,
    /// The handle does not exist in the caller's handle table.
    BadHandle = 2,
    /// The handle refers to an object of the wrong type.
    WrongType = 3,
    /// The handle lacks the rights required for the operation.
    AccessDenied = 4,
    /// Not enough memory.
    NoMemory = 5,
    /// The requested entity does not exist.
    NotFound = 6,
    /// The operation would block (non-blocking call, empty queue, ...).
    ShouldWait = 7,
    /// The deadline passed.
    TimedOut = 8,
    /// The other end of a channel was closed.
    PeerClosed = 9,
    /// The supplied buffer is too small.
    BufferTooSmall = 10,
    /// An offset or address lies outside the valid range.
    OutOfRange = 11,
    /// The entity already exists.
    AlreadyExists = 12,
    /// The operation is not supported by this object or system.
    NotSupported = 13,
    /// The object is in the wrong state for the operation.
    BadState = 14,
    /// The operation was cancelled.
    Canceled = 15,
    /// A resource limit was reached.
    LimitReached = 16,
    /// The resource is busy.
    Busy = 17,
    /// An I/O error occurred.
    Io = 18,
    /// Internal kernel error.
    Internal = 19,
    /// A user pointer was invalid.
    Fault = 20,
    /// Unknown system call number.
    UnknownSyscall = 21,
    /// The thread was interrupted while it waited (`thread_interrupt`).
    Interrupted = 22,
}

impl Error {
    /// All error codes, for lookups.
    pub const ALL: [Error; 22] = [
        Error::InvalidArgs,
        Error::BadHandle,
        Error::WrongType,
        Error::AccessDenied,
        Error::NoMemory,
        Error::NotFound,
        Error::ShouldWait,
        Error::TimedOut,
        Error::PeerClosed,
        Error::BufferTooSmall,
        Error::OutOfRange,
        Error::AlreadyExists,
        Error::NotSupported,
        Error::BadState,
        Error::Canceled,
        Error::LimitReached,
        Error::Busy,
        Error::Io,
        Error::Internal,
        Error::Fault,
        Error::UnknownSyscall,
        Error::Interrupted,
    ];

    /// Converts a positive error code back into an [`Error`].
    pub fn from_code(code: i32) -> Option<Error> {
        Error::ALL.iter().copied().find(|e| *e as i32 == code)
    }

    /// Encodes the error as a raw syscall return value.
    pub const fn as_return(self) -> isize {
        -(self as i32 as isize)
    }

    /// Decodes a raw syscall return value.
    pub fn from_return(ret: isize) -> core::result::Result<usize, Error> {
        if ret >= 0 { Ok(ret as usize) } else { Err(Error::from_code((-ret) as i32).unwrap_or(Error::Internal)) }
    }

    pub const fn description(self) -> &'static str {
        match self {
            Error::InvalidArgs => "invalid arguments",
            Error::BadHandle => "bad handle",
            Error::WrongType => "wrong object type",
            Error::AccessDenied => "access denied",
            Error::NoMemory => "out of memory",
            Error::NotFound => "not found",
            Error::ShouldWait => "operation would block",
            Error::TimedOut => "timed out",
            Error::PeerClosed => "peer closed",
            Error::BufferTooSmall => "buffer too small",
            Error::OutOfRange => "out of range",
            Error::AlreadyExists => "already exists",
            Error::NotSupported => "not supported",
            Error::BadState => "bad state",
            Error::Canceled => "canceled",
            Error::LimitReached => "limit reached",
            Error::Busy => "busy",
            Error::Io => "I/O error",
            Error::Internal => "internal error",
            Error::Fault => "invalid user pointer",
            Error::UnknownSyscall => "unknown system call",
            Error::Interrupted => "interrupted",
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.description())
    }
}

/// Result type used throughout the ABI.
pub type Result<T> = core::result::Result<T, Error>;

/// The rights attached to a handle.
#[repr(transparent)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Rights(pub u32);

impl Rights {
    pub const NONE: Rights = Rights(0);
    /// May be duplicated.
    pub const DUPLICATE: Rights = Rights(1 << 0);
    /// May be sent to another process through a channel.
    pub const TRANSFER: Rights = Rights(1 << 1);
    /// May read (channel messages, VMO contents, port input).
    pub const READ: Rights = Rights(1 << 2);
    /// May write (channel messages, VMO contents, port output).
    pub const WRITE: Rights = Rights(1 << 3);
    /// VMO may be mapped executable.
    pub const EXECUTE: Rights = Rights(1 << 4);
    /// VMO may be mapped.
    pub const MAP: Rights = Rights(1 << 5);
    /// May query object information.
    pub const GET_INFO: Rights = Rights(1 << 6);
    /// May change user signals; may send a process POSIX signals.
    pub const SIGNAL: Rights = Rights(1 << 7);
    /// May wait on the object.
    pub const WAIT: Rights = Rights(1 << 8);
    /// May control a process/thread (map into it, start, kill, prioritise).
    pub const MANAGE: Rights = Rights(1 << 9);

    pub const BASIC: Rights = Rights(Self::DUPLICATE.0 | Self::TRANSFER.0 | Self::GET_INFO.0 | Self::WAIT.0);
    pub const IO: Rights = Rights(Self::READ.0 | Self::WRITE.0);
    pub const ALL: Rights = Rights(0x3FF);

    pub const fn contains(self, other: Rights) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn union(self, other: Rights) -> Rights {
        Rights(self.0 | other.0)
    }

    pub const fn intersect(self, other: Rights) -> Rights {
        Rights(self.0 & other.0)
    }
}

impl core::ops::BitOr for Rights {
    type Output = Rights;
    fn bitor(self, rhs: Rights) -> Rights {
        self.union(rhs)
    }
}

impl fmt::Debug for Rights {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Rights({:#x})", self.0)
    }
}

/// What an endpoint of a socket stops doing (`socket_shutdown`).
pub mod shutdown_flags {
    /// It writes no more: its peer reads to the end of what was written.
    pub const WRITE: u32 = 1 << 0;
    /// It reads no more, past what was written to it: its peer's writes fail.
    pub const READ: u32 = 1 << 1;
}

/// Object signal bits, observed through `object_wait_*`.
pub mod signals {
    /// A channel has a message queued, or a socket has bytes to read.
    pub const READABLE: u32 = 1 << 0;
    /// A channel can accept another message, or a socket another
    /// [`SOCKET_ATOMIC_WRITE`](crate::SOCKET_ATOMIC_WRITE) bytes; or a write
    /// to the socket fails at once, as this endpoint writes no more.
    pub const WRITABLE: u32 = 1 << 1;
    /// The other end of the channel or socket has been closed (every
    /// handle to it).
    pub const PEER_CLOSED: u32 = 1 << 2;
    /// Event or interrupt is signalled.
    pub const SIGNALED: u32 = 1 << 3;
    /// Process or thread has terminated.
    pub const TERMINATED: u32 = 1 << 4;
    /// The peer of a socket writes no more: what is buffered is the rest
    /// of the stream.
    pub const PEER_WRITE_DISABLED: u32 = 1 << 5;
    /// A thread is stopped for a `thread_suspend`: it runs no user code,
    /// and its user registers are saved, until it is resumed.
    pub const SUSPENDED: u32 = 1 << 6;
    /// Signals reserved for applications (settable with `object_signal`).
    pub const USER_ALL: u32 = 0xFF00_0000;
    pub const USER_0: u32 = 1 << 24;
    pub const USER_1: u32 = 1 << 25;
    pub const USER_2: u32 = 1 << 26;
    pub const USER_3: u32 = 1 << 27;
}

/// What a port says of a registration that is done (`port_wait`).
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PortPacket {
    /// The key it was registered with.
    pub key: u64,
    /// The object's signals then.
    pub observed: u32,
    pub _reserved: u32,
}

/// The most requests `pager_take` takes at once.
pub const PAGER_TAKE_MAX: usize = 64;

/// The most keys a pager has at once: of memory that is used, or whose end
/// it has not taken the request that says so of.
pub const PAGER_MAX_MEMORIES: usize = 1 << 16;

/// What a pager is asked for (`pager_take`).
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PagerRequest {
    /// The key of the memory, as `pager_create_vmo` was given it.
    pub key: u64,
    /// The first byte and the bytes of the pages that someone waits for,
    /// both of whole pages. No bytes: no handle to the memory is left and
    /// no mapping of it, and its key is free again. (New memory with the key
    /// takes back such a request that waits: it always tells of the last.)
    pub offset: u64,
    pub len: u64,
}

/// One entry of an `object_wait_many` call.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct WaitItem {
    pub handle: RawHandle,
    /// Signals of interest.
    pub signals: u32,
    /// Signals active when the wait returned (output).
    pub observed: u32,
    pub _reserved: u32,
}

/// Clock identifiers for `clock_get`.
pub mod clock {
    /// Nanoseconds since boot; never goes backwards.
    pub const MONOTONIC: usize = 0;
    /// Nanoseconds since 1970-01-01 00:00:00 in the machine's local time zone
    /// (the RTC time Veda was booted with, advanced by the monotonic clock).
    pub const REALTIME: usize = 1;
    /// Nanoseconds since 1970-01-01 00:00:00 UTC.
    pub const UTC: usize = 2;
}

/// How the clocks follow the processor's clock counter (`clock_info`),
/// which every processor reads alike, and user space too (see
/// [`architecture`]): the monotonic clock is
/// `((ticks - ticks_at_zero) * ns_per_tick) >> 32` nanoseconds; the
/// real-time clocks are it plus their offsets. It never changes once the
/// system has started, so that a program asks for it once and reads the
/// clocks itself (`runtime::time`, and a Linux program's vDSO, whose data
/// page Linux compatibility fills with it).
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ClockInfo {
    /// The counter when the monotonic clock read 0.
    pub ticks_at_zero: u64,
    /// Nanoseconds per tick, in 32.32 fixed point.
    pub ns_per_tick: u64,
    /// The counter's frequency.
    pub ticks_hz: u64,
    /// [`clock::REALTIME`] and [`clock::UTC`] at monotonic 0.
    pub realtime_at_zero: u64,
    pub utc_at_zero: u64,
}

/// Kernel object types (reported by `object_info`).
#[repr(u32)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectType {
    Process = 1,
    Thread = 2,
    Channel = 3,
    Event = 4,
    Vmo = 5,
    Interrupt = 6,
    IoPorts = 7,
    Resource = 8,
    Socket = 9,
    Guest = 10,
    Vcpu = 11,
    Port = 12,
    Pager = 13,
}

/// Topics for `object_info`.
pub mod info_topic {
    /// [`super::HandleBasicInfo`] for any handle.
    pub const HANDLE_BASIC: usize = 1;
    /// [`super::ProcessInfo`] for a process handle.
    pub const PROCESS: usize = 2;
    /// [`super::VmoInfo`] for a VMO handle.
    pub const VMO: usize = 3;
    /// [`super::ThreadInfo`] for a thread handle.
    pub const THREAD: usize = 4;
    /// [`super::SocketInfo`] for a socket handle.
    pub const SOCKET: usize = 5;
    /// [`super::MadeInfo`] for a process handle.
    pub const MADE: usize = 6;
}

/// Information about a socket endpoint.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct SocketInfo {
    /// Bytes waiting to be read from this endpoint.
    pub readable: u64,
    /// Bytes a write to this endpoint would accept now.
    pub writable: u64,
}

/// Writes to a socket of at most this many bytes are never split: they go
/// in whole or not at all (POSIX `PIPE_BUF`).
pub const SOCKET_ATOMIC_WRITE: usize = 4096;

/// Bytes a socket holds each way: a writer waits for room within them (a
/// pipe's size, as POSIX programs see it).
pub const SOCKET_CAPACITY: usize = 256 * 1024;

/// What a process made that is still there, whoever has it now: what it
/// makes the system keep. A handle that goes to another process, or waits in
/// a message that no one reads, takes nothing off.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MadeInfo {
    /// The sizes of the memory objects it made (`vmo_create`,
    /// `vmo_create_contiguous`), in bytes: what their pages may come to.
    /// (Not of discardable ones, whose pages the kernel takes back.)
    pub memory: u64,
    /// The messages it wrote to channels that no one has read yet, in bytes:
    /// what is in them, and what the kernel keeps for each and for each of
    /// its handles.
    pub messages: u64,
    /// The sizes of the memory objects others made that those messages
    /// carry, in bytes.
    pub carried: u64,
}

/// Basic information about any handle. `object_info` on
/// [`INVALID_HANDLE`] describes the calling process (topics
/// [`info_topic::HANDLE_BASIC`], [`info_topic::PROCESS`] and
/// [`info_topic::MADE`]).
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct HandleBasicInfo {
    /// Kernel object id, unique for the lifetime of the system.
    pub koid: u64,
    pub object_type: u32,
    pub rights: u32,
}

impl HandleBasicInfo {
    /// Whether the handle is one to an object of type `to`, with at least
    /// `rights`.
    pub fn is_to(&self, to: ObjectType, rights: Rights) -> bool {
        self.object_type == to as u32 && Rights(self.rights).contains(rights)
    }
}

/// What `process_restrict` takes from a process: a program that parses
/// what it cannot trust (the media decoder) gives them up before it does.
pub mod restrict {
    /// Reading the kernel log.
    pub const NO_LOG: usize = 1 << 0;
    /// Creating, listing and opening processes (threads stay).
    pub const NO_PROCESSES: usize = 1 << 1;
    /// New executable memory: mapping, allocating or protecting pages as
    /// executable, in any process.
    pub const NO_EXECUTE: usize = 1 << 2;
    pub const ALL: usize = NO_LOG | NO_PROCESSES | NO_EXECUTE;
}

/// What the system ends first when memory runs out
/// ([`nr::PROCESS_SET_MEMORY_CLASS`]). Memory is committed as it is
/// touched, so it runs out at a page fault, which no call can return an
/// error from: the kernel then ends a process to make room (of the
/// processes above [`SYSTEM`](memory_class::SYSTEM), one of the most
/// expendable class, the one of it that holds the most, in the memory it has
/// mapped and in that it only has handles to), and the access is made again.
/// Only when no other may go does the process that touched the page end
/// itself.
pub mod memory_class {
    /// The system's own processes: never ended to make room for another, and
    /// given some of the memory the kernel keeps for itself when no other is
    /// left.
    pub const SYSTEM: usize = 0;
    /// Applications and what they start.
    pub const APPLICATION: usize = 1;
    /// What costs least to lose and is started again as needed, such as a
    /// web page's process: ended first.
    pub const EXPENDABLE: usize = 2;
}

/// Flags of the calls that wait (`object_wait_one`, `object_wait_many`,
/// `port_wait`, `futex_wait`, `sleep`): the high half of their last
/// argument, whose low half is for a call's flags of its own.
pub mod wait_flags {
    /// An interruption the thread deferred
    /// ([`signal_return_flags::DEFER`](crate::signal_return_flags::DEFER))
    /// ends the wait too, at once, until the thread takes its signals
    /// (`signal_take`): the waits of the blocking calls a POSIX signal
    /// ends, which the thread may begin after its interruption came.
    pub const DEFERRED: usize = 1 << 16;
}

/// Why foreign code stopped (what `foreign_run` returns), its registers
/// as it left them in the [`ForeignState`](crate::ForeignState).
pub mod foreign_exit {
    /// It made a system call: the call's number and arguments are in its
    /// registers, where its own ABI has them, and it resumes after the
    /// instruction, which is where its instruction pointer is.
    pub const SYSCALL: usize = 1;
    /// It took an exception: the state says which, and where. Its
    /// instruction pointer is where the processor reported it (at the
    /// instruction that faulted, for most).
    pub const EXCEPTION: usize = 2;
}

/// Flags of `signal_return`.
pub mod signal_return_flags {
    /// The thread could not act on its interruption where it was (inside
    /// its POSIX layer, which acts on signals as its calls end): until it
    /// takes its signals (`signal_take`), its waits with
    /// [`wait_flags::DEFERRED`](crate::wait_flags::DEFERRED) end at once.
    pub const DEFER: usize = 1 << 0;
}

/// Flags of `process_kill` and `process_signal`.
pub mod kill_flags {
    /// The processes it started too, those they started, and so on, also
    /// where one between has ended ([`ProcessInfo::parent_koid`]): a job,
    /// as a terminal ends one. What a process left running that has ended
    /// itself is its parent's by then, but for the first of a job's.
    pub const DESCENDANTS: usize = 1 << 0;
}

/// POSIX signals, which the kernel knows by their numbers (1 to [`MAX`]):
/// those processes send each other (`process_signal`), and those that
/// ended a process ([`EXIT_CODE_SIGNALED`]).
pub mod posix_signal {
    /// The highest signal number.
    pub const MAX: usize = 64;
    /// `SIGKILL`, which ends a process: no process can take it otherwise.
    pub const KILL: usize = 9;

    /// Whether signal `s` ends a process that does not take it (its
    /// default action): all but `SIGCHLD`, `SIGURG` and `SIGWINCH`, which
    /// do nothing, and the signals that stop and continue a process
    /// (`SIGSTOP`, `SIGTSTP`, `SIGTTIN`, `SIGTTOU`, `SIGCONT`), which do
    /// nothing either, as no process is stopped.
    pub const fn ends_process(s: usize) -> bool {
        !matches!(s, 17 | 18 | 19 | 20 | 21 | 22 | 23 | 28)
    }
}

/// The signals other processes sent a process (`signal_take`).
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SentSignals {
    /// Signal `n` is bit `n - 1`.
    pub set: u64,
    /// For each signal of `set`, the kernel object id of the first process
    /// that sent it, at `n - 1`.
    pub senders: [u64; posix_signal::MAX],
}

impl Default for SentSignals {
    fn default() -> SentSignals {
        SentSignals { set: 0, senders: [0; posix_signal::MAX] }
    }
}

impl SentSignals {
    /// Adds signal `s` (1 to [`posix_signal::MAX`]) from process `sender`,
    /// unless it is there already: the first sender is kept, as a signal
    /// pending is pending once.
    pub fn add(&mut self, s: usize, sender: u64) {
        let bit = 1 << (s - 1);
        if self.set & bit == 0 {
            self.set |= bit;
            self.senders[s - 1] = sender;
        }
    }
}

/// Process states reported in [`ProcessInfo::state`].
pub mod process_state {
    pub const RUNNING: u32 = 1;
    pub const EXITED: u32 = 2;
    pub const KILLED: u32 = 3;
    pub const CRASHED: u32 = 4;
    /// Ended by the system because memory ran out
    /// ([`EXIT_CODE_OUT_OF_MEMORY`](crate::EXIT_CODE_OUT_OF_MEMORY)).
    pub const OUT_OF_MEMORY: u32 = 5;
}

/// Information about a process.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct ProcessInfo {
    pub koid: u64,
    /// The process that started it or, once that one has ended, the one
    /// that started that, and so on, up to the first process of its job
    /// (one that `init` started), whose id stays here when it has ended too.
    pub parent_koid: u64,
    pub name: [u8; NAME_MAX],
    pub state: u32,
    pub threads: u32,
    pub exit_code: i64,
    /// Resident memory (committed pages) in bytes.
    pub memory_bytes: u64,
    /// Total CPU time consumed by all threads, those that have ended too, in
    /// nanoseconds: each thread's as [`ThreadInfo::cpu_time_ns`] has it.
    pub cpu_time_ns: u64,
    pub handles: u32,
    /// The highest priority its threads may run at (see
    /// [`nr::PROCESS_CREATE`]).
    pub max_priority: u32,
    /// What the system ends first when memory runs out
    /// ([`memory_class`]).
    pub memory_class: u32,
    pub _reserved: u32,
}

impl Default for ProcessInfo {
    fn default() -> Self {
        ProcessInfo {
            koid: 0,
            parent_koid: 0,
            name: [0; NAME_MAX],
            state: 0,
            threads: 0,
            exit_code: 0,
            memory_bytes: 0,
            cpu_time_ns: 0,
            handles: 0,
            max_priority: 0,
            memory_class: 0,
            _reserved: 0,
        }
    }
}

impl ProcessInfo {
    pub fn name(&self) -> &str {
        let len = self.name.iter().position(|&b| b == 0).unwrap_or(NAME_MAX);
        core::str::from_utf8(&self.name[..len]).unwrap_or("?")
    }
}

/// Information about a thread.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct ThreadInfo {
    pub koid: u64,
    pub state: u32,
    pub priority: u32,
    /// The processor time it has used, in nanoseconds, up to the moment of
    /// asking: a thread running on a processor has its turn there so far
    /// counted too.
    pub cpu_time_ns: u64,
}

/// Information about a VMO.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct VmoInfo {
    pub size: u64,
    pub committed_bytes: u64,
    /// [`vmo_info_flags`].
    pub flags: u32,
    pub _reserved: u32,
}

/// Flags of [`VmoInfo`].
pub mod vmo_info_flags {
    /// The process that asks made it: its size is in what that process made
    /// ([`super::MadeInfo::memory`]).
    pub const OWN: u32 = 1 << 0;
}

/// Flags for `channel_create`.
pub mod channel_flags {
    /// Both endpoints may be duplicated (`handle_duplicate`), as a
    /// socket's may: several processes can hold one, each message written
    /// on the other end is read by one of them (as processes share a
    /// listening socket's queue of connections), and the other end sees
    /// `PEER_CLOSED` once every handle to it is closed. Without it, an
    /// endpoint has one handle at a time.
    pub const SHARED: u32 = 1 << 0;
}

/// Flags for `vmo_create`.
pub mod vmo_flags {
    /// Commit (allocate) all pages immediately instead of on first touch.
    pub const COMMIT: usize = 1 << 0;
    /// Map the memory write-combining, for a device that reads it without
    /// snooping the CPU's caches (a display engine scanning a picture out):
    /// what the CPU writes goes to memory, not into its caches. Reading the
    /// memory from the CPU is slow.
    pub const WRITE_COMBINING: usize = 1 << 1;
    /// Memory that can be done without, for a cache: the kernel takes its
    /// pages back when memory is short, those written longest ago first,
    /// and counts them as free. It is read and written by `vmo_read` and
    /// `vmo_write` alone, and never mapped. Reading a page that was taken,
    /// or never written, fails with `NotFound`; writing one that is not
    /// there needs memory that is free otherwise (`NoMemory`). No other flag
    /// goes with it.
    pub const DISCARDABLE: usize = 1 << 2;
}

/// Flags for `vmo_create_contiguous`.
pub mod dma_flags {
    /// Allocate the memory below 4 GiB, for devices that can only put
    /// 32-bit addresses on the bus.
    pub const BELOW_4G: usize = 1 << 0;
    /// Map the memory write-combining, for a device that reads it without
    /// snooping the CPU's caches (a display engine scanning a picture out):
    /// what the CPU writes goes to memory, not into its caches. Reading the
    /// memory from the CPU is slow.
    pub const WRITE_COMBINING: usize = 1 << 1;
}

/// Flags for `vm_map` / `vm_protect`.
pub mod map_flags {
    pub const READ: usize = 1 << 0;
    pub const WRITE: usize = 1 << 1;
    pub const EXECUTE: usize = 1 << 2;
    /// Map at exactly the given address (fail if occupied).
    pub const FIXED: usize = 1 << 3;
    /// Fault in all pages immediately.
    pub const COMMIT: usize = 1 << 4;
    /// The mapping is the VMO's memory in a process `process_fork` makes
    /// too, as POSIX's `MAP_SHARED` memory is, even where nothing else
    /// reaches the VMO (whose handle is closed): without it, such memory is
    /// copied there. Needs a handle that may be transferred (`TRANSFER`).
    pub const SHARED: usize = 1 << 5;
    /// Map at exactly the given address, in place of all that is mapped in
    /// the range, as POSIX's `MAP_FIXED` does: at no moment is nothing
    /// there, which an access of another thread would fail at, or its new
    /// mapping be placed in. Only a lack of memory can leave the range
    /// unmapped; whatever else is refused changes nothing.
    pub const REPLACE: usize = 1 << 6;
}

/// Flags for `vm_inherit`: what a process `process_fork` makes has of a
/// range of memory, in place of what `process_fork` says of the mapping it
/// is in. Each stays with its range (a part of a mapping protected or
/// unmapped keeps them), and the copy's mappings have them too.
pub mod inherit_flags {
    /// Nothing: nothing is mapped there in the copy, as Linux's
    /// `MADV_DONTFORK` has it, [`ZERO`] or not.
    pub const OMIT: usize = 1 << 0;
    /// New zero-filled memory, as Linux's `MADV_WIPEONFORK` has it: never
    /// what the range holds, such as a generator of random numbers' state,
    /// which would otherwise repeat in the copy. For private memory
    /// (`vm_allocate`'s) alone.
    pub const ZERO: usize = 1 << 1;
}

/// Cache policies for physical VMOs.
pub mod cache_policy {
    pub const WRITE_BACK: usize = 0;
    pub const WRITE_COMBINING: usize = 1;
    pub const UNCACHED: usize = 2;
}

/// Thread priorities (0 = lowest, 31 = highest). The scheduler runs the
/// highest-priority threads that are ready, so a thread that never waits
/// keeps every thread below it from its processor: a process's threads run
/// at its maximum at most ([`nr::PROCESS_CREATE`]), which `init` gives the
/// applications it starts as `NORMAL`, the system services' priority.
pub mod priority {
    pub const IDLE: usize = 0;
    pub const LOW: usize = 8;
    /// Where threads start, and the most an application's may run at.
    pub const NORMAL: usize = 16;
    pub const HIGH: usize = 24;
    /// The most a thread may be given.
    pub const REALTIME: usize = 30;
    pub const MAX: usize = 31;
}

/// Kinds of hardware [`ObjectType::Resource`]s.
pub mod resource_kind {
    /// Grants everything; held by `init` only.
    pub const ROOT: usize = 0;
    /// A range of I/O ports.
    pub const IOPORT: usize = 1;
    /// A range of interrupt lines (GSIs).
    pub const IRQ: usize = 2;
    /// A range of physical MMIO addresses.
    pub const MMIO: usize = 3;
    /// Allocation of DMA-capable (contiguous) memory.
    pub const DMA: usize = 4;
    /// Power management (shutdown/reboot).
    pub const POWER: usize = 5;
    /// Enumerating and opening arbitrary processes.
    pub const PROCESS: usize = 6;
    /// Creating virtual machines.
    pub const HYPERVISOR: usize = 7;
    /// PCI functions of segment 0, by requester id (bus << 8 | device << 3
    /// | function): making their MSIs, and giving them to virtual machines.
    pub const PCI: usize = 8;
    /// Supplying memory a page at a time (`pager_create`): whoever touches it
    /// waits for the program that has this.
    pub const PAGER: usize = 9;
    /// The last kind.
    pub const LAST: usize = PAGER;
}

/// Flags for `irq_create`.
pub mod irq_flags {
    /// `irq` is a legacy ISA IRQ number (0-15, a PC's) rather than a GSI;
    /// the kernel applies the firmware's interrupt source overrides.
    pub const ISA: usize = 1 << 0;
    /// Level triggered (default: edge).
    pub const LEVEL: usize = 1 << 1;
    /// Active low (default: active high).
    pub const ACTIVE_LOW: usize = 1 << 2;
}

/// Result of `msi_create`: program these into the device's MSI capability.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
pub struct MsiInfo {
    pub address: u64,
    pub data: u32,
    pub vector: u32,
}

/// Why `vcpu_run` returned, and what the monitor answers ([`vcpu_exit`]).
///
/// The structure goes both ways: `vcpu_run` fills it in when the virtual
/// processor needs the monitor, and the next `vcpu_run` on that processor
/// takes the monitor's answer from it (the result of a hypercall, or the
/// value an I/O port read).
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VcpuExit {
    pub reason: u32,
    pub _reserved: u32,
    pub data: [u64; 7],
}

/// Actions for `system_power`.
pub mod power_action {
    pub const POWER_OFF: usize = 1;
    pub const REBOOT: usize = 2;
}

/// Global system information returned by `system_info`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct SystemInfo {
    /// Kernel version string (NUL padded).
    pub version: [u8; 32],
    pub cpu_count: u32,
    pub page_size: u32,
    pub total_memory: u64,
    /// The memory programs may still take: what is free, but for the
    /// kernel's reserve, of which only the system's own processes
    /// ([`memory_class`]) are given a part (a page fault the system has no
    /// page for ends the process). It reaches 0 as memory runs out.
    pub free_memory: u64,
    pub uptime_ns: u64,
    pub process_count: u32,
    pub thread_count: u32,
    /// Accumulated idle time across all CPUs, up to the moment of asking
    /// (for CPU usage graphs).
    pub idle_time_ns: u64,
    /// The processor's name, as it gives it (NUL padded).
    pub cpu_brand: [u8; 48],
    /// Timer interrupts taken across all CPUs since boot: how often they
    /// were woken or interrupted for a deadline or the end of a time slice.
    pub timer_interrupts: u64,
    /// The processor's features, as `AT_HWCAP` and `AT_HWCAP2` give them to
    /// programs, on an architecture where they cannot read them themselves
    /// ([`arm64::hwcap`]); otherwise 0.
    pub hwcap: [u64; 2],
}

impl Default for SystemInfo {
    fn default() -> Self {
        SystemInfo {
            version: [0; 32],
            cpu_count: 0,
            page_size: 0,
            total_memory: 0,
            free_memory: 0,
            uptime_ns: 0,
            process_count: 0,
            thread_count: 0,
            idle_time_ns: 0,
            cpu_brand: [0; 48],
            timer_interrupts: 0,
            hwcap: [0; 2],
        }
    }
}

/// Exit code reported for processes terminated by an unhandled CPU fault.
pub const EXIT_CODE_CRASHED: i64 = -1001;
/// Exit code reported for processes killed with `process_kill`, but by
/// a signal.
pub const EXIT_CODE_KILLED: i64 = -1002;
/// Exit code of a program that panicked (set by the runtime's panic handler).
pub const EXIT_CODE_PANICKED: i64 = -1003;
/// Exit code of a process the system ended because memory ran out, to give
/// another process's access a page (see [`memory_class`]).
pub const EXIT_CODE_OUT_OF_MEMORY: i64 = -1004;
/// Exit codes of POSIX programs ended by a signal they did not handle
/// (`abort` raises `SIGABRT`): `EXIT_CODE_SIGNALED - signal`. See
/// [`exit_signal`].
pub const EXIT_CODE_SIGNALED: i64 = -2000;

/// The signal number (1-64) a process was ended by, if its exit code says
/// so: [`EXIT_CODE_SIGNALED`] codes, and the kernel's own codes as the
/// signals that stand for them (a crash is `SIGSEGV`; a kill `SIGKILL`, and
/// so is being ended for memory, as Linux's OOM killer ends a process; a
/// Rust panic `SIGABRT`).
pub const fn exit_signal(code: i64) -> Option<u32> {
    match code {
        EXIT_CODE_CRASHED => Some(11),
        EXIT_CODE_KILLED | EXIT_CODE_OUT_OF_MEMORY => Some(9),
        EXIT_CODE_PANICKED => Some(6),
        c if c < EXIT_CODE_SIGNALED && c >= EXIT_CODE_SIGNALED - 64 => Some((EXIT_CODE_SIGNALED - c) as u32),
        _ => None,
    }
}

/// Whether a process that ended with `code` crashed: a CPU fault, a panic
/// (`runtime`'s), or for a POSIX program a signal that a fault of its own
/// raises: `SIGABRT` (from `abort`, as a Rust panic in a program on the
/// standard library raises it), `SIGSEGV`, `SIGBUS`, `SIGILL` or `SIGFPE`.
/// A process ended by another (killed) did not crash.
pub const fn crashed(code: i64) -> bool {
    match code {
        EXIT_CODE_CRASHED | EXIT_CODE_PANICKED => true,
        c if c < EXIT_CODE_SIGNALED && c >= EXIT_CODE_SIGNALED - 64 => {
            matches!(EXIT_CODE_SIGNALED - c, 4 | 6 | 7 | 8 | 11)
        }
        _ => false,
    }
}

/// Boot-time information the kernel hands to `init` in a VMO.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct KernelBootInfo {
    pub framebuffer_width: u32,
    pub framebuffer_height: u32,
    /// Bytes per scan line.
    pub framebuffer_pitch: u32,
    /// 1 = BGRX, 2 = RGBX.
    pub framebuffer_format: u32,
    pub framebuffer_size: u64,
    /// Where the framebuffer is in physical memory (for a display driver's
    /// handover, which must take over the very picture the firmware set).
    pub framebuffer_phys: u64,
    pub initrd_size: u64,
    pub cmdline: [u8; 256],
    pub cmdline_len: u32,
    pub cpu_count: u32,
    /// Physical address of the ACPI RSDP (0: none).
    pub acpi_rsdp: u64,
    /// The firmware's ACPI memory (its tables and their variables), as
    /// `[start, end)` ranges: RAM, to be mapped cached.
    pub acpi_memory: [[u64; 2]; ACPI_MEMORY_RANGES],
    pub acpi_memory_count: u32,
    /// What the machine offers beyond what Veda needs ([`platform`]).
    pub platform: u32,
    /// Where PCI configuration space of segment 0 is as memory (ECAM,
    /// which the firmware's MCFG table gives; 0: not there), and its first
    /// and last bus. A window for bus 0 starts here, whichever is first.
    pub pci_config: u64,
    pub pci_config_buses: [u8; 2],
}

/// Ranges of [`KernelBootInfo::acpi_memory`].
pub const ACPI_MEMORY_RANGES: usize = 16;

/// Bits of [`KernelBootInfo::platform`].
pub mod platform {
    /// The processors run virtual machines: a hypervisor resource makes
    /// guests.
    pub const VIRTUALIZATION: u32 = 1 << 0;
    /// An IOMMU confines devices' DMA and remaps their interrupts: PCI
    /// functions can be given to guests.
    pub const IOMMU: u32 = 1 << 1;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn faults_are_crashes_and_being_ended_is_not() {
        assert!(crashed(EXIT_CODE_CRASHED) && crashed(EXIT_CODE_PANICKED));
        // `abort` (a Rust panic on the standard library), a bad access.
        assert!(crashed(EXIT_CODE_SIGNALED - 6) && crashed(EXIT_CODE_SIGNALED - 11));
        // Killed, ended for memory or by another's signal; a plain exit.
        for code in
            [EXIT_CODE_KILLED, EXIT_CODE_OUT_OF_MEMORY, EXIT_CODE_SIGNALED - 9, EXIT_CODE_SIGNALED - 15, 0, 1, -1]
        {
            assert!(!crashed(code), "{code}");
        }
        assert_eq!(exit_signal(EXIT_CODE_SIGNALED - 6), Some(6));
        // Ended for memory: SIGKILL, as Linux's OOM killer ends a process.
        assert_eq!(exit_signal(EXIT_CODE_OUT_OF_MEMORY), Some(9));
    }

    #[test]
    fn errors_round_trip_through_their_codes() {
        for e in Error::ALL {
            assert_eq!(Error::from_code(e as i32), Some(e));
            assert_eq!(Error::from_return(e.as_return()), Err(e));
        }
        assert_eq!(Error::from_return(Error::Interrupted.as_return()), Err(Error::Interrupted));
    }

    #[test]
    fn a_signal_sent_twice_before_it_is_taken_keeps_its_first_sender() {
        let mut sent = SentSignals::default();
        sent.add(10, 7);
        sent.add(10, 8);
        sent.add(posix_signal::MAX, 9);
        sent.add(1, 3);
        assert_eq!(sent.set, (1 << 9) | (1 << 63) | 1);
        assert_eq!((sent.senders[9], sent.senders[63], sent.senders[0]), (7, 9, 3));
    }

    #[test]
    fn signals_that_stop_or_change_nothing_end_no_process() {
        // SIGHUP, SIGINT, SIGQUIT, SIGKILL, SIGUSR1, SIGALRM, SIGTERM, a
        // real-time signal: ended.
        for s in [1, 2, 3, 9, 10, 14, 15, 34, posix_signal::MAX] {
            assert!(posix_signal::ends_process(s), "{s}");
        }
        // SIGCHLD, SIGCONT, SIGSTOP, SIGTSTP, SIGTTIN, SIGTTOU, SIGURG,
        // SIGWINCH: not.
        for s in [17, 18, 19, 20, 21, 22, 23, 28] {
            assert!(!posix_signal::ends_process(s), "{s}");
        }
    }
}
