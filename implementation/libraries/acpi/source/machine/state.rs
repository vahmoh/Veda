// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The machine as a whole: its memory, its registers and the limits that keep it alive.

use crate::foundation::address::AddressSpace;
use crate::foundation::error::{Error, Result};
use crate::foundation::name::Segment;
use crate::foundation::platform::TICKS_PER_MILLISECOND;
use crate::foundation::record::record;
use crate::machine::host::Fault;
use crate::machine::memory::Memory;
use crate::machine::value::{Block, Cell, Record, Slot, Value};

const DEFAULT_OPERATIONS: u64 = 1 << 28;
const DEFAULT_TIME: u64 = 60_000 * TICKS_PER_MILLISECOND;
const OPERATING_SYSTEM: &[u8] = b"Microsoft Windows NT";
const REVISION: u64 = 2;

record! {
    pub(crate) struct Registers {
        stack: Block,
        capacity: u32,
        position: u32,
        base: u32,
        top: u32,
        frame: u32,
        scope: Slot,
        result: Cell,
    }
}

record! {
    pub(crate) struct Control {
        identity: u32,
        next: Block,
        is_finished: bool,
        is_failed: bool,
        is_dry: bool,
        is_polling: bool,
        level: u8,
        epoch: u32,
        mutexes: Block,
        error: u64,
        wake: u64,
        fuel: u64,
        expiry: u64,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Limits {
    pub operations: u64,
    pub time: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            operations: DEFAULT_OPERATIONS,
            time: DEFAULT_TIME,
        }
    }
}

#[derive(Debug)]
pub struct Machine<'memory> {
    pub(crate) memory: Memory<'memory>,
    pub(crate) registers: Registers,
    pub(crate) record: Record,
    pub(crate) control: Control,
    pub(crate) result: Value,
    pub(crate) active: Block,
    pub(crate) tasks: Block,
    pub(crate) global_lock: Block,
    pub(crate) epoch: u32,
    pub(crate) integer_mask: u64,
    pub(crate) limits: Limits,
    pub(crate) fault: Option<Fault>,
}

impl<'memory> Machine<'memory> {
    pub fn new(memory: &'memory mut [u8]) -> Result<Self> {
        let mut machine = Self {
            memory: Memory::new(memory),
            registers: Registers::default(),
            record: Record::default(),
            control: Control::default(),
            result: Value::Nothing,
            active: Block::NONE,
            tasks: Block::NONE,
            global_lock: Block::NONE,
            epoch: 0,
            integer_mask: u64::MAX,
            limits: Limits::default(),
            fault: None,
        };
        machine.memory.establish()?;
        machine.predefine()?;
        Ok(machine)
    }

    fn predefine(&mut self) -> Result<()> {
        for scope in [*b"_GPE", *b"_PR_", *b"_SB_", *b"_SI_", *b"_TZ_"] {
            self.memory
                .create(Slot::ROOT, Segment::literal(scope), Value::Device)?;
        }
        let name = self.memory.allocate_from(OPERATING_SYSTEM)?;
        let name = self.memory.own(Value::String { block: name })?;
        self.memory
            .create(Slot::ROOT, Segment::literal(*b"_OS_"), name)?;
        self.memory.create(
            Slot::ROOT,
            Segment::literal(*b"_REV"),
            Value::Integer { value: REVISION },
        )?;
        self.memory.create(
            Slot::ROOT,
            Segment::literal(*b"_OSI"),
            Value::InterfaceQuery,
        )?;
        self.memory
            .connect(AddressSpace::PeripheralConfiguration, Slot::ROOT)?;
        self.global_lock = self.memory.allocate_mutex(0)?;
        self.memory.create(
            Slot::ROOT,
            Segment::literal(*b"_GL_"),
            Value::Mutex {
                block: self.global_lock,
            },
        )?;
        Ok(())
    }

    #[must_use]
    pub const fn limits(&self) -> Limits {
        self.limits
    }

    pub const fn set_limits(&mut self, limits: Limits) {
        self.limits = limits;
    }

    #[must_use]
    pub const fn capacity(&self) -> usize {
        self.memory.capacity()
    }

    pub fn compact(&mut self) -> usize {
        self.collect();
        self.memory.available()
    }

    #[must_use]
    pub const fn integer_mask(&self) -> u64 {
        self.integer_mask
    }

    #[must_use]
    pub const fn fault(&self) -> Option<Fault> {
        self.fault
    }

    pub(crate) fn with_collection<Outcome>(
        &mut self,
        mut attempt: impl FnMut(&mut Self) -> Result<Outcome>,
    ) -> Result<Outcome> {
        match attempt(self) {
            Err(Error::MemoryExhausted) => {
                self.collect();
                attempt(self)
            }
            outcome => outcome,
        }
    }

    pub(crate) fn collect(&mut self) {
        if self.active != Block::NONE {
            self.suspend(self.active);
        }
        self.memory.begin_collection();
        self.memory.mark_block(self.global_lock);
        let mut task = self.tasks;
        while let Some(block) = task.present() {
            let (registers, control) = self.memory.task(block);
            self.memory.mark_block(block);
            self.memory.mark_block(registers.stack);
            self.memory.mark_slot(registers.scope);
            self.memory.mark_code(registers.position);
            self.memory.mark(Value::unpack(&registers.result));
            self.memory.mark_block(control.mutexes);
            for position in 0..registers.top {
                let value = self.memory.value(registers.cell(position));
                self.memory.mark(value);
            }
            task = control.next;
        }
        self.memory.finish_collection();
    }
}

impl Registers {
    #[inline]
    pub(crate) const fn cell(&self, position: u32) -> u32 {
        self.stack.0.wrapping_add(1).wrapping_add(position)
    }
}
