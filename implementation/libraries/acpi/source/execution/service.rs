// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Requests that methods address to the operating system: notifications and interface queries.

use crate::foundation::error::{Error, Result};
use crate::foundation::text::Text;
use crate::machine::host::Host;
use crate::machine::state::Machine;
use crate::machine::value::Value;

impl Machine<'_> {
    pub(crate) fn notify(&mut self, host: &mut dyn Host) -> Result<()> {
        let slot = self.named(self.operand(0))?;
        let value = self.integer(1)?;
        if !matches!(
            self.memory.object(slot),
            Value::Device | Value::Processor { .. } | Value::ThermalZone
        ) {
            return Err(Error::UnexpectedType);
        }
        host.notify(self.memory.node(slot), value);
        self.finish(Value::Nothing)
    }

    pub(crate) fn query_interface(&self, interface: Value, host: &mut dyn Host) -> Result<Value> {
        let Value::String { block } = interface else {
            return Err(Error::UnexpectedType);
        };
        let is_supported = host.supports(Text::new(self.memory.bytes(block)));
        Ok(Value::Integer {
            value: if is_supported { self.integer_mask } else { 0 },
        })
    }
}
