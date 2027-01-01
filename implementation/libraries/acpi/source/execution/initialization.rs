// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Brings loaded tables to life: initialization methods, address spaces and the device walk.

use crate::bytecode::operation::Signature;
use crate::execution::availability::NEWCOMERS;
use crate::foundation::error::Result;
use crate::foundation::name::Segment;
use crate::machine::host::Host;
use crate::machine::memory::Link;
use crate::machine::state::Machine;
use crate::machine::task::Task;
use crate::machine::value::{Activity, Slot, Value};

const CURSOR: u32 = 0;
const CONNECTION: u32 = 1;
const ANSWER: u32 = 2;

const BEGIN: u8 = 0;
const PREPARE_ROOT: u8 = 1;
const PREPARE_SYSTEM_BUS: u8 = 2;
const CONNECT: u8 = 3;
const DESCEND: u8 = 4;
const SKIP: u8 = 5;
const VISIT: u8 = 6;
const DECIDE: u8 = 7;
const PREPARE: u8 = 8;

const IS_PRESENT: u64 = 1;
const IS_FUNCTIONING: u64 = 8;

const SYSTEM_BUS: Segment = Segment::literal(*b"_SB_");
const INITIALIZE: Segment = Segment::literal(*b"_INI");
const STATUS: Segment = Segment::literal(*b"_STA");

impl Machine<'_> {
    pub fn initialize(&mut self, host: &mut dyn Host) -> Result<()> {
        let task = self.spawn_initialization()?;
        self.complete(host, task).map(drop)
    }

    pub fn spawn_initialization(&mut self) -> Result<Task> {
        self.launch(|machine| {
            machine.begin(
                Activity::Initialization,
                Signature::default(),
                machine.record.limit,
            )
        })
    }

    pub(crate) fn initialize_next(&mut self) -> Result<()> {
        let cursor = self.slot_operand(CURSOR);
        match self.record.stage {
            BEGIN => self.begin_start()?,
            PREPARE_ROOT => self.start_device(Slot::ROOT, PREPARE_SYSTEM_BUS)?,
            PREPARE_SYSTEM_BUS => {
                let system_bus = self.memory.search_child(Slot::ROOT, SYSTEM_BUS);
                self.start_device(system_bus.unwrap_or(Slot::NONE), CONNECT)?;
            }
            CONNECT => {
                if !self.introduce_next(CONNECTION, NEWCOMERS)? {
                    self.record.stage = DESCEND;
                }
            }
            DESCEND => self.move_on(cursor, true),
            SKIP => self.move_on(cursor, false),
            VISIT => self.visit_device(cursor)?,
            DECIDE => self.record.stage = self.decide_stage(),
            _ => self.start_device(cursor, DESCEND)?,
        }
        Ok(())
    }

    fn begin_start(&mut self) -> Result<()> {
        if self.memory.has_starting_definitions() {
            return Err(self.wait_indefinitely());
        }
        if !self.memory.start_definitions() {
            return self.finish(Value::Uninitialized);
        }
        self.truncate(CURSOR);
        self.push(Value::Alias { slot: Slot::ROOT });
        self.push(Value::Position { position: 0 });
        self.record.stage = PREPARE_ROOT;
        Ok(())
    }

    pub(super) fn conclude_start(&mut self, is_complete: bool) {
        self.memory.conclude_start(is_complete);
        self.wake_waiters();
    }

    fn start_device(&mut self, scope: Slot, next: u8) -> Result<()> {
        self.record.stage = next;
        match self.memory.search_child(scope, INITIALIZE) {
            Some(method) if self.memory.is_starting(method) => self.consult(method, &[]),
            _ => Ok(()),
        }
    }

    fn move_on(&mut self, cursor: Slot, is_descending: bool) {
        self.truncate(ANSWER);
        let mut effort = 0;
        let next = self
            .memory
            .following(Slot::ROOT, cursor, is_descending, &mut effort);
        self.memory.charge(effort);
        if next == Slot::NONE {
            self.conclude_start(true);
            self.record.stage = BEGIN;
            return;
        }
        self.set_operand(CURSOR, Value::Alias { slot: next });
        self.record.stage = VISIT;
    }

    fn visit_device(&mut self, node: Slot) -> Result<()> {
        let is_device = matches!(
            self.memory.object(node),
            Value::Device | Value::Processor { .. } | Value::ThermalZone
        );
        let is_system_bus = self.memory.neighbor(node, Link::Parent) == Slot::ROOT
            && self.memory.segment(node) == SYSTEM_BUS;
        if !is_device || is_system_bus {
            self.record.stage = DESCEND;
            return Ok(());
        }
        if !self.leads_to_newcomers(node) {
            self.record.stage = SKIP;
            return Ok(());
        }
        if let Some(status) = self.memory.search_child(node, STATUS) {
            self.record.stage = DECIDE;
            return self.consult(status, &[]);
        }
        self.record.stage = PREPARE;
        Ok(())
    }

    fn leads_to_newcomers(&mut self, device: Slot) -> bool {
        let mut effort = 0_usize;
        let mut current = device;
        while current != Slot::NONE && !self.memory.is_starting(current) {
            effort = effort.saturating_add(1);
            current = self.memory.following(device, current, true, &mut effort);
        }
        self.memory.charge(effort);
        current != Slot::NONE
    }

    fn decide_stage(&mut self) -> u8 {
        match self.convert_to_integer(self.operand(ANSWER)) {
            Ok(status) if status & IS_PRESENT != 0 => PREPARE,
            Ok(status) if status & IS_FUNCTIONING == 0 => SKIP,
            _ => DESCEND,
        }
    }
}
