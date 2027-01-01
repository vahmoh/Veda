// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Waiting and waking: mutexes, events, serialized methods, delays and the global lock.

use crate::bytecode::operation::{LONGEST_STALL, Operation};
use crate::foundation::error::{Error, Result};
use crate::foundation::platform::{TICKS_PER_MICROSECOND, TICKS_PER_MILLISECOND};
use crate::machine::host::Host;
use crate::machine::memory::Memory;
use crate::machine::state::Machine;
use crate::machine::value::{Block, Slot, Value};

const FOREVER: u64 = 0xFFFF;
const LONGEST_SPIN: u64 = 255;
const OPERATIONS_PER_MICROSECOND: usize = 64;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Lock {
    pub(crate) level: u8,
    depth: u16,
    owner: u32,
    next: Block,
}

impl Memory<'_> {
    pub(crate) fn allocate_mutex(&mut self, level: u8) -> Result<Block> {
        let mutex = self.allocate_values(1)?;
        let lock = Lock {
            level,
            ..Lock::default()
        };
        self.set_lock(mutex, lock);
        Ok(mutex)
    }

    pub(crate) fn lock(&self, mutex: Block) -> Lock {
        match self.element(mutex, 0) {
            Some(Value::Lock {
                level,
                depth,
                owner,
                next,
            }) => Lock {
                level,
                depth,
                owner,
                next,
            },
            _ => Lock::default(),
        }
    }

    fn set_lock(&mut self, mutex: Block, lock: Lock) {
        let state = Value::Lock {
            level: lock.level,
            depth: lock.depth,
            owner: lock.owner,
            next: lock.next,
        };
        self.set_element(mutex, 0, state).unwrap_or_default();
    }

    fn signals(&self, event: Block) -> u64 {
        self.element(event, 0).map_or(0, Value::number)
    }

    fn set_signals(&mut self, event: Block, value: u64) {
        let signals = Value::Integer { value };
        self.set_element(event, 0, signals).unwrap_or_default();
    }
}

impl Machine<'_> {
    pub(crate) fn synchronize(&mut self, operation: Operation, host: &mut dyn Host) -> Result<()> {
        match operation {
            Operation::Acquire => self.acquire(host),
            Operation::Release => self.release(host),
            Operation::Signal => self.signal_event(),
            Operation::Wait => self.wait_for_event(host),
            Operation::Reset => {
                let event = self.event()?;
                self.memory.set_signals(event, 0);
                self.finish(Value::Nothing)
            }
            Operation::Stall => self.stall(host),
            _ => {
                let duration = self.integer(0)?.saturating_mul(TICKS_PER_MILLISECOND);
                self.pause(duration, host)?;
                self.finish(Value::Nothing)
            }
        }
    }

    pub(crate) const fn wake_waiters(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
    }

    pub(crate) const fn wait_indefinitely(&mut self) -> Error {
        self.control.wake = u64::MAX;
        Error::Pending
    }

    fn pause(&mut self, duration: u64, host: &mut dyn Host) -> Result<()> {
        if self.control.wake == 0 {
            self.control.wake = deadline(host.time(), duration);
        }
        if host.time() < self.control.wake {
            return Err(Error::Pending);
        }
        Ok(())
    }

    fn stall(&mut self, host: &mut dyn Host) -> Result<()> {
        let duration = self.integer(0)?;
        if duration > LONGEST_SPIN {
            self.pause(duration.saturating_mul(TICKS_PER_MICROSECOND), host)?;
        } else {
            host.stall(duration);
            let effort = usize::try_from(duration).unwrap_or_default();
            self.memory
                .charge(effort.saturating_mul(OPERATIONS_PER_MICROSECOND));
        }
        if duration > LONGEST_STALL {
            self.finish_reporting(Value::Nothing, Error::ValueOutOfRange, host)
        } else {
            self.finish(Value::Nothing)
        }
    }

    fn wait(&mut self, milliseconds: u64, host: &mut dyn Host) -> Result<()> {
        let now = host.time();
        if self.control.wake == 0 {
            self.control.wake = if milliseconds >= FOREVER {
                u64::MAX
            } else {
                deadline(now, milliseconds.saturating_mul(TICKS_PER_MILLISECOND))
            };
        }
        if now < self.control.wake {
            return Err(Error::Pending);
        }
        self.finish(Value::Integer {
            value: self.integer_mask,
        })
    }

    fn synchronizer(&mut self) -> Result<Value> {
        let operand = self.operand(0);
        if matches!(operand, Value::Event { .. } | Value::Mutex { .. }) {
            return Ok(operand);
        }
        let slot = self.named(operand)?;
        let object = self.memory.object(slot);
        self.set_operand(0, object);
        Ok(object)
    }

    fn event(&mut self) -> Result<Block> {
        match self.synchronizer()? {
            Value::Event { block } => Ok(block),
            _ => Err(Error::UnexpectedType),
        }
    }

    fn mutex(&mut self) -> Result<Block> {
        match self.synchronizer()? {
            Value::Mutex { block } => Ok(block),
            _ => Err(Error::UnexpectedType),
        }
    }

    fn signal_event(&mut self) -> Result<()> {
        let event = self.event()?;
        let signals = self.memory.signals(event).saturating_add(1);
        self.memory.set_signals(event, signals);
        self.wake_waiters();
        self.finish(Value::Nothing)
    }

    fn wait_for_event(&mut self, host: &mut dyn Host) -> Result<()> {
        let event = self.event()?;
        let Some(remaining) = self.memory.signals(event).checked_sub(1) else {
            let timeout = self.integer(1)?;
            return self.wait(timeout, host);
        };
        self.memory.set_signals(event, remaining);
        self.finish(Value::Integer { value: 0 })
    }

    fn current_level(&self) -> u8 {
        let held = self.control.mutexes.present();
        let highest = held.map_or(0, |mutex| self.memory.lock(mutex).level);
        highest.max(self.control.level)
    }

    fn acquire(&mut self, host: &mut dyn Host) -> Result<()> {
        let mutex = self.mutex()?;
        let lock = self.memory.lock(mutex);
        let timeout = self.integer(1)?;
        let identity = self.control.identity;
        if lock.owner == identity {
            let depth = lock.depth.checked_add(1).ok_or(Error::ValueOutOfRange)?;
            self.memory.set_lock(mutex, Lock { depth, ..lock });
            return self.finish(Value::Integer { value: 0 });
        }
        if lock.level < self.current_level() {
            return Err(Error::MutexOrder);
        }
        if lock.owner != 0 {
            return self.wait(timeout, host);
        }
        if mutex == self.global_lock {
            match host.acquire_global_lock() {
                Err(Error::Pending) => {
                    self.control.is_polling = true;
                    return self.wait(timeout, host);
                }
                outcome => outcome?,
            }
        }
        let held = Lock {
            level: lock.level,
            depth: 1,
            owner: identity,
            next: self.control.mutexes,
        };
        self.memory.set_lock(mutex, held);
        self.control.mutexes = mutex;
        self.finish(Value::Integer { value: 0 })
    }

    fn release(&mut self, host: &mut dyn Host) -> Result<()> {
        let mutex = self.mutex()?;
        let lock = self.memory.lock(mutex);
        if lock.owner != self.control.identity {
            return Err(Error::MutexNotOwned);
        }
        if lock.depth > 1 {
            let depth = lock.depth.wrapping_sub(1);
            self.memory.set_lock(mutex, Lock { depth, ..lock });
            return self.finish(Value::Nothing);
        }
        if lock.level != self.current_level() {
            return Err(Error::MutexOrder);
        }
        self.forget_mutex(mutex, lock.next);
        self.free_mutex(mutex, host);
        self.finish(Value::Nothing)
    }

    fn forget_mutex(&mut self, mutex: Block, following: Block) {
        if self.control.mutexes == mutex {
            self.control.mutexes = following;
            return;
        }
        let mut current = self.control.mutexes;
        while let Some(preceding) = current.present() {
            self.memory.charge(1);
            let lock = self.memory.lock(preceding);
            if lock.next == mutex {
                let next = following;
                self.memory.set_lock(preceding, Lock { next, ..lock });
                break;
            }
            current = lock.next;
        }
    }

    fn free_mutex(&mut self, mutex: Block, host: &mut dyn Host) {
        let free = Lock {
            level: self.memory.lock(mutex).level,
            ..Lock::default()
        };
        self.memory.set_lock(mutex, free);
        if mutex == self.global_lock {
            host.release_global_lock();
        }
        self.wake_waiters();
    }

    pub(crate) fn release_all_mutexes(&mut self, host: &mut dyn Host) {
        while let Some(mutex) = self.control.mutexes.present() {
            self.control.mutexes = self.memory.lock(mutex).next;
            self.free_mutex(mutex, host);
        }
    }

    pub(crate) fn acquire_global_lock(&mut self, host: &mut dyn Host) -> Result<()> {
        let lock = self.memory.lock(self.global_lock);
        let owner = self.control.identity;
        if lock.owner != 0 && lock.owner != owner {
            return Err(self.wait_indefinitely());
        }
        let depth = lock.depth.checked_add(1).ok_or(Error::ValueOutOfRange)?;
        if lock.owner == 0 {
            host.acquire_global_lock()?;
        }
        let held = Lock {
            depth,
            owner,
            ..lock
        };
        self.memory.set_lock(self.global_lock, held);
        Ok(())
    }

    pub(crate) fn release_global_lock(&mut self, host: &mut dyn Host) {
        let lock = self.memory.lock(self.global_lock);
        if lock.depth > 1 {
            let depth = lock.depth.wrapping_sub(1);
            self.memory
                .set_lock(self.global_lock, Lock { depth, ..lock });
        } else {
            self.free_mutex(self.global_lock, host);
        }
    }

    pub(crate) fn enter_serialized(
        &mut self,
        slot: Slot,
        level: u8,
        depth: u16,
        holder: u32,
    ) -> Result<()> {
        let identity = self.control.identity;
        if holder != 0 && holder != identity {
            return Err(self.wait_indefinitely());
        }
        if level < self.current_level() {
            return Err(Error::MutexOrder);
        }
        let nested = depth.checked_add(1).ok_or(Error::ValueOutOfRange)?;
        if let Value::Method {
            flags, start, end, ..
        } = self.memory.object(slot)
        {
            let entered = Value::Method {
                flags,
                depth: nested,
                owner: identity,
                start,
                end,
            };
            self.memory.set_object(slot, entered);
        }
        self.control.level = level;
        Ok(())
    }

    pub(crate) fn leave_serialized(&mut self, slot: Slot) {
        let Value::Method {
            flags,
            depth,
            owner,
            start,
            end,
        } = self.memory.object(slot)
        else {
            return;
        };
        if owner != self.control.identity {
            return;
        }
        let depth = depth.saturating_sub(1);
        let owner = if depth == 0 { 0 } else { owner };
        self.memory.set_object(
            slot,
            Value::Method {
                flags,
                depth,
                owner,
                start,
                end,
            },
        );
        self.wake_waiters();
    }
}

fn deadline(now: u64, duration: u64) -> u64 {
    now.saturating_add(duration)
        .clamp(1, u64::MAX.wrapping_sub(1))
}
