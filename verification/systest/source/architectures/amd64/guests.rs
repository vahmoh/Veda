// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Guests of the hypervisor's, each with one virtual processor that runs a
//! few instructions of 64-bit code: what a guest does to the processor it
//! is run on ends with it, and none keeps a processor from the rest of the
//! system, whatever it does with its timer. Where the processor has neither
//! VMX nor SVM (a virtual machine without nested ones), there is nothing to
//! test.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use abi::amd64::vcpu_exit;
use abi::{Error, VcpuExit, VcpuState, map_flags, process_state};
use hv::amd64::linux::{CODE_SELECTOR, GDT, identity_page_tables, long_mode};
use proto::startup::systest::HYPERVISOR_RESOURCE;
use runtime::object::{Guest, Resource, Vcpu, Vmo};
use runtime::sync::Lazy;
use runtime::thread::Builder;
use runtime::time::Duration;

use crate::memory::until;
use crate::posix::start_copy_given;
use crate::{TestResult, check};

/// Where the guests have what, in their memory of [`SIZE`] bytes from
/// address 0: their GDT, page tables (six), IDT and code, and a stack.
const GDT_AT: usize = 0;
const TABLES_AT: usize = 0x1000;
const IDT_AT: usize = 0x7000;
const CODE_AT: usize = 0x8000;
const SIZE: usize = 0xA000;

/// The guests' timer interrupt, and the one that asks them to call.
const TICK: u8 = 0x40;
const ASK: u8 = 0xF1;
/// A task priority that holds the timer's interrupts back, and not the
/// other.
const ABOVE_TICK: u64 = 0xE0;

/// CR0's bits that turn the cache off (`CD`, `NW`).
const CACHE_OFF: u64 = 1 << 30 | 1 << 29;

// What a guest calls with (`rax`): that it has turned its cache off, or that
// it was asked to.
const TURNED_OFF: u64 = 1;
const ASKED: u64 = 2;

core::arch::global_asm!(
    ".global systest_guests, systest_guests_end",
    ".global systest_guest_cache, systest_guest_timer, systest_guest_tick, systest_guest_asked",
    ".balign 16",
    "systest_guests:",
    // Turns its cache off, and calls with what it reads then of CR0 (rbx),
    // CR3 (rcx) and CR4 (rdx).
    "systest_guest_cache:",
    "    mov rax, cr0",
    "    or eax, {cache_off}",
    "    mov cr0, rax",
    "    mov rbx, cr0",
    "    mov rcx, cr3",
    "    mov rdx, cr4",
    "    mov eax, {turned_off}",
    "    vmcall",
    "    ud2",
    // Starts its timer, periodic, at a period of rdi ticks of the TSC, with
    // the task priority rsi, and halts, again and again. MSRs: the local
    // APIC's, x2APIC (edx: 0).
    "systest_guest_timer:",
    "    xor edx, edx",
    "    mov ecx, 0x80f", // Spurious interrupts: the APIC on.
    "    mov eax, 0x1ff",
    "    wrmsr",
    "    mov ecx, 0x808", // Task priority.
    "    mov eax, esi",
    "    wrmsr",
    "    mov ecx, 0x83e", // Timer: divided by 1,
    "    mov eax, 0xb",
    "    wrmsr",
    "    mov ecx, 0x832", // periodic, with its vector,
    "    mov eax, 1 << 17 | {tick}",
    "    wrmsr",
    "    mov ecx, 0x838", // and its period.
    "    mov eax, edi",
    "    wrmsr",
    "    sti",
    "2:  hlt",
    "    jmp 2b",
    // The timer's interrupt: ends it.
    "systest_guest_tick:",
    "    xor eax, eax",
    "    xor edx, edx",
    "    mov ecx, 0x80b",
    "    wrmsr",
    "    iretq",
    // The one that asks it to call.
    "systest_guest_asked:",
    "    mov eax, {asked}",
    "    vmcall",
    "    ud2",
    "systest_guests_end:",
    cache_off = const CACHE_OFF,
    turned_off = const TURNED_OFF,
    asked = const ASKED,
    tick = const TICK,
);

unsafe extern "C" {
    fn systest_guests();
    fn systest_guest_cache();
    fn systest_guest_timer();
    fn systest_guest_tick();
    fn systest_guest_asked();
    fn systest_guests_end();
}

/// What allows this program to make guests: from `init`, or from the
/// systest that started this copy.
static RESOURCE: Lazy<Option<Resource>> =
    Lazy::new(|| runtime::env::take_handle(HYPERVISOR_RESOURCE).map(Resource::from_handle));

fn s<E: core::fmt::Display>(e: E) -> String {
    format!("{e}")
}

fn resource() -> Result<&'static Resource, String> {
    RESOURCE.get().as_ref().ok_or_else(|| "this program was given no resource to make guests with".into())
}

/// Whether the processor runs guests.
fn runs_guests() -> Result<bool, String> {
    match Guest::create(resource()?, 1) {
        Ok(_) => Ok(true),
        Err(Error::NotSupported) => {
            runtime::println!("guests: the processor runs none");
            Ok(false)
        }
        Err(e) => Err(format!("making a guest: {e}")),
    }
}

/// Where the guests have `code`, one of the functions above.
fn at(code: unsafe extern "C" fn()) -> u64 {
    (CODE_AT + (code as usize - systest_guests as unsafe extern "C" fn() as usize)) as u64
}

/// An interrupt gate to `code`.
fn gate(code: unsafe extern "C" fn()) -> [u64; 2] {
    let to = at(code);
    [to & 0xFFFF | (CODE_SELECTOR as u64) << 16 | 0x8E00 << 32 | (to >> 16 & 0xFFFF) << 48, to >> 32]
}

/// A guest that is about to run `code`, with `rdi` and `rsi`, and its
/// virtual processor, which keeps it.
fn guest(code: unsafe extern "C" fn(), rdi: u64, rsi: u64) -> Result<(Guest, Vcpu), Error> {
    let memory = Vmo::create(SIZE)?;
    let words = |at: usize, words: &[u64]| {
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        memory.write(at, &bytes)
    };
    words(GDT_AT, &GDT)?;
    words(TABLES_AT, identity_page_tables(TABLES_AT as u64).as_flattened())?;
    words(IDT_AT + usize::from(TICK) * 16, &gate(systest_guest_tick))?;
    words(IDT_AT + usize::from(ASK) * 16, &gate(systest_guest_asked))?;
    let first = systest_guests as unsafe extern "C" fn() as usize;
    let len = systest_guests_end as unsafe extern "C" fn() as usize - first;
    // SAFETY: the instructions between the two labels, in this program's
    // code.
    memory.write(CODE_AT, unsafe { core::slice::from_raw_parts(first as *const u8, len) })?;

    let guest = Guest::create(RESOURCE.get().as_ref().ok_or(Error::AccessDenied)?, 1)?;
    guest.map(&memory, 0, SIZE, 0, map_flags::READ | map_flags::WRITE | map_flags::EXECUTE)?;
    let mut state =
        VcpuState { idt_base: IDT_AT as u64, idt_limit: 0xFFF, ..long_mode(at(code), TABLES_AT as u64, GDT_AT as u64) };
    // rsp, rsi and rdi.
    (state.gprs[4], state.gprs[6], state.gprs[7]) = (SIZE as u64, rsi, rdi);
    let vcpu = guest.create_vcpu(0, &state)?;
    Ok((guest, vcpu))
}

/// The selectors, of all but those of the kernel's own descriptors, that
/// this processor finds a descriptor for which user code may see (`lar`).
fn descriptors_past_the_kernels() -> Vec<u16> {
    // The kernel's: five, and its task's state, which is two.
    (7..0x2000u16)
        .map(|index| index << 3 | 3)
        .filter(|&selector| {
            let found: u8;
            // SAFETY: `lar` reads no memory of the program's and changes
            // only the register and the flags.
            unsafe {
                core::arch::asm!(
                    "lar {rights:e}, {selector:e}",
                    "setz {found}",
                    rights = out(reg) _,
                    selector = in(reg) u32::from(selector),
                    found = out(reg_byte) found,
                    options(nomem, nostack),
                );
            }
            found != 0
        })
        .collect()
}

/// A guest's processor is the host's again as it was: with its cache on,
/// though the guest turned it off (and sees that it did), and with no more
/// descriptors than the kernel's, though the processor lets go of the end of
/// their table each time a guest exits.
pub fn test_processor_given_back() -> TestResult {
    if !runs_guests()? {
        return Ok(());
    }
    let (_guest, vcpu) = guest(systest_guest_cache, 0, 0).map_err(s)?;
    let mut exit = VcpuExit::default();
    vcpu.run(&mut exit).map_err(s)?;
    // Here, on the processor the guest was run on.
    let found = descriptors_past_the_kernels();
    let called = exit.reason == vcpu_exit::HYPERCALL && exit.data[0] == TURNED_OFF;
    check(called, &format!("the guest calls: {exit:?}"))?;
    check(exit.data[1] & CACHE_OFF == CACHE_OFF, "the guest reads what it wrote to CR0")?;
    let state = vcpu.state().map_err(s)?;
    let others = &exit.data[2..4];
    check(others == [state.cr3, state.cr4], &format!("the guest reads its CR3 and CR4: {others:x?}"))?;
    check(
        found.is_empty(),
        &format!("user code finds {} descriptors after the kernel's, the first at {:x?}", found.len(), found.first()),
    )
}

/// A guest halts, its timer going off all the time with an interrupt that
/// its priority holds back. It leaves the processor to others, and wakes for
/// an interrupt that it does take.
pub fn test_halted_guest() -> TestResult {
    if !runs_guests()? {
        return Ok(());
    }
    let (_guest, vcpu) = guest(systest_guest_timer, 1, ABOVE_TICK).map_err(s)?;
    let vcpu = alloc::sync::Arc::new(vcpu);
    let exit = {
        let vcpu = vcpu.clone();
        Builder::new().name("halted guest").spawn(move || {
            let mut exit = VcpuExit::default();
            vcpu.run(&mut exit).map(|()| exit)
        })
    };
    let exit = exit.map_err(s)?;
    // This thread runs meanwhile, on whichever processor.
    runtime::time::sleep(Duration::from_millis(50));
    vcpu.interrupt(ASK).map_err(s)?;
    let exit = exit.join().map_err(s)?.map_err(s)?;
    let called = exit.reason == vcpu_exit::HYPERCALL && exit.data[0] == ASKED;
    check(called, &format!("the interrupt wakes the guest, which calls: {exit:?}"))
}

/// A guest for each processor, whose timer has gone off again by the time it
/// has taken its interrupt. Each processor is the system's still, whose
/// threads go on, and the guests' program can be ended.
pub fn test_restless_guests() -> TestResult {
    if !runs_guests()? {
        return Ok(());
    }
    let allowed = resource()?.duplicate().map_err(s)?.into_handle();
    let copy = start_copy_given(&["guests"], alloc::vec![(HYPERVISOR_RESOURCE, allowed)])?;
    let cpus = runtime::object::system_info().map_err(s)?.cpu_count as u64;
    // They take the processors' time (this thread has its share of it).
    let result = until(20, "the guests at work", || {
        copy.info().is_ok_and(|i| i.cpu_time_ns >= cpus * 50_000_000 || i.state != process_state::RUNNING)
    });
    let running = copy.info().is_ok_and(|i| i.state == process_state::RUNNING);
    let _ = copy.kill();
    result?;
    check(running, "the guests' program runs them until it is ended (see the log)")?;
    until(20, "the guests' program ending", || copy.info().is_ok_and(|i| i.state != process_state::RUNNING))
}

/// `systest guests`: runs a guest for each processor, whose timer's period
/// is as short as there is, until it is ended.
pub fn restless() -> i32 {
    let cpus = runtime::object::system_info().map_or(1, |i| i.cpu_count);
    let run = || -> Result<(), Error> {
        let (_guest, vcpu) = guest(systest_guest_timer, 1, 0)?;
        let mut exit = VcpuExit::default();
        vcpu.run(&mut exit)?;
        runtime::println!("guests: one has stopped: {:?}", exit);
        Err(Error::Internal)
    };
    let threads: Vec<_> = (0..cpus).filter_map(|_| Builder::new().name("guest").spawn(run).ok()).collect();
    for thread in threads {
        if let Err(e) = thread.join().and_then(|r| r) {
            runtime::println!("guests: {e}");
        }
    }
    1
}
