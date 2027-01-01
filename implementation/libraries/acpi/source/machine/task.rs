// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// The cooperative scheduler: tasks run until they finish or must wait, never without limits.

use core::mem::take;

use crate::bytecode::operation::{Argument, Operation, Signature};
use crate::execution::engine::HEAD;
use crate::foundation::error::{Error, Result};
use crate::foundation::reader::Reader;
use crate::foundation::slice;
use crate::foundation::writer::Writer;
use crate::machine::definition::Definition;
use crate::machine::host::{Fault, Host};
use crate::machine::memory::{CELL_SIZE, Memory, index};
use crate::machine::namespace::Node;
use crate::machine::object::Object;
use crate::machine::state::{Control, Machine, Registers};
use crate::machine::value::{Activity, Block, Slot, Value};

const TASK_LENGTH: usize = 128;
const RESULT: u32 = 1;
const CLOCK_PERIOD: u64 = 1 << 12;
const MAXIMUM_ARGUMENTS: usize = 7;
const BLOCKS: [&[u8]; 5] = [b"DSDT", b"SSDT", b"PSDT", b"OSDT", b"OEM"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Task {
    block: u32,
    identity: u32,
}

impl Memory<'_> {
    pub(super) fn task(&self, block: Block) -> (Registers, Control) {
        let mut reader = Reader::new(self.bytes(block));
        (
            reader.read().unwrap_or_default(),
            reader.read().unwrap_or_default(),
        )
    }

    fn set_task(&mut self, block: Block, registers: &Registers, control: &Control) {
        let mut writer = Writer::new(self.bytes_mut(block));
        writer
            .write(registers)
            .and_then(|()| writer.write(control))
            .unwrap_or_default();
    }
}

impl Machine<'_> {
    pub fn spawn(&mut self, node: Node, arguments: &[Object<'_>]) -> Result<Task> {
        let slot = self.memory.slot(node)?;
        self.launch(|machine| {
            let target = machine.memory.target(slot);
            match machine.memory.object(target) {
                Value::Method { .. } | Value::InterfaceQuery => {
                    machine.prepare_call(target, arguments)
                }
                _ => machine.deliver_node(target),
            }
        })
    }

    fn prepare_call(&mut self, slot: Slot, arguments: &[Object<'_>]) -> Result<()> {
        let mut values = [Value::Uninitialized; MAXIMUM_ARGUMENTS];
        if arguments.len() > values.len() {
            return Err(Error::IndexOutOfBounds);
        }
        for (value, argument) in values.iter_mut().zip(arguments) {
            *value = self.import(argument)?;
        }
        self.call_with(slot, values.into_iter())
    }

    pub(crate) fn launch(&mut self, prepare: impl Fn(&mut Self) -> Result<()>) -> Result<Task> {
        self.with_collection(|machine| {
            machine.memory.fuel = machine.limits.operations;
            let block = machine.memory.allocate_bytes(TASK_LENGTH)?;
            machine.initialize_stack()?;
            machine.control = Control {
                identity: machine.memory.identify(),
                ..Control::default()
            };
            prepare(machine)?;
            machine.suspend(block);
            machine.append_task(block);
            Ok(Task {
                block: block.0,
                identity: machine.control.identity,
            })
        })
    }

    fn append_task(&mut self, block: Block) {
        let mut last = self.tasks;
        if last == Block::NONE {
            self.tasks = block;
            return;
        }
        loop {
            let (registers, mut control) = self.memory.task(last);
            if let Some(next) = control.next.present() {
                last = next;
                continue;
            }
            control.next = block;
            self.memory.set_task(last, &registers, &control);
            return;
        }
    }

    pub(super) fn suspend(&mut self, block: Block) {
        self.save_record();
        self.registers.result = self.result.pack();
        self.control.fuel = self.memory.fuel;
        let (registers, control) = (self.registers, self.control);
        self.memory.set_task(block, &registers, &control);
    }

    fn resume(&mut self, block: Block) {
        (self.registers, self.control) = self.memory.task(block);
        self.result = Value::unpack(&self.registers.result);
        self.memory.fuel = self.control.fuel;
        self.load_record();
        self.active = block;
    }

    fn task_block(&self, task: Task) -> Result<Block> {
        let mut current = self.tasks;
        while let Some(block) = current.present() {
            let control = self.memory.task(block).1;
            let candidate = Task {
                block: block.0,
                identity: control.identity,
            };
            if candidate == task {
                return Ok(block);
            }
            current = control.next;
        }
        Err(Error::StaleHandle)
    }

    pub fn run(&mut self, host: &mut dyn Host) -> Option<u64> {
        loop {
            let mut has_progressed = false;
            let mut next = None;
            let mut current = self.tasks;
            while let Some(block) = current.present() {
                let control = self.memory.task(block).1;
                if !control.is_finished {
                    has_progressed |= self.is_ready(&control, host) && self.advance(block, host);
                    let deadline = self.deadline(block, host);
                    next = Some(next.map_or(deadline, |next: u64| next.min(deadline)));
                }
                current = control.next;
            }
            if !has_progressed {
                return next;
            }
        }
    }

    fn is_ready(&self, control: &Control, host: &mut dyn Host) -> bool {
        let is_woken = control.is_polling || control.epoch != self.epoch;
        is_woken || host.time() >= control.wake.min(control.expiry)
    }

    fn deadline(&self, block: Block, host: &mut dyn Host) -> u64 {
        let control = self.memory.task(block).1;
        if control.is_polling {
            host.time()
        } else if control.wake == u64::MAX {
            u64::MAX
        } else {
            control.wake.min(control.expiry)
        }
    }

    fn advance(&mut self, block: Block, host: &mut dyn Host) -> bool {
        self.resume(block);
        if self.control.expiry == 0 {
            self.control.expiry = host.time().saturating_add(self.limits.time).max(1);
        }
        let mut horizon = u64::MAX;
        let mut is_collected = false;
        let mut has_progressed = false;
        while !self.control.is_finished {
            let origin = self.registers.position;
            let is_repeated = take(&mut is_collected);
            let outcome = self
                .check_limits(&mut horizon, host)
                .and_then(|()| self.step(host));
            match outcome {
                Err(Error::MemoryExhausted) if !is_repeated => {
                    self.registers.position = origin;
                    self.collect();
                    is_collected = true;
                }
                Err(Error::Pending) => {
                    self.control.is_polling |= self.control.wake == 0;
                    self.control.epoch = self.epoch;
                    break;
                }
                outcome => {
                    self.control.wake = 0;
                    self.control.is_polling = false;
                    has_progressed = true;
                    if let Err(error) = outcome {
                        self.recover(error, host);
                    }
                }
            }
        }
        if self.control.is_finished {
            self.release_all_mutexes(host);
        }
        self.suspend(block);
        self.active = Block::NONE;
        has_progressed
    }

    #[inline]
    fn check_limits(&self, horizon: &mut u64, host: &mut dyn Host) -> Result<()> {
        if self.memory.fuel > *horizon {
            return Ok(());
        }
        *horizon = self.memory.fuel.saturating_sub(CLOCK_PERIOD);
        if self.memory.fuel == 0 {
            Err(Error::OperationsExhausted)
        } else if host.time() >= self.control.expiry {
            Err(Error::TimeExhausted)
        } else {
            Ok(())
        }
    }

    #[inline(never)]
    fn recover(&mut self, failure: Error, host: &mut dyn Host) {
        if failure.position().is_some() {
            let unread = index(self.record.limit.saturating_sub(self.registers.position));
            self.memory.charge(unread / CELL_SIZE);
        }
        let fault = self.describe_fault(failure);
        let error = fault.error;
        if !self.control.is_dry || self.fault != Some(fault) {
            self.fault = Some(fault);
            host.diagnose(fault);
        }
        let is_fatal = matches!(
            error,
            Error::MemoryExhausted
                | Error::OperationsExhausted
                | Error::TimeExhausted
                | Error::Deadlock
                | Error::Cancelled
        );
        while self.record.activity != Activity::Completion {
            let is_block =
                self.record.signature.first() == Some(Argument::Terms) && self.record.stage != 0;
            if !is_fatal && is_block && self.activation() == Activity::Definition {
                self.skip_statement();
                return;
            }
            let is_walk = matches!(
                self.record.activity,
                Activity::Initialization | Activity::Announcement
            );
            if !is_fatal && is_walk {
                self.push(Value::Nothing);
                return;
            }
            self.unwind(host);
        }
        self.control.is_finished = true;
        self.control.is_failed = true;
        self.control.error = error.pack();
    }

    const fn skip_statement(&mut self) {
        self.registers.position = if self.control.is_dry {
            self.record.limit
        } else {
            self.record.start
        };
        self.control.is_dry = !self.control.is_dry;
    }

    #[inline(never)]
    pub(crate) fn describe_fault(&mut self, error: Error) -> Fault {
        let head = self.memory.value(self.variable_cell(HEAD));
        let method = match head {
            Value::NodeReference { slot } => Some(self.memory.node(slot)),
            _ => None,
        };
        let position = index(self.failing_position());
        let block = self.memory.search_definition(position);
        let start = block.map_or(0, Memory::definition_start);
        Fault {
            error: error.relative_to(start),
            method,
            definition: block.map(|block| self.memory.definition(block)),
            offset: position.saturating_sub(start),
        }
    }

    pub fn outcome(&self, task: Task) -> Result<Option<Object<'_>>> {
        let (registers, control) = self.memory.task(self.task_block(task)?);
        if !control.is_finished {
            return Ok(None);
        }
        if control.is_failed {
            return Err(Error::unpack(control.error));
        }
        Ok(Some(
            self.memory.view(self.memory.value(registers.cell(RESULT))),
        ))
    }

    pub fn dismiss(&mut self, host: &mut dyn Host, task: Task) -> Result<()> {
        let block = self.task_block(task)?;
        self.abort(block, Error::Cancelled, host);
        let following = self.memory.task(block).1.next;
        if self.tasks == block {
            self.tasks = following;
            return Ok(());
        }
        let mut current = self.tasks;
        while let Some(preceding) = current.present() {
            let (registers, mut control) = self.memory.task(preceding);
            current = control.next;
            if current == block {
                control.next = following;
                self.memory.set_task(preceding, &registers, &control);
                break;
            }
        }
        Ok(())
    }

    fn abort(&mut self, block: Block, error: Error, host: &mut dyn Host) {
        if self.memory.task(block).1.is_finished {
            return;
        }
        self.resume(block);
        self.recover(error, host);
        self.release_all_mutexes(host);
        self.suspend(block);
        self.active = Block::NONE;
    }

    pub fn complete(&mut self, host: &mut dyn Host, task: Task) -> Result<Object<'_>> {
        self.conclude_task(host, task)
            .map(|value| self.memory.view(value))
    }

    pub(crate) fn conclude_task(&mut self, host: &mut dyn Host, task: Task) -> Result<Value> {
        let block = self.task_block(task)?;
        loop {
            let next = self.run(host);
            if self.memory.task(block).1.is_finished {
                break;
            }
            match next {
                Some(until) if until != u64::MAX => host.idle(until),
                _ => self.abort(block, Error::Deadlock, host),
            }
            self.exhaust(block, host);
        }
        let outcome = match self.outcome(task) {
            Ok(_) => Ok(self.memory.value(self.memory.task(block).0.cell(RESULT))),
            Err(error) => Err(error),
        };
        self.dismiss(host, task)?;
        outcome
    }

    fn exhaust(&mut self, block: Block, host: &mut dyn Host) {
        let (registers, mut control) = self.memory.task(block);
        control.fuel = control.fuel.saturating_sub(1);
        self.memory.set_task(block, &registers, &control);
        if control.fuel == 0 {
            self.abort(block, Error::OperationsExhausted, host);
        }
    }

    pub fn evaluate(
        &mut self,
        host: &mut dyn Host,
        node: Node,
        arguments: &[Object<'_>],
    ) -> Result<Object<'_>> {
        let task = self.spawn(node, arguments)?;
        self.complete(host, task)
    }

    pub fn write(&mut self, host: &mut dyn Host, node: Node, object: &Object<'_>) -> Result<()> {
        let task = self.spawn_write(node, object)?;
        self.complete(host, task).map(drop)
    }

    pub fn spawn_write(&mut self, node: Node, object: &Object<'_>) -> Result<Task> {
        let slot = self.memory.slot(node)?;
        self.launch(|machine| {
            let value = machine.import(object)?;
            let store = Activity::Operation(Operation::Store);
            machine.begin(store, Signature::default(), 0)?;
            machine.push(value);
            machine.push(Value::NodeReference {
                slot: machine.memory.target(slot),
            });
            Ok(())
        })
    }

    pub fn call(
        &mut self,
        host: &mut dyn Host,
        scope: Node,
        path: &str,
        arguments: &[Object<'_>],
    ) -> Result<Object<'_>> {
        let node = self.find(scope, path)?;
        self.evaluate(host, node, arguments)
    }

    pub fn load(&mut self, host: &mut dyn Host, table: &[u8]) -> Result<Definition> {
        if !BLOCKS.iter().any(|signature| table.starts_with(signature)) {
            return Err(Error::SignatureMismatch);
        }
        let task = self.launch(|machine| {
            let block = machine.memory.allocate_definition(table.len())?;
            slice::copy(table, machine.memory.definition_bytes_mut(block));
            machine.begin_definition(block, Slot::ROOT)
        })?;
        match self.complete(host, task)? {
            Object::Definition(definition) => Ok(definition),
            _ => Err(Error::UnexpectedType),
        }
    }

    pub fn unload(&mut self, host: &mut dyn Host, definition: Definition) -> Result<()> {
        let block = self.memory.definition_block(definition)?;
        if !self.memory.is_loaded(block) {
            return Err(Error::Pending);
        }
        self.unload_definition(block, host);
        Ok(())
    }
}
