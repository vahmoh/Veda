// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! Leaving the firmware's five-level paging.
//!
//! The kernel pages with four levels. The firmware of a computer whose
//! processor has many physical addresses may page with five (`CR4.LA57`),
//! and the processor then reads any tables as if they had five: the
//! kernel's would be one short, and the computer would start over at the
//! first access through them, saying nothing.
//!
//! The number of levels changes only while paging is off, which it never is
//! in 64-bit mode. So 32-bit code does it, in memory below 4 GiB, where the
//! root of the tables that paging goes on with has to be as well: a
//! [`Step`], which the loader takes while there is a firmware to ask.

use super::memtype;
use crate::FrameSource;

/// The pages of a step: its code, its arguments and its stack in the first;
/// in the second, the root that paging goes on with.
const PAGES: u64 = 2;
/// Where the arguments are in the first page: behind the code, which is no
/// longer than this. The stack comes down towards them from the page's end.
const ARGUMENTS: usize = 512;

/// What the code needs once it is out of five-level paging.
#[repr(C)]
struct Arguments {
    root: u64,
    stack_top: u64,
    entry: u64,
    info: u64,
}

/// The memory five-level paging is left through.
#[derive(Debug, Clone, Copy)]
pub struct Step {
    base: u64,
}

unsafe extern "C" {
    /// Runs from the copy of it at `base`.
    fn veda_leave_five_levels(base: u64) -> !;
}

impl Step {
    /// The step out of five-level paging, if the firmware pages so.
    pub fn new<F: FrameSource>(frames: &mut F) -> Result<Option<Step>, &'static str> {
        if !memtype::five_levels() {
            return Ok(None);
        }
        Ok(Some(Step { base: frames.alloc_low_code(PAGES)? }))
    }

    /// Enters the kernel as [`enter_kernel`](super::enter_kernel) does, in
    /// the address space of the four-level tables at `root`.
    ///
    /// # Safety
    /// As for `enter_kernel`, and `root` maps the low 4 GiB where they are;
    /// interrupts are off, and `EFER.NXE` and `CR0.WP` as the kernel has
    /// them.
    pub unsafe fn enter(self, root: u64, stack_top: u64, entry: u64, info: u64) -> ! {
        // SAFETY: the step's own two pages, which the firmware's tables map
        // where they are, as they do `root`; the code is filled up to
        // `ARGUMENTS` bytes where it is written.
        unsafe {
            core::ptr::copy_nonoverlapping(veda_leave_five_levels as *const u8, self.base as *mut u8, ARGUMENTS);
            let arguments = Arguments { root, stack_top, entry, info };
            ((self.base as usize + ARGUMENTS) as *mut Arguments).write(arguments);
            core::ptr::copy_nonoverlapping(root as *const u64, (self.base + 4096) as *mut u64, 512);
            let start: unsafe extern "C" fn(u64) -> ! = core::mem::transmute(self.base as usize);
            start(self.base)
        }
    }
}

// Runs where it is copied to, so nothing in it is reached but by `rbx`,
// which has its place. The registers' upper halves do not survive 32-bit
// code: what is needed after it is among the arguments.
core::arch::global_asm!(
    r#"
    .code64
    .globl veda_leave_five_levels
veda_leave_five_levels:
    movq %rcx, %rbx
    leaq 4096(%rbx), %rsp
    leaq (levels_gdt - veda_leave_five_levels)(%rbx), %rax
    movq %rax, (levels_gdt_pointer + 2 - veda_leave_five_levels)(%rbx)
    lgdtq (levels_gdt_pointer - veda_leave_five_levels)(%rbx)
    pushq $0x08
    leaq (levels_32_bit - veda_leave_five_levels)(%rbx), %rax
    pushq %rax
    lretq

    .code32
levels_32_bit:
    movl $0x10, %eax
    movw %ax, %ds
    movw %ax, %es
    movw %ax, %ss
    movl %cr0, %eax                 // paging off
    andl $0x7FFFFFFF, %eax
    movl %eax, %cr0
    movl %cr4, %eax                 // four levels
    andl $0xFFFFEFFF, %eax
    movl %eax, %cr4
    leal 4096(%ebx), %eax
    movl %eax, %cr3
    movl %cr0, %eax                 // paging on
    orl $0x80000000, %eax
    movl %eax, %cr0
    pushl $0x18
    leal (levels_64_bit - veda_leave_five_levels)(%ebx), %eax
    pushl %eax
    lretl

    .code64
levels_64_bit:
    movl %ebx, %ebx
    movq {arguments}(%rbx), %rax
    movq %rax, %cr3
    movq {arguments} + 8(%rbx), %rsp
    movq {arguments} + 24(%rbx), %rdi
    xorl %ebp, %ebp
    pushq $0                        // a fake return address, as in `enter_kernel`
    jmpq *{arguments} + 16(%rbx)

    .balign 8
levels_gdt:
    .quad 0
    .quad 0x00CF9A000000FFFF        // 0x08: 32-bit code
    .quad 0x00CF92000000FFFF        // 0x10: data
    .quad 0x00AF9A000000FFFF        // 0x18: 64-bit code
levels_gdt_pointer:
    .word 31
    .quad 0
    .org veda_leave_five_levels + {arguments}
"#,
    arguments = const ARGUMENTS,
    options(att_syntax)
);
