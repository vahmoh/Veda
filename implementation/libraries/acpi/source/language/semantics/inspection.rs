// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Everything that can be translated and still contradicts the specification.

use core::iter::successors;

use crate::bytecode::arithmetic::evaluate;
use crate::bytecode::attribute::{AccessType, FieldFlags};
use crate::bytecode::operation::{Argument, LONGEST_STALL, Operation};
use crate::foundation::address::AddressSpace;
use crate::foundation::name::Segment;
use crate::foundation::reader::Reader;
use crate::language::document::diagnostic::{Diagnostic, Problem};
use crate::language::grammar::resource;
use crate::language::grammar::template::{descriptors, is_template, split};
use crate::language::lexicon::predefined;
use crate::language::semantics::symbol::Nature;
use crate::language::semantics::typing::{Types, expected};
use crate::language::syntax::tree::{Cell, Finished, Kind, Node, Tree, Visit};
use crate::resource::descriptor::Descriptor;
use crate::resource::template::END;

type Check = fn(&Finished<'_, '_>, Node) -> Option<Diagnostic>;

const CHECKS: [Check; 17] = [
    |tree, node| tree.undefined_name(node),
    |tree, node| tree.duplicate_name(node),
    |tree, node| tree.wrong_external(node),
    |tree, node| tree.reserved_name(node),
    |tree, node| tree.wrong_result(node),
    |tree, node| tree.variable_data(node),
    |tree, node| tree.wrong_operand(node),
    |tree, node| tree.forbidden_value(node),
    |tree, node| tree.misplaced_term(node),
    |tree, node| tree.unreachable_term(node),
    |tree, node| tree.unused_result(node),
    |tree, node| tree.missing_value(node),
    |tree, node| tree.wrong_identity(node),
    |tree, node| tree.wrong_access(node),
    |tree, node| tree.excessive_field(node),
    |tree, node| tree.wrong_resource(node),
    |tree, node| tree.unpaired_end(node),
];

const HARDWARE_IDENTIFIER: Segment = Segment::literal(*b"_HID");
const ADDRESS: Segment = Segment::literal(*b"_ADR");
const ENDLESS: u64 = 0xFFFF;
const IDENTITY_LENGTHS: [usize; 3] = [4, 6, 8];
const PRODUCT_DIGITS: usize = 4;
const BITS_PER_BYTE: u64 = 8;

pub(crate) fn inspect(tree: Finished<'_, '_>) -> impl Iterator<Item = Diagnostic> {
    let first = Some(Visit::Enter(Node::PROGRAM));
    let visits = successors(first, move |visit| tree.after(*visit));
    let nodes = visits.filter_map(|visit| match visit {
        Visit::Enter(node) => Some(node),
        Visit::Leave(_) => None,
    });
    nodes.flat_map(move |node| CHECKS.iter().filter_map(move |check| check(&tree, node)))
}

fn is_hardware_identifier(characters: impl Iterator<Item = u8> + Clone) -> bool {
    let vendor = characters.clone().count().saturating_sub(PRODUCT_DIGITS);
    matches!(vendor, 3 | 4)
        && characters.enumerate().all(|(index, character)| {
            let is_digit = character.is_ascii_digit();
            if index < vendor {
                character.is_ascii_uppercase() || (is_digit && vendor == 4)
            } else {
                is_digit || matches!(character, b'A'..=b'F')
            }
        })
}

impl Finished<'_, '_> {
    fn wrong_resource(&self, node: Node) -> Option<Diagnostic> {
        let is_run = matches!(self.kind(node), Kind::Bytes | Kind::Data);
        let parent = self.parent(node).filter(|_| is_run)?;
        let buffer = Some(parent).filter(|parent| self.is(*parent, Operation::Buffer))?;
        let last = self.last(buffer)?;
        let is_resource = if last == node {
            is_template(self, buffer)
        } else {
            self.bytes(last) == END
        };
        let is_wrong = |descriptor: &Reader<'_>| {
            let descriptor = descriptor.clone().read::<Descriptor<'_>>();
            descriptor.is_ok_and(|descriptor| !descriptor.is_consistent())
        };
        let wrong = split(self, node).filter(|_| is_resource).find(is_wrong)?;
        Some(Diagnostic {
            position: wrong.position(),
            problem: Problem::WrongResource,
        })
    }

    fn unpaired_end(&self, node: Node) -> Option<Diagnostic> {
        let is_buffer = self.is(node, Operation::Buffer);
        let buffer = Some(node).filter(|node| is_buffer && is_template(self, *node))?;
        let mut start = None;
        for (_, descriptor) in descriptors(self, buffer) {
            let position = descriptor.position();
            match descriptor.clone().read() {
                Ok(Descriptor::StartDependent(_)) => start = Some(position),
                Ok(Descriptor::EndDependent) if start.take().is_none() => {
                    return Some(Diagnostic {
                        position,
                        problem: Problem::MisplacedEnd,
                    });
                }
                _ => (),
            }
        }
        start.map(|position| Diagnostic {
            position,
            problem: Problem::MissingEnd,
        })
    }
}

const fn prescribed_access(space: AddressSpace) -> Option<AccessType> {
    match space {
        AddressSpace::EmbeddedController
        | AddressSpace::RealTimeClockMemory
        | AddressSpace::GeneralPurposePins => Some(AccessType::Byte),
        AddressSpace::SystemManagementBus
        | AddressSpace::IntelligentPlatformManagement
        | AddressSpace::GenericSerialBus
        | AddressSpace::PlatformRuntimeMechanism => Some(AccessType::Buffer),
        _ => None,
    }
}

impl<Cells: AsRef<[Cell]>> Tree<'_, Cells> {
    fn undefined_name(&self, node: Node) -> Option<Diagnostic> {
        let is_name = matches!(self.kind(node), Kind::Name | Kind::Segment);
        let is_known = self.link(node).is_some();
        let is_tested = self.parent(node).is_some_and(|parent| {
            self.is(parent, Operation::ConditionalReferenceOf) && self.first(parent) == Some(node)
        });
        (is_name && !is_known && !is_tested).then(|| self.problem(node, Problem::UndefinedName))
    }

    fn duplicate_name(&self, node: Node) -> Option<Diagnostic> {
        let name = match self.kind(node) {
            Kind::Data => node,
            _ => self.declared_name(node)?,
        };
        let original = self.declaration(self.link(name)?)?;
        let is_repeated = original != node && !self.is_external(node);
        is_repeated.then(|| self.problem(name, Problem::DuplicateName))
    }

    fn wrong_external(&self, node: Node) -> Option<Diagnostic> {
        let name = self.first(node).filter(|_| self.is_external(node))?;
        let actual = self.nature(self.link(name)?);
        let problem = match (self.announced_nature(node), actual) {
            (Nature::Object, Nature::Method { .. }) | (Nature::Method { .. }, Nature::Object) => {
                Problem::WrongType
            }
            (Nature::Method { arguments }, _)
                if actual.arguments().is_some_and(|count| count != arguments) =>
            {
                Problem::WrongArgumentCount
            }
            _ => return None,
        };
        Some(self.problem(name, problem))
    }

    fn reserved(&self, declaration: Node) -> Option<(Node, Segment)> {
        let name = self.declared_name(declaration)?;
        let segment = self.path(name).segments().last()?;
        let [first, ..] = segment.bytes();
        (first == b'_').then_some((name, segment))
    }

    fn reserved_name(&self, node: Node) -> Option<Diagnostic> {
        if self.is_external(node) {
            return None;
        }
        let (name, segment) = self.reserved(node)?;
        let Some(predefined) = predefined::find(segment) else {
            let declaration = self.declaration(self.link(name)?);
            let is_unknown = !resource::is_tag(segment) && declaration != Some(Node::PROGRAM);
            return is_unknown.then(|| self.problem(name, Problem::UnknownReservedName));
        };
        let detail = self.child(node, 1)?;
        let (count, is_suitable, problem) = match self.kind(node) {
            Kind::Operation(Operation::Method) => (
                self.argument_count(node),
                predefined.results == Types::NOTHING || self.always_returns(node),
                Problem::MissingResult,
            ),
            Kind::Operation(Operation::Name) => (
                0,
                self.types(detail).meets(predefined.results),
                Problem::WrongType,
            ),
            _ => return None,
        };
        if predefined.arguments.contains(&count) {
            (!is_suitable).then(|| self.problem(name, problem))
        } else {
            Some(self.problem(name, Problem::WrongArgumentCount))
        }
    }

    fn wrong_result(&self, node: Node) -> Option<Diagnostic> {
        if !self.is(node, Operation::Return) {
            return None;
        }
        let (_, segment) = self.reserved(self.link(node)?)?;
        let results = predefined::find(segment)?.results;
        let value = self.first(node)?;
        let is_wrong = results != Types::NOTHING && !self.types(value).meets(results);
        is_wrong.then(|| self.problem(value, Problem::WrongType))
    }

    fn variable_data(&self, node: Node) -> Option<Diagnostic> {
        let parent = self.parent(node)?;
        let is_element = self.place(node) == Some(Argument::Elements);
        let is_value = self.is(parent, Operation::Name) && self.first(parent) != Some(node);
        let is_constant = match self.kind(node) {
            Kind::Integer | Kind::Text | Kind::Revision => true,
            Kind::Name | Kind::Segment => is_element,
            Kind::Operation(operation) => matches!(
                operation,
                Operation::Buffer | Operation::Package | Operation::VariablePackage
            ),
            _ => false,
        };
        let is_variable = (is_element || is_value) && !is_constant;
        is_variable.then(|| self.problem(node, Problem::NotConstant))
    }

    fn operand(&self, node: Node) -> Option<(Operation, usize, Argument)> {
        let place = self.place(node).filter(|place| !place.is_list())?;
        let Kind::Operation(operation) = self.kind(self.parent(node)?) else {
            return None;
        };
        let previous = successors(self.previous(node), |previous| self.previous(*previous));
        Some((operation, previous.count(), place))
    }

    fn forbidden_value(&self, node: Node) -> Option<Diagnostic> {
        let (operation, index, _) = self.operand(node)?;
        let is_forbidden = match (operation, index) {
            (Operation::CreateField, 2) | (Operation::Divide | Operation::Modulo, 1) => {
                self.integer(node) == Some(0)
            }
            (Operation::FromBinaryCodedDecimal | Operation::ToBinaryCodedDecimal, 0) => {
                let result = self
                    .integer(node)
                    .map(|value| evaluate(operation, [value, 0]));
                matches!(result, Some(Some(Err(_))))
            }
            (Operation::Package | Operation::VariablePackage, 0) => {
                let mut elements = successors(self.next(node), |element| self.next(*element));
                let capacity = self
                    .integer(node)
                    .and_then(|count| usize::try_from(count).ok());
                capacity.is_some_and(|capacity| elements.nth(capacity).is_some())
            }
            (Operation::Stall, 0) => self.integer(node) > Some(LONGEST_STALL),
            (Operation::LoadTable, _) => {
                let length = IDENTITY_LENGTHS.get(index).copied()?;
                self.kind(node) == Kind::Text && self.characters(node).nth(length).is_some()
            }
            _ => false,
        };
        is_forbidden.then(|| self.problem(node, Problem::ValueOutOfRange))
    }

    fn wrong_operand(&self, node: Node) -> Option<Diagnostic> {
        let (operation, index, place) = self.operand(node)?;
        let is_destination = place == Argument::Target
            || (matches!(operation, Operation::Store | Operation::CopyObject) && index == 1);
        let types = self.types(node);
        if !is_destination {
            let is_wrong = !types.meets(expected(operation, index, place));
            return is_wrong.then(|| self.problem(node, Problem::WrongType));
        }
        let is_constant = matches!(self.kind(node), Kind::Integer | Kind::Text | Kind::Revision);
        let is_fixed = is_constant || !types.meets(Types::ASSIGNABLE);
        is_fixed.then(|| self.problem(node, Problem::NotAssignable))
    }

    fn misplaced_term(&self, node: Node) -> Option<Diagnostic> {
        let (is_placed, problem) = match self.kind(node) {
            Kind::Operation(Operation::Else) => {
                (self.condition(node).is_some(), Problem::MisplacedElse)
            }
            Kind::Operation(Operation::Break | Operation::Continue) => {
                (self.link(node).is_some(), Problem::MisplacedBreak)
            }
            Kind::Operation(Operation::Return) => {
                (self.link(node).is_some(), Problem::MisplacedTerm)
            }
            _ => return None,
        };
        (!is_placed).then(|| self.problem(node, problem))
    }

    fn unreachable_term(&self, node: Node) -> Option<Diagnostic> {
        let previous = self.previous(node)?;
        let is_unreachable = self.place(node) == Some(Argument::Terms)
            && self.ends(previous)
            && !self.is(node, Operation::Break);
        is_unreachable.then(|| self.problem(node, Problem::UnreachableTerm))
    }

    fn unused_result(&self, node: Node) -> Option<Diagnostic> {
        if self.place(node) != Some(Argument::Terms) {
            return None;
        }
        let may_fail = |timeout: usize| {
            let timeout = self.child(node, timeout);
            let timeout = timeout.and_then(|timeout| self.integer(timeout));
            timeout.is_some_and(|timeout| timeout < ENDLESS)
        };
        let is_useless = match self.kind(node) {
            Kind::Integer
            | Kind::Text
            | Kind::Local
            | Kind::Argument
            | Kind::Revision
            | Kind::Debug => true,
            Kind::Name | Kind::Segment => !self.types(node).meets(Types::FIELD_UNIT),
            Kind::Operation(operation) => match operation {
                Operation::Store
                | Operation::CopyObject
                | Operation::Increment
                | Operation::Decrement
                | Operation::Load
                | Operation::LoadTable => false,
                Operation::Acquire | Operation::Wait => may_fail(1),
                _ => {
                    let is_kept = |child: Node| {
                        self.place(child) == Some(Argument::Target)
                            && self.kind(child) != Kind::Omitted
                    };
                    !operation.is_statement() && !self.children(node).any(is_kept)
                }
            },
            _ => false,
        };
        is_useless.then(|| self.problem(node, Problem::UnusedResult))
    }

    fn missing_value(&self, node: Node) -> Option<Diagnostic> {
        self.lacks_value(node)
            .then(|| self.problem(node, Problem::MissingValue))
    }

    fn wrong_identity(&self, node: Node) -> Option<Diagnostic> {
        if self.is(node, Operation::Name) {
            let (_, name) = self.reserved(node)?;
            let value = self.child(node, 1)?;
            let is_wrong = name == HARDWARE_IDENTIFIER
                && self.kind(value) == Kind::Text
                && !is_hardware_identifier(self.characters(value));
            return is_wrong.then(|| self.problem(value, Problem::InvalidIdentifier));
        }
        if !self.is(node, Operation::Device) {
            return None;
        }
        let symbol = self.link(node)?;
        let [has_identifier, has_address] =
            [HARDWARE_IDENTIFIER, ADDRESS].map(|name| self.find(symbol, name).is_some());
        (has_identifier == has_address).then(|| self.problem(node, Problem::WrongIdentity))
    }

    fn region(&self, field: Node) -> Option<(AddressSpace, Node)> {
        let is_field = self.is(field, Operation::Field) || self.is(field, Operation::BankField);
        let name = self.first(field).filter(|_| is_field)?;
        let region = self.declaration(self.link(name)?)?;
        let space = self.child(region, 1)?;
        let space = u8::try_from(self.value(space)).ok()?;
        let is_region = self.is(region, Operation::OperationRegion);
        is_region.then_some((space.into(), region))
    }

    fn wrong_access(&self, node: Node) -> Option<Diagnostic> {
        let (space, _) = self.region(node)?;
        let prescribed = prescribed_access(space)?;
        let flags = self
            .children(node)
            .find(|child| self.place(*child) == Some(Argument::Byte))?;
        let bits = u8::try_from(self.value(flags)).ok()?;
        let is_wrong = FieldFlags::from_bits(bits).access != prescribed;
        is_wrong.then(|| self.problem(flags, Problem::WrongAccess))
    }

    fn excessive_field(&self, node: Node) -> Option<Diagnostic> {
        let (space, region) = self.region(node)?;
        let is_plain = matches!(
            space,
            AddressSpace::SystemMemory
                | AddressSpace::SystemPort
                | AddressSpace::PeripheralConfiguration
                | AddressSpace::EmbeddedController
                | AddressSpace::RealTimeClockMemory
                | AddressSpace::BaseAddressRegister
        );
        let length = self.child(region, 3).filter(|_| is_plain)?;
        let end = self.integer(length)?.saturating_mul(BITS_PER_BYTE);
        let mut position = 0_u64;
        let excessive = self.children(node).find(|entry| {
            let kind = self.kind(*entry);
            if matches!(kind, Kind::Unit | Kind::Gap) {
                position = position.saturating_add(self.value(*entry));
            }
            kind == Kind::Unit && position > end
        });
        excessive.map(|unit| self.problem(unit, Problem::OutsideRegion))
    }
}
