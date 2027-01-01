// SPDX-FileCopyrightText: © 2026 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

//! The sleep types of `\_S5`, the state a machine is off in, found and
//! decoded where the DSDT defines them: the kernel turns the machine off
//! without a namespace, which the device manager alone loads.

use acpi::bytecode::length::PackageLength;
use acpi::bytecode::operation::Operation;
use acpi::bytecode::token::Token;
use acpi::foundation::name::Path;
use acpi::foundation::reader::Reader;

/// The sleep types (SLP_TYPa, SLP_TYPb) of `\_S5`, as `aml`, a DSDT's or an
/// SSDT's, defines them: `Name (\_S5, Package () { a, b, ... })`, the name
/// rooted or not, wherever the definition is. `None` if it does not define
/// them with integer constants.
pub fn soft_off(aml: &[u8]) -> Option<(u16, u16)> {
    let names = [Path::parse("\\_S5"), Path::parse("_S5")];
    let is_name = |byte: u8| u16::from(byte) == Operation::Name.encoding();
    (1..aml.len()).filter(|&at| is_name(aml[at - 1])).find_map(|at| {
        let mut code = Reader::new(&aml[at..]);
        if !names.contains(&code.read()) || code.read() != Ok(Token::Operation(Operation::Package)) {
            return None;
        }
        let mut elements = PackageLength::open(&mut code).ok()?;
        let _count: u8 = elements.read().ok()?;
        let a = constant(&mut elements)?;
        // A package of one element leaves SLP_TYPb at 0.
        let b = if elements.is_empty() { 0 } else { constant(&mut elements)? };
        Some((a, b))
    })
}

/// An integer constant, of which a sleep type is the low bits.
fn constant(elements: &mut Reader) -> Option<u16> {
    match elements.read() {
        Ok(Token::Integer(value)) => Some(value as u16),
        _ => None,
    }
}

#[cfg(test)]
#[path = "../../../../validation/unit/kernel/firmware/sleep/tests.rs"]
mod tests;
