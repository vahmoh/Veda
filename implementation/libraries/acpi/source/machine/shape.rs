// SPDX-FileCopyrightText: 2027 Vahid Mohammadi
// SPDX-License-Identifier: GPL-3.0-only

// Shapes: how typed values are read from objects and declared again as terms.

use crate::bytecode::assembly::Term;
use crate::bytecode::field::{enclose, encode_buffer};
use crate::bytecode::operation::{Argument, Operation};
use crate::bytecode::token::Token;
use crate::foundation::address::GenericAddress;
use crate::foundation::bits::Bits;
use crate::foundation::error::{Error, Result};
use crate::foundation::identifier::{CompressedIdentifier, UniversallyUniqueIdentifier};
use crate::foundation::layout::{Layout, length};
use crate::foundation::list::List;
use crate::foundation::name::Path;
use crate::foundation::numeral::{split_radix, whole};
use crate::foundation::reader::Reader;
use crate::foundation::slice::padded;
use crate::foundation::text::{Text, WideText};
use crate::foundation::writer::Writer;
use crate::machine::namespace::Node;
use crate::machine::object::{Object, Package};
use crate::machine::state::Machine;
use crate::resource::descriptor::Descriptor;
use crate::resource::template::Template;

pub(crate) const UNKNOWN: u64 = 0xFFFF_FFFF;

const LONGEST_LISTING: usize = 8;

pub trait Shape<'data>: Sized {
    const IS_PACKAGE: bool = false;
    const HOLDS_BYTES: bool = false;

    fn from_object(object: Object<'data>) -> Result<Self>;

    fn declare(&self, writer: &mut Writer<'_>) -> Result<()>;
}

pub trait Row<'data>: Sized {
    const WIDTH: usize;

    fn gather(elements: Elements<'data>) -> Result<Self>;

    fn spread(&self, writer: &mut Writer<'_>) -> Result<()>;
}

pub(crate) trait Remainder<'data>: Sized {
    fn remaining(elements: Elements<'data>) -> Self;

    fn limited(elements: Elements<'data>, count: usize) -> Self;

    fn count(&self) -> usize;

    fn width(&self) -> usize;

    fn spread_all(&self, writer: &mut Writer<'_>) -> Result<()>;
}

#[derive(Clone, Copy, Debug)]
enum Source<'data> {
    Package(Package<'data>),
    Single(Object<'data>),
}

#[derive(Clone, Copy, Debug)]
pub struct Elements<'data> {
    source: Source<'data>,
    position: usize,
    end: usize,
}

impl<'data> Elements<'data> {
    pub(crate) fn open(object: Object<'data>) -> Result<Self> {
        object.package().map(|package| Self {
            source: Source::Package(package),
            position: 0,
            end: package.length(),
        })
    }

    pub(crate) const fn single(object: Object<'data>) -> Self {
        Self {
            source: Source::Single(object),
            position: 0,
            end: 1,
        }
    }

    fn get(&self, position: usize) -> Option<Object<'data>> {
        match self.source {
            Source::Package(package) => package.get(position),
            Source::Single(object) => Some(object),
        }
    }

    pub(crate) const fn skip(&mut self, count: usize) {
        self.position = self.position.saturating_add(count);
    }

    pub(crate) fn limited_to(self, count: usize) -> Self {
        Self {
            end: self.end.min(self.position.saturating_add(count)),
            ..self
        }
    }

    pub(crate) fn without_vacancies(mut self) -> Self {
        while self.length() != 0 {
            let last = self.end.saturating_sub(1);
            if !matches!(self.get(last), None | Some(Object::Uninitialized)) {
                break;
            }
            self.end = last;
        }
        self
    }

    #[must_use]
    pub const fn length(&self) -> usize {
        self.end.saturating_sub(self.position)
    }

    pub(crate) fn peek(&self) -> Option<Object<'data>> {
        self.get(self.position)
            .filter(|_| self.position < self.end)
            .map(resolved)
    }

    pub fn take<Value: Shape<'data>>(&mut self) -> Result<Value> {
        let object = self.peek().ok_or(Error::IndexOutOfBounds)?;
        self.skip(1);
        Value::from_object(object)
    }

    pub(crate) fn take_or<Value: Shape<'data>>(&mut self, default: Value) -> Result<Value> {
        if let None | Some(Object::Uninitialized) = self.peek() {
            self.skip(1);
            return Ok(default);
        }
        self.take()
    }

    pub(crate) fn take_row<Value: Row<'data>>(&mut self) -> Result<Value> {
        let row = Value::gather(*self)?;
        self.skip(Value::WIDTH);
        Ok(row)
    }
}

fn resolved(object: Object<'_>) -> Object<'_> {
    match object {
        Object::Reference(reference) => reference.target(),
        _ => object,
    }
}

pub(crate) fn assemble<'data>(
    shape: &impl Shape<'data>,
    place: Argument,
    writer: &mut Writer<'_>,
) -> Result<()> {
    match place {
        Argument::Term | Argument::Terms | Argument::Elements => shape.declare(writer),
        _ => Err(Error::InvalidInstruction),
    }
}

pub(crate) fn open_package(count: usize, writer: &mut Writer<'_>) -> Result<usize> {
    let start = if let Ok(count) = u8::try_from(count) {
        writer.write(&Token::Operation(Operation::Package))?;
        let start = writer.position();
        writer.write(&count)?;
        start
    } else {
        writer.write(&Token::Operation(Operation::VariablePackage))?;
        let start = writer.position();
        writer.write(&Token::Integer(count.try_into()?))?;
        start
    };
    Ok(start)
}

pub(crate) fn encode_content<'data>(
    content: &impl Layout<'data>,
    writer: &mut Writer<'_>,
) -> Result<()> {
    writer.write(&Token::Operation(Operation::Buffer))?;
    let start = writer.position();
    writer.write(&Token::Integer(length(content)?.try_into()?))?;
    writer.write(content)?;
    enclose(start, writer)
}

pub(crate) fn decode_content<Content>(object: Object<'_>) -> Result<Content>
where
    Content: for<'bytes> Layout<'bytes>,
{
    let mut memory = [0; LONGEST_LISTING * size_of::<u32>()];
    let mut writer = Writer::new(&mut memory);
    match object {
        Object::Integer(number) => writer.write(&number)?,
        Object::Package(package) => {
            for element in package.iter().take(LONGEST_LISTING) {
                writer.write(&element.read::<u32>()?)?;
            }
        }
        _ => return Reader::new(object.buffer()?).read(),
    }
    Reader::new(writer.finish()).read()
}

pub(crate) fn pack_known(value: impl Bits) -> Result<u64> {
    match value.pack()? {
        number @ 0..UNKNOWN => Ok(number),
        _ => Err(Error::ValueOutOfRange),
    }
}

fn number(object: &Object<'_>) -> Result<u64> {
    match object {
        Object::Buffer(bytes) if (1..=size_of::<u64>()).contains(&bytes.len()) => {
            Ok(u64::from_le_bytes(padded(bytes)))
        }
        Object::String(text) => {
            let (digits, radix) = split_radix(text.bytes());
            whole(digits, radix).ok_or(Error::UnexpectedType)
        }
        _ => object.integer(),
    }
}

impl<'data, Value: Bits> Shape<'data> for Value {
    fn from_object(object: Object<'data>) -> Result<Self> {
        number(&object).map(Self::unpack)
    }

    fn declare(&self, writer: &mut Writer<'_>) -> Result<()> {
        writer.write(&Token::Integer(self.pack()?))
    }
}

impl<'data, Value: Bits> Shape<'data> for Option<Value> {
    fn from_object(object: Object<'data>) -> Result<Self> {
        let number = number(&object)?;
        Ok((number < UNKNOWN).then(|| Value::unpack(number)))
    }

    fn declare(&self, writer: &mut Writer<'_>) -> Result<()> {
        writer.write(&Token::Integer(self.map_or(Ok(UNKNOWN), pack_known)?))
    }
}

impl<'data> Shape<'data> for Option<&'data [u8]> {
    fn from_object(object: Object<'data>) -> Result<Self> {
        match object {
            Object::Integer(_) => Ok(None),
            _ => object.read().map(Some),
        }
    }

    fn declare(&self, writer: &mut Writer<'_>) -> Result<()> {
        match self {
            None => writer.write(&Token::Integer(0)),
            Some(bytes) => encode_buffer(bytes, writer),
        }
    }
}

impl<'data, Value: Shape<'data> + Copy + Default, const COUNT: usize> Row<'data>
    for [Value; COUNT]
{
    const WIDTH: usize = COUNT;

    fn gather(mut elements: Elements<'data>) -> Result<Self> {
        let mut row = [Value::default(); COUNT];
        for element in &mut row {
            *element = elements.take()?;
        }
        Ok(row)
    }

    fn spread(&self, writer: &mut Writer<'_>) -> Result<()> {
        self.iter().try_for_each(|element| element.declare(writer))
    }
}

impl<'data> Shape<'data> for () {
    fn from_object(_: Object<'data>) -> Result<Self> {
        Ok(())
    }

    fn declare(&self, writer: &mut Writer<'_>) -> Result<()> {
        writer.write(&Token::Integer(0))
    }
}

impl<'data> Shape<'data> for Object<'data> {
    fn from_object(object: Self) -> Result<Self> {
        Ok(object)
    }

    fn declare(&self, writer: &mut Writer<'_>) -> Result<()> {
        Term::assemble(self, Argument::Term, writer)
    }
}

impl<'data> Shape<'data> for Text<'data> {
    fn from_object(object: Object<'data>) -> Result<Self> {
        match object {
            Object::Buffer(bytes) => Ok(Self::new(bytes).until_terminator()),
            Object::Integer(0) => Ok(Self::default()),
            _ => object.text(),
        }
    }

    fn declare(&self, writer: &mut Writer<'_>) -> Result<()> {
        writer.write(&Token::String(*self))
    }
}

impl<'data> Shape<'data> for &'data [u8] {
    fn from_object(object: Object<'data>) -> Result<Self> {
        match object {
            Object::String(text) => Ok(text.bytes()),
            _ => object.buffer(),
        }
    }

    fn declare(&self, writer: &mut Writer<'_>) -> Result<()> {
        encode_buffer(self, writer)
    }
}

impl<'data> Shape<'data> for WideText<'data> {
    fn from_object(object: Object<'data>) -> Result<Self> {
        object.buffer().map(Self::new)
    }

    fn declare(&self, writer: &mut Writer<'_>) -> Result<()> {
        encode_buffer(self.bytes(), writer)
    }
}

impl<'data> Shape<'data> for UniversallyUniqueIdentifier {
    fn from_object(object: Object<'data>) -> Result<Self> {
        let bytes = object.buffer()?.try_into();
        bytes
            .map(Self::from_bytes)
            .map_err(|_| Error::UnexpectedType)
    }

    fn declare(&self, writer: &mut Writer<'_>) -> Result<()> {
        encode_buffer(&self.bytes(), writer)
    }
}

impl<'data> Shape<'data> for CompressedIdentifier {
    fn from_object(object: Object<'data>) -> Result<Self> {
        u32::from_object(object).map(Self::from_value)
    }

    fn declare(&self, writer: &mut Writer<'_>) -> Result<()> {
        self.value().declare(writer)
    }
}

impl<'data> Shape<'data> for Template<'data> {
    fn from_object(object: Object<'data>) -> Result<Self> {
        match object {
            Object::Integer(0) => Ok(Self::default()),
            _ => object.buffer().and_then(Self::parse),
        }
    }

    fn declare(&self, writer: &mut Writer<'_>) -> Result<()> {
        encode_content(self, writer)
    }
}

impl<'data> Shape<'data> for GenericAddress {
    fn from_object(object: Object<'data>) -> Result<Self> {
        for descriptor in Template::from_object(object)?.descriptors {
            if let Descriptor::Register(register) = descriptor? {
                return Ok(register);
            }
        }
        Err(Error::UnexpectedType)
    }

    fn declare(&self, writer: &mut Writer<'_>) -> Result<()> {
        encode_content(&Template::new(&[Descriptor::Register(*self)]), writer)
    }
}

impl<'data, Element: Layout<'data> + Copy> Shape<'data> for List<'data, Element> {
    const HOLDS_BYTES: bool = true;

    fn from_object(object: Object<'data>) -> Result<Self> {
        Ok(Self::from_reader(&Reader::new(object.buffer()?)))
    }

    fn declare(&self, writer: &mut Writer<'_>) -> Result<()> {
        encode_content(self, writer)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Named<'data> {
    Node(Node),
    Path(Path<'data>),
}

impl Named<'_> {
    pub fn locate(&self, machine: &Machine<'_>, scope: Node) -> Result<Node> {
        match self {
            Self::Node(node) => Ok(*node),
            Self::Path(path) => machine.locate(scope, path),
        }
    }
}

impl<'data> Shape<'data> for Named<'data> {
    fn from_object(object: Object<'data>) -> Result<Self> {
        match object {
            Object::String(text) => {
                let text = text.as_str().ok_or(Error::InvalidText)?;
                Path::parse(text).map(Self::Path)
            }
            _ => object.node().map(Self::Node),
        }
    }

    fn declare(&self, writer: &mut Writer<'_>) -> Result<()> {
        match self {
            Self::Node(_) => Err(Error::UnexpectedType),
            Self::Path(path) => writer.write(path),
        }
    }
}

macro_rules! terms {
    ($($name:ident $(<$lifetime:lifetime>)?,)*) => {
        $(
            impl$(<$lifetime>)? $crate::bytecode::assembly::Term for $name$(<$lifetime>)? {
                fn assemble(
                    &self,
                    place: $crate::bytecode::operation::Argument,
                    writer: &mut $crate::foundation::writer::Writer<'_>,
                ) -> $crate::foundation::error::Result<()> {
                    $crate::machine::shape::assemble(self, place, writer)
                }
            }
        )*
    };
}
pub(crate) use terms;

terms!(GenericAddress, Named<'data>, WideText<'data>,);

macro_rules! buffers {
    ($($name:ident,)*) => {
        $(
            impl<'data> $crate::machine::shape::Shape<'data> for $name {
                fn from_object(
                    object: $crate::machine::object::Object<'data>,
                ) -> $crate::foundation::error::Result<Self> {
                    $crate::machine::shape::decode_content(object)
                }

                fn declare(
                    &self,
                    writer: &mut $crate::foundation::writer::Writer<'_>,
                ) -> $crate::foundation::error::Result<()> {
                    $crate::machine::shape::encode_content(self, writer)
                }
            }

            $crate::machine::shape::terms!($name,);
        )*
    };
}
pub(crate) use buffers;

macro_rules! package {
    ($visibility:vis struct $name:ident $(<$lifetime:lifetime>)? { $($body:tt)* }) => {
        $crate::machine::shape::package!(
            @collect [$visibility] [$name $($lifetime)?] [] [] $($body)*
        );
    };
    (
        @collect $visibility:tt $name:tt $fields:tt [$($step:tt)*]
        _: $kind:ty = $constant:expr, $($rest:tt)*
    ) => {
        $crate::machine::shape::package!(
            @collect $visibility $name $fields [$($step)* (constant $kind = $constant)] $($rest)*
        );
    };
    (
        @collect $visibility:tt $name:tt $fields:tt [$($step:tt)*]
        let $count:ident = $field:ident, $($rest:tt)*
    ) => {
        $crate::machine::shape::package!(
            @collect $visibility $name $fields [$($step)* (count $count $field)] $($rest)*
        );
    };
    (
        @collect $visibility:tt $name:tt [$($fields:tt)*] [$($step:tt)*]
        $field:ident: $kind:ty [row], $($rest:tt)*
    ) => {
        $crate::machine::shape::package!(
            @collect $visibility $name
            [$($fields)* { $field $kind }] [$($step)* (row $field $kind)] $($rest)*
        );
    };
    (
        @collect $visibility:tt $name:tt [$($fields:tt)*] [$($step:tt)*]
        $field:ident: $kind:ty [$count:ident], $($rest:tt)*
    ) => {
        $crate::machine::shape::package!(
            @collect $visibility $name
            [$($fields)* { $field $kind }] [$($step)* (counted $field $count)] $($rest)*
        );
    };
    (
        @collect $visibility:tt $name:tt [$($fields:tt)*] [$($step:tt)*]
        $field:ident: $kind:ty [..], $($rest:tt)*
    ) => {
        $crate::machine::shape::package!(
            @collect $visibility $name
            [$($fields)* { $field $kind }] [$($step)* (rest $field)] $($rest)*
        );
    };
    (
        @collect $visibility:tt $name:tt [$($fields:tt)*] [$($step:tt)*]
        $field:ident: $kind:ty = $default:expr, $($rest:tt)*
    ) => {
        $crate::machine::shape::package!(
            @collect $visibility $name
            [$($fields)* { $field $kind }] [$($step)* (optional $field = $default)] $($rest)*
        );
    };
    (
        @collect $visibility:tt $name:tt [$($fields:tt)*] [$($step:tt)*]
        $field:ident: $kind:ty, $($rest:tt)*
    ) => {
        $crate::machine::shape::package!(
            @collect $visibility $name
            [$($fields)* { $field $kind }] [$($step)* (field $field)] $($rest)*
        );
    };
    (
        @collect [$visibility:vis] [$name:ident $($lifetime:lifetime)?]
        [$({ $field:ident $kind:ty })*] $steps:tt
    ) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        $visibility struct $name $(<$lifetime>)? {
            $(pub $field: $kind,)*
        }

        $crate::machine::shape::package!(
            @shape [$name $($lifetime)?] [$($field)*] $steps
        );
        $crate::machine::shape::terms!($name $(<$lifetime>)?,);
    };
    (@shape [$name:ident] $fields:tt $steps:tt) => {
        impl<'data> $crate::machine::shape::Row<'data> for $name {
            $crate::machine::shape::package!(@row 'data $fields $steps);
        }

        impl<'data> $crate::machine::shape::Shape<'data> for $name {
            $crate::machine::shape::package!(@methods 'data $steps);
        }
    };
    (@shape [$name:ident $lifetime:lifetime] $fields:tt $steps:tt) => {
        impl<$lifetime> $crate::machine::shape::Row<$lifetime> for $name<$lifetime> {
            $crate::machine::shape::package!(@row $lifetime $fields $steps);
        }

        impl<$lifetime> $crate::machine::shape::Shape<$lifetime> for $name<$lifetime> {
            $crate::machine::shape::package!(@methods $lifetime $steps);
        }
    };
    (@row $lifetime:lifetime [$($field:ident)*] [$($step:tt)*]) => {
        const WIDTH: usize = 0_usize
            $(.saturating_add($crate::machine::shape::package!(@width $step)))*;

        fn gather(
            mut elements: $crate::machine::shape::Elements<$lifetime>,
        ) -> $crate::foundation::error::Result<Self> {
            $($crate::machine::shape::package!(@gather elements $step);)*
            Ok(Self { $($field),* })
        }

        fn spread(
            &self,
            writer: &mut $crate::foundation::writer::Writer<'_>,
        ) -> $crate::foundation::error::Result<()> {
            $($crate::machine::shape::package!(@spread self writer $step);)*
            Ok(())
        }
    };
    (@methods $lifetime:lifetime [$($step:tt)*]) => {
        const IS_PACKAGE: bool = true;

        fn from_object(
            object: $crate::machine::object::Object<$lifetime>,
        ) -> $crate::foundation::error::Result<Self> {
            let elements = $crate::machine::shape::Elements::open(object)?;
            $crate::machine::shape::Row::gather(elements)
        }

        fn declare(
            &self,
            writer: &mut $crate::foundation::writer::Writer<'_>,
        ) -> $crate::foundation::error::Result<()> {
            let width = <Self as $crate::machine::shape::Row<$lifetime>>::WIDTH
                $(.saturating_add($crate::machine::shape::package!(@extra self $step)))*;
            let start = $crate::machine::shape::open_package(width, writer)?;
            $crate::machine::shape::Row::spread(self, writer)?;
            $crate::bytecode::field::enclose(start, writer)
        }
    };
    (@gather $elements:ident (constant $kind:ty = $constant:expr)) => { $elements.skip(1); };
    (@gather $elements:ident (count $count:ident $field:ident)) => {
        let $count = $elements.take::<u64>()?;
    };
    (@gather $elements:ident (field $field:ident)) => { let $field = $elements.take()?; };
    (@gather $elements:ident (optional $field:ident = $default:expr)) => {
        let $field = $elements.take_or($default)?;
    };
    (@gather $elements:ident (row $field:ident $kind:ty)) => {
        let $field = $elements.take_row::<$kind>()?;
    };
    (@gather $elements:ident (rest $field:ident)) => {
        let $field = $crate::machine::shape::Remainder::remaining($elements);
    };
    (@gather $elements:ident (counted $field:ident $count:ident)) => {
        let $field = $crate::machine::shape::Remainder::limited(
            $elements,
            $crate::foundation::layout::size($count),
        );
    };
    (@spread $self:ident $writer:ident (constant $kind:ty = $constant:expr)) => {
        let constant: $kind = $constant;
        $crate::machine::shape::Shape::declare(&constant, $writer)?;
    };
    (@spread $self:ident $writer:ident (count $count:ident $field:ident)) => {
        let count = $crate::machine::shape::Remainder::count(&$self.$field);
        $crate::machine::shape::Shape::declare(&u32::try_from(count)?, $writer)?;
    };
    (@spread $self:ident $writer:ident (field $field:ident)) => {
        $crate::machine::shape::Shape::declare(&$self.$field, $writer)?;
    };
    (@spread $self:ident $writer:ident (optional $field:ident = $default:expr)) => {
        $crate::machine::shape::Shape::declare(&$self.$field, $writer)?;
    };
    (@spread $self:ident $writer:ident (row $field:ident $kind:ty)) => {
        $crate::machine::shape::Row::spread(&$self.$field, $writer)?;
    };
    (@spread $self:ident $writer:ident (rest $field:ident)) => {
        $crate::machine::shape::Remainder::spread_all(&$self.$field, $writer)?;
    };
    (@spread $self:ident $writer:ident (counted $field:ident $count:ident)) => {
        $crate::machine::shape::Remainder::spread_all(&$self.$field, $writer)?;
    };
    (@width (row $field:ident $kind:ty)) => { <$kind as $crate::machine::shape::Row>::WIDTH };
    (@width (rest $field:ident)) => { 0 };
    (@width (counted $field:ident $count:ident)) => { 0 };
    (@width $step:tt) => { 1 };
    (@extra $self:ident (rest $field:ident)) => {
        $crate::machine::shape::Remainder::width(&$self.$field)
    };
    (@extra $self:ident (counted $field:ident $count:ident)) => {
        $crate::machine::shape::Remainder::width(&$self.$field)
    };
    (@extra $self:ident $step:tt) => { 0 };
}
pub(crate) use package;
