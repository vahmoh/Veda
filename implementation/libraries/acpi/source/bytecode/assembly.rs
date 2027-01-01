// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Assembly: values, tuples and slices compose into machine code, checked against signatures.

use crate::bytecode::attribute::{FieldFlags, MatchOperator, MethodFlags};
use crate::bytecode::field::{FieldEntry, enclose, encode_buffer};
use crate::bytecode::operation::{Argument, Operation, Signature};
use crate::bytecode::token::Token;
use crate::foundation::address::AddressSpace;
use crate::foundation::error::{Error, Result};
use crate::foundation::identifier::{CompressedIdentifier, UniversallyUniqueIdentifier};
use crate::foundation::name::{Path, Segment};
use crate::foundation::text::Text;
use crate::foundation::writer::Writer;

pub trait Term {
    fn assemble(&self, place: Argument, writer: &mut Writer<'_>) -> Result<()>;

    fn count(&self) -> usize {
        1
    }
}

pub trait Operands {
    const COUNT: usize;

    fn assemble_all(&self, signature: Signature, writer: &mut Writer<'_>) -> Result<()>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Expression<Arguments> {
    operation: Operation,
    operands: Arguments,
}

impl Operation {
    #[must_use]
    pub const fn of<Arguments: Operands>(self, operands: Arguments) -> Expression<Arguments> {
        Expression {
            operation: self,
            operands,
        }
    }
}

impl<Arguments: Operands> Term for Expression<Arguments> {
    fn assemble(&self, place: Argument, writer: &mut Writer<'_>) -> Result<()> {
        if !self.operation.fits(place) {
            return Err(Error::InvalidInstruction);
        }
        writer.write(&Token::Operation(self.operation))?;
        let start = writer.position();
        self.operands
            .assemble_all(self.operation.signature(), writer)?;
        if self.operation.is_enclosed() {
            enclose(start, writer)
        } else {
            Ok(())
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Invocation<'name, Arguments> {
    pub method: Path<'name>,
    pub arguments: Arguments,
}

impl<Arguments: Operands> Term for Invocation<'_, Arguments> {
    fn assemble(&self, place: Argument, writer: &mut Writer<'_>) -> Result<()> {
        let count = u8::try_from(Arguments::COUNT).unwrap_or(u8::MAX);
        if matches!(
            place,
            Argument::Name | Argument::Object | Argument::Elements
        ) {
            return Err(Error::InvalidInstruction);
        }
        self.method.assemble(place, writer)?;
        self.arguments
            .assemble_all(Signature::of_method(count), writer)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Package<Elements>(pub Elements);

impl<Elements: Term> Term for Package<Elements> {
    fn assemble(&self, place: Argument, writer: &mut Writer<'_>) -> Result<()> {
        let count = self.0.count();
        if let Ok(count) = u8::try_from(count) {
            return Operation::Package
                .of((count, &self.0))
                .assemble(place, writer);
        }
        let count = u64::try_from(count)?;
        Operation::VariablePackage
            .of((count, &self.0))
            .assemble(place, writer)
    }
}

impl<Content: Term + ?Sized> Term for &Content {
    fn assemble(&self, place: Argument, writer: &mut Writer<'_>) -> Result<()> {
        (**self).assemble(place, writer)
    }

    fn count(&self) -> usize {
        (**self).count()
    }
}

impl<Content: Term> Term for Option<Content> {
    fn assemble(&self, place: Argument, writer: &mut Writer<'_>) -> Result<()> {
        match self {
            Some(content) => content.assemble(place, writer),
            None => omit(place, writer),
        }
    }

    fn count(&self) -> usize {
        self.as_ref().map_or(0, Term::count)
    }
}

impl<Content: Term> Term for [Content] {
    fn assemble(&self, place: Argument, writer: &mut Writer<'_>) -> Result<()> {
        if !place.is_list() {
            return Err(Error::InvalidInstruction);
        }
        self.iter()
            .try_for_each(|element| element.assemble(place, writer))
    }

    fn count(&self) -> usize {
        self.iter().map(Term::count).fold(0, usize::saturating_add)
    }
}

impl<Content: Term, const LENGTH: usize> Term for [Content; LENGTH] {
    fn assemble(&self, place: Argument, writer: &mut Writer<'_>) -> Result<()> {
        self.as_slice().assemble(place, writer)
    }

    fn count(&self) -> usize {
        self.as_slice().count()
    }
}

fn omit(place: Argument, writer: &mut Writer<'_>) -> Result<()> {
    if place == Argument::Target {
        writer.write(&0_u8)
    } else if place.is_list() {
        Ok(())
    } else {
        Err(Error::InvalidInstruction)
    }
}

macro_rules! tuples {
    ($(($($content:ident $value:ident)*))*) => {
        $(
            impl<$($content: Term),*> Term for ($($content,)*) {
                fn assemble(&self, place: Argument, writer: &mut Writer<'_>) -> Result<()> {
                    let ($($value,)*) = self;
                    if !place.is_list() {
                        return Err(Error::InvalidInstruction);
                    }
                    $($value.assemble(place, writer)?;)*
                    Ok(())
                }

                fn count(&self) -> usize {
                    let ($($value,)*) = self;
                    0_usize$(.saturating_add($value.count()))*
                }
            }

            impl<$($content: Term),*> Operands for ($($content,)*) {
                const COUNT: usize = [$(stringify!($content)),*].len();

                fn assemble_all(
                    &self,
                    signature: Signature,
                    writer: &mut Writer<'_>,
                ) -> Result<()> {
                    let ($($value,)*) = self;
                    let mut remaining = signature.arguments();
                    $(
                        let place = remaining.next().ok_or(Error::InvalidInstruction)?;
                        $value.assemble(place, writer)?;
                    )*
                    remaining.try_for_each(|place| omit(place, writer))
                }
            }
        )*
    };
}

tuples! {
    (First first)
    (First first Second second)
    (First first Second second Third third)
    (First first Second second Third third Fourth fourth)
    (First first Second second Third third Fourth fourth Fifth fifth)
    (First first Second second Third third Fourth fourth Fifth fifth Sixth sixth)
    (First first Second second Third third Fourth fourth Fifth fifth Sixth sixth Seventh seventh)
    (First first Second second Third third Fourth fourth Fifth fifth Sixth sixth Seventh seventh
        Eighth eighth)
    (First first Second second Third third Fourth fourth Fifth fifth Sixth sixth Seventh seventh
        Eighth eighth Ninth ninth)
    (First first Second second Third third Fourth fourth Fifth fifth Sixth sixth Seventh seventh
        Eighth eighth Ninth ninth Tenth tenth)
    (First first Second second Third third Fourth fourth Fifth fifth Sixth sixth Seventh seventh
        Eighth eighth Ninth ninth Tenth tenth Eleventh eleventh)
    (First first Second second Third third Fourth fourth Fifth fifth Sixth sixth Seventh seventh
        Eighth eighth Ninth ninth Tenth tenth Eleventh eleventh Twelfth twelfth)
}

impl Term for () {
    fn assemble(&self, place: Argument, writer: &mut Writer<'_>) -> Result<()> {
        omit(place, writer)
    }

    fn count(&self) -> usize {
        0
    }
}

impl Operands for () {
    const COUNT: usize = 0;

    fn assemble_all(&self, signature: Signature, writer: &mut Writer<'_>) -> Result<()> {
        signature
            .arguments()
            .try_for_each(|place| omit(place, writer))
    }
}

macro_rules! integers {
    ($($integer:ty)*) => {
        $(
            impl Term for $integer {
                fn assemble(&self, place: Argument, writer: &mut Writer<'_>) -> Result<()> {
                    assemble_integer((*self).into(), place, writer)
                }
            }
        )*
    };
}

integers!(u8 u16 u32 u64);

fn assemble_integer(value: u64, place: Argument, writer: &mut Writer<'_>) -> Result<()> {
    match place {
        Argument::Term | Argument::Terms | Argument::Elements => {
            writer.write(&Token::Integer(value))
        }
        Argument::Byte | Argument::Bytes => writer.write(&u8::try_from(value)?),
        Argument::Word => writer.write(&u16::try_from(value)?),
        Argument::DoubleWord => writer.write(&u32::try_from(value)?),
        Argument::Target if value == 0 => omit(place, writer),
        _ => Err(Error::InvalidInstruction),
    }
}

macro_rules! bytes {
    ($($attribute:ty => |$value:ident| $byte:expr,)*) => {
        $(
            impl Term for $attribute {
                fn assemble(&self, place: Argument, writer: &mut Writer<'_>) -> Result<()> {
                    let $value = *self;
                    let byte: u8 = $byte;
                    if place == Argument::Byte {
                        writer.write(&byte)
                    } else {
                        Err(Error::InvalidInstruction)
                    }
                }
            }
        )*
    };
}

bytes! {
    MethodFlags => |flags| flags.to_bits()?,
    FieldFlags => |flags| flags.to_bits()?,
    AddressSpace => |space| space.into(),
    MatchOperator => |operator| operator.into(),
}

impl Term for bool {
    fn assemble(&self, place: Argument, writer: &mut Writer<'_>) -> Result<()> {
        assemble_integer(if *self { u64::MAX } else { 0 }, place, writer)
    }
}

impl Term for str {
    fn assemble(&self, place: Argument, writer: &mut Writer<'_>) -> Result<()> {
        match place {
            Argument::Name | Argument::Object | Argument::SuperName | Argument::Target => {
                writer.write(&Path::parse(self)?)
            }
            _ => Text::from(self).assemble(place, writer),
        }
    }
}

impl Term for Text<'_> {
    fn assemble(&self, place: Argument, writer: &mut Writer<'_>) -> Result<()> {
        match place {
            Argument::Term | Argument::Elements => writer.write(&Token::String(*self)),
            _ => Err(Error::InvalidInstruction),
        }
    }
}

impl Term for Path<'_> {
    fn assemble(&self, place: Argument, writer: &mut Writer<'_>) -> Result<()> {
        match place {
            Argument::Term
            | Argument::Terms
            | Argument::Elements
            | Argument::Name
            | Argument::Object
            | Argument::SuperName
            | Argument::Target => writer.write(self),
            _ => Err(Error::InvalidInstruction),
        }
    }
}

impl Term for Segment {
    fn assemble(&self, place: Argument, writer: &mut Writer<'_>) -> Result<()> {
        Path::from(self).assemble(place, writer)
    }
}

impl Term for Token<'_> {
    fn assemble(&self, place: Argument, writer: &mut Writer<'_>) -> Result<()> {
        let is_location = matches!(
            place,
            Argument::Object | Argument::SuperName | Argument::Target
        );
        let is_value = matches!(place, Argument::Term | Argument::Terms | Argument::Elements);
        match self {
            Self::Integer(value) => assemble_integer(*value, place, writer),
            Self::String(text) => text.assemble(place, writer),
            Self::Name(path) => path.assemble(place, writer),
            Self::Local(_) | Self::Argument(_) | Self::Debug if is_location || is_value => {
                writer.write(self)
            }
            Self::Revision if is_value => writer.write(self),
            _ => Err(Error::InvalidInstruction),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Buffer<'data>(pub &'data [u8]);

impl Term for Buffer<'_> {
    fn assemble(&self, place: Argument, writer: &mut Writer<'_>) -> Result<()> {
        match place {
            Argument::Bytes => writer.append(self.0),
            Argument::Term | Argument::Terms | Argument::Elements => encode_buffer(self.0, writer),
            _ => Err(Error::InvalidInstruction),
        }
    }
}

impl Term for CompressedIdentifier {
    fn assemble(&self, place: Argument, writer: &mut Writer<'_>) -> Result<()> {
        assemble_integer(self.value().into(), place, writer)
    }
}

impl Term for UniversallyUniqueIdentifier {
    fn assemble(&self, place: Argument, writer: &mut Writer<'_>) -> Result<()> {
        Buffer(&self.bytes()).assemble(place, writer)
    }
}

impl Term for FieldEntry<'_> {
    fn assemble(&self, place: Argument, writer: &mut Writer<'_>) -> Result<()> {
        if place == Argument::Fields {
            writer.write(self)
        } else {
            Err(Error::InvalidInstruction)
        }
    }
}
