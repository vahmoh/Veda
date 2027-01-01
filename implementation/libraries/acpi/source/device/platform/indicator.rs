// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// System indicators: the light that shows how many messages are waiting.

use crate::machine::namespace::Node;
use crate::machine::query::interface;
use crate::machine::state::Machine;

const INDICATORS: &str = "\\_SI_";

interface! {
    pub struct SystemIndicators {
        show_message_count(count: u32) = b"_MSG",
    }
}

impl SystemIndicators {
    #[must_use]
    pub fn find(machine: &Machine<'_>) -> Option<Self> {
        machine.find(Node::ROOT, INDICATORS).ok().map(Self::new)
    }
}
